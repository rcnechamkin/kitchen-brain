//! `X-Request-Id` on the phone's non-idempotent writes (src/idem.rs): a replay after a lost answer changes nothing.

use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use kitchen_brain::{router, Config};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

fn app(pool: PgPool) -> Router {
    router(
        pool,
        Config {
            default_list: "Fred Meyer".into(),
            web_dir: "web/dist".into(),
            api_key: None,
            kern_origin: None,
            kroger: None,
            tz: kitchen_brain::DEFAULT_TZ.into(),
        },
    )
}

/// `rid`: the X-Request-Id to send, if any.
async fn call(app: &Router, rid: Option<&str>, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value, HeaderMap) {
    let mut req = Request::builder().method(method).uri(path).header("content-type", "application/json").header("x-who", "Cody");
    if let Some(r) = rid {
        req = req.header("x-request-id", r);
    }
    let res = app.clone().oneshot(req.body(body.map(|b| Body::from(b.to_string())).unwrap_or_else(Body::empty)).unwrap()).await.unwrap();
    let (status, headers) = (res.status(), res.headers().clone());
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null), headers)
}

async fn aisle_names(app: &Router) -> Vec<String> {
    let (_, v, _) = call(app, None, "GET", "/api/v1/aisles", None).await;
    v.as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap().to_string()).collect()
}

#[sqlx::test]
async fn a_new_aisle_sent_twice_with_one_id_is_made_once_and_answers_the_same(pool: PgPool) {
    let app = app(pool);
    let (s1, first, h1) = call(&app, Some("phone-aisle-0001"), "POST", "/api/v1/aisles", Some(json!({ "name": "Zeta Aisle" }))).await;
    assert_eq!(s1, StatusCode::OK, "{first}");
    assert!(h1.get("x-replayed").is_none());
    // The answer never reached the phone; it asks again.
    let (s2, again, h2) = call(&app, Some("phone-aisle-0001"), "POST", "/api/v1/aisles", Some(json!({ "name": "Zeta Aisle" }))).await;
    assert_eq!(s2, StatusCode::OK, "{again}");
    assert_eq!(h2["x-replayed"], "true");
    assert_eq!(again["id"], first["id"], "the same aisle, so the phone can swap its placeholder id");
    assert_eq!(aisle_names(&app).await.iter().filter(|n| *n == "Zeta Aisle").count(), 1);
    // Without an id the second one is refused (the case the id fixes: the phone showed "Not saved").
    let (s3, _, _) = call(&app, None, "POST", "/api/v1/aisles", Some(json!({ "name": "Zeta Aisle" }))).await;
    assert!(s3.is_client_error(), "{s3}");
}

#[sqlx::test]
async fn moving_up_twice_with_one_id_moves_once(pool: PgPool) {
    let app = app(pool);
    let (_, made, _) = call(&app, None, "POST", "/api/v1/aisles", Some(json!({ "name": "Zeta Aisle" }))).await;
    let path = format!("/api/v1/aisles/{}", made["id"].as_str().unwrap());
    let at = |names: &[String]| names.iter().position(|n| n == "Zeta Aisle").unwrap();
    let start = at(&aisle_names(&app).await);
    let up = || Some(json!({ "shift": -1 }));
    assert_eq!(call(&app, Some("phone-shift-0001"), "PATCH", &path, up()).await.0, StatusCode::OK);
    assert_eq!(call(&app, Some("phone-shift-0001"), "PATCH", &path, up()).await.0, StatusCode::OK);
    assert_eq!(at(&aisle_names(&app).await), start - 1, "one step");
    // A second, deliberate tap has its own id and moves again.
    assert_eq!(call(&app, Some("phone-shift-0002"), "PATCH", &path, up()).await.0, StatusCode::OK);
    assert_eq!(at(&aisle_names(&app).await), start - 2);
}

#[sqlx::test]
async fn a_tick_replayed_long_after_adds_no_second_purchase(pool: PgPool) {
    let app = app(pool.clone());
    let (_, lists, _) = call(&app, None, "GET", "/api/v1/lists", None).await;
    let list = lists[0]["id"].as_str().unwrap().to_string();
    let (_, added, _) = call(&app, None, "POST", &format!("/api/v1/lists/{list}/items"), Some(json!({ "item": "oat milk" }))).await;
    let line = format!("/api/v1/entries/{}", added["item"]["id"].as_str().unwrap());
    assert_eq!(call(&app, Some("phone-tick-00001"), "PATCH", &line, Some(json!({ "checked": true }))).await.0, StatusCode::OK);
    let bought = || sqlx::query_scalar::<_, i64>("SELECT count(*) FROM item_events WHERE kind = 'BOUGHT'").fetch_one(&pool);
    assert_eq!(bought().await.unwrap(), 1);
    // Another phone un-ticks it; an hour passes (the ten-minute duplicate window is long gone); the first phone,
    // offline all that time, replays its tick whose answer it never got.
    assert_eq!(call(&app, None, "PATCH", &line, Some(json!({ "checked": false }))).await.0, StatusCode::OK);
    sqlx::query("UPDATE item_events SET at = at - interval '1 hour'").execute(&pool).await.unwrap();
    let before = bought().await.unwrap();
    let (status, _, h) = call(&app, Some("phone-tick-00001"), "PATCH", &line, Some(json!({ "checked": true }))).await;
    assert_eq!((status, h["x-replayed"].to_str().unwrap()), (StatusCode::OK, "true"));
    assert_eq!(bought().await.unwrap(), before, "no purchase was logged by the replay");
    let still_open: bool = sqlx::query_scalar("SELECT NOT checked FROM list_entries").fetch_one(&pool).await.unwrap();
    assert!(still_open, "the replay did not tick it again");
}

#[sqlx::test]
async fn a_failed_try_is_forgotten_and_the_same_id_for_something_else_is_refused(pool: PgPool) {
    let app = app(pool);
    // Refused (no name): not remembered, so the id can be used for the real thing.
    let (s, _, _) = call(&app, Some("phone-retry-0001"), "POST", "/api/v1/aisles", Some(json!({}))).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, made, h) = call(&app, Some("phone-retry-0001"), "POST", "/api/v1/aisles", Some(json!({ "name": "Zeta Aisle" }))).await;
    assert_eq!(s, StatusCode::OK, "{made}");
    assert!(h.get("x-replayed").is_none());
    // The same id for another change is a conflict and does nothing.
    let (s, v, _) = call(&app, Some("phone-retry-0001"), "POST", "/api/v1/aisles", Some(json!({ "name": "Other Aisle" }))).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    assert!(!aisle_names(&app).await.contains(&"Other Aisle".to_string()));
    // Bad ids.
    for bad in ["short", "has space in it", &"x".repeat(101)] {
        let (s, _, _) = call(&app, Some(bad), "POST", "/api/v1/aisles", Some(json!({ "name": "Nope Aisle" }))).await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    }
    // Reads ignore the header.
    assert_eq!(call(&app, Some("phone-read-00001"), "GET", "/api/v1/aisles", None).await.0, StatusCode::OK);
}

#[sqlx::test]
async fn two_taps_in_flight_with_one_id_do_it_once(pool: PgPool) {
    let app = app(pool);
    let body = || Some(json!({ "name": "Zeta Aisle" }));
    let (a, b) = tokio::join!(
        call(&app, Some("phone-twice-0001"), "POST", "/api/v1/aisles", body()),
        call(&app, Some("phone-twice-0001"), "POST", "/api/v1/aisles", body())
    );
    assert_eq!((a.0, b.0), (StatusCode::OK, StatusCode::OK));
    assert_eq!(a.1["id"], b.1["id"]);
    assert_eq!(aisle_names(&app).await.iter().filter(|n| *n == "Zeta Aisle").count(), 1);
}

#[sqlx::test]
async fn an_answer_that_was_never_kept_is_taken_over_by_the_retry(pool: PgPool) {
    // The change was made but the process died before the answer was written: the claim has no reply. The retry
    // (same body) runs again, which for these writes is what the phone would have done anyway.
    let app = app(pool.clone());
    let body = || Some(json!({ "name": "Zeta Aisle" }));
    call(&app, Some("phone-crash-00001"), "POST", "/api/v1/aisles", body()).await;
    sqlx::query("UPDATE applied_requests SET reply = '{}'::jsonb WHERE request_id = 'hdr:phone-crash-00001'").execute(&pool).await.unwrap();
    let (s, v, _) = call(&app, Some("phone-crash-00001"), "POST", "/api/v1/aisles", body()).await;
    // The aisle exists already, so this attempt is refused and forgotten rather than stuck.
    assert!(s.is_client_error(), "{s} {v}");
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM applied_requests WHERE request_id = 'hdr:phone-crash-00001'").fetch_one(&pool).await.unwrap();
    assert_eq!(rows, 0, "the refused retry released the claim");
}

/// A phone that hangs up at any moment must not leave a claim without an answer next to a committed write: the
/// claim, the handler and the stored answer are one task the connection cannot cancel (src/idem.rs, review rev2 M3).
/// The hang-up is tried at many moments (0 to ~12 ms after sending); whatever the moment, once things settle there
/// is no claim left without an answer, and the retry with the same id leaves exactly one aisle.
#[sqlx::test]
async fn a_client_that_hangs_up_mid_request_leaves_no_half_finished_claim(pool: PgPool) {
    let app = app(pool.clone());
    for i in 0..40u64 {
        let (rid, name) = (format!("phone-hangup-{i:04}"), format!("Hangup Aisle {i}"));
        let sent = call(&app, Some(&rid), "POST", "/api/v1/aisles", Some(json!({ "name": name })));
        tokio::select! { _ = sent => {}, _ = tokio::time::sleep(std::time::Duration::from_micros(i * 300)) => {} }
        // The client is gone (its future dropped). The server finishes what it started (the claim, the handler and the
        // stored answer run as one spawned task), so the claim is open only while that task runs. How long that takes
        // depends on the machine (a loaded CI runner needed more than the 150 ms this once waited), so wait until it
        // has settled, up to 10 s: a claim that never closes is the bug this test is for.
        let mut open = 1i64;
        for _ in 0..200 {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            open = sqlx::query_scalar("SELECT count(*) FROM applied_requests WHERE request_id = $1 AND reply = '{}'::jsonb")
                .bind(format!("hdr:{rid}"))
                .fetch_one(&pool)
                .await
                .unwrap();
            if open == 0 {
                break;
            }
        }
        assert_eq!(open, 0, "hang-up after {} us left a claim without an answer", i * 300);
        let (s, v, _) = call(&app, Some(&rid), "POST", "/api/v1/aisles", Some(json!({ "name": name }))).await;
        assert_eq!(s, StatusCode::OK, "the retry after a hang-up at {} us: {v}", i * 300);
        assert_eq!(aisle_names(&app).await.iter().filter(|n| **n == name).count(), 1);
    }
}

/// L4: a body the API accepts without the header is accepted with it (before, 1 MiB with the header, 2 MiB without).
#[sqlx::test]
async fn a_big_body_is_treated_the_same_with_and_without_a_request_id(pool: PgPool) {
    let app = app(pool);
    let big = |n: usize, c: char| Some(json!({ "name": c.to_string().repeat(n) }));
    for n in [10, 1_500_000] {
        // different names: the same name twice would be a conflict, which is not what is measured here
        let without = call(&app, None, "POST", "/api/v1/aisles", big(n, 'x')).await.0;
        let with = call(&app, Some(&format!("size-{n}-aaaa")), "POST", "/api/v1/aisles", big(n, 'y')).await.0;
        assert_eq!(without, with, "{n} bytes: same answer with and without X-Request-Id");
        assert_ne!(with, StatusCode::PAYLOAD_TOO_LARGE, "{n} bytes is under the limit");
    }
    let over = || big(kitchen_brain::BODY_LIMIT + 10, 'z');
    assert_eq!(call(&app, None, "POST", "/api/v1/aisles", over()).await.0, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(call(&app, Some("size-over-0001"), "POST", "/api/v1/aisles", over()).await.0, StatusCode::PAYLOAD_TOO_LARGE);
}

/// L3: two requests that create the same new item at the same instant: exactly one of them created it.
#[sqlx::test]
async fn the_loser_of_a_simultaneous_create_does_not_report_created(pool: PgPool) {
    let app = app(pool);
    // names that are not alike: a near match would be offered as a question instead of being created
    let words = ["Blorptan", "Vexlinum", "Quorzel", "Plimbus", "Snorvik", "Drabbleton", "Krellix", "Wumbato"];
    for (round, word) in words.iter().enumerate() {
        let name = word.to_string();
        let send = |id: String| {
            let app = app.clone();
            let name = name.clone();
            async move { call(&app, None, "POST", "/api/v1/inventory", Some(json!({ "requestId": id, "action": "out", "item": name, "create": true }))).await }
        };
        let (a, b) = tokio::join!(send(format!("race-{round}-aaaaaaaa")), send(format!("race-{round}-bbbbbbbb")));
        assert_eq!((a.0, b.0), (StatusCode::OK, StatusCode::OK), "{} {}", a.1, b.1);
        let made = [&a.1, &b.1].iter().filter(|r| r["created"] == true).count();
        assert_eq!(made, 1, "round {round}: exactly one reply says created: {} / {}", a.1, b.1);
        assert_eq!(a.1["item"]["id"], b.1["item"]["id"], "one item");
    }
}

/// L6: the phone gets the household's zone from the server, the same one receipts are read in.
#[sqlx::test]
async fn the_phone_is_told_the_household_time_zone(pool: PgPool) {
    let app = app(pool);
    let (_, _, _) = call(&app, None, "GET", "/api/v1/kern", None).await;
    let (status, kern, _) = call(&app, None, "GET", "/api/v1/kern", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(kern["tz"], kitchen_brain::DEFAULT_TZ);
}
