//! One `X-Request-Id` for every non-idempotent write the phone queues (review WS7 "defects not fixed" 1-3).
//!
//! The phone keeps a change in its queue until it hears back. If the server did the change but the answer was lost,
//! the replay used to do it again (a second "move up", a "name already used" refusal for a new aisle, a second
//! purchase after the ten-minute window). A change sent with `X-Request-Id: <id>` is done once: the first success is
//! remembered in `applied_requests` (the same table and namespace rules as `/inventory`, with an `hdr:` prefix) and the
//! same id again gets that answer back with `X-Replayed: true`, changing nothing. The same id with a different method,
//! path or body is a 409. A failed attempt (anything but 2xx) is forgotten, so the retry really retries.
//!
//! Requests without the header are untouched; routes that already take `requestId` in their body (`/inventory`,
//! `/lists/{id}/remove`, the cart) keep doing so.

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::error::AppError;
use crate::{store, App};

const LIMIT: usize = 1024 * 1024;

fn valid(id: &str) -> bool {
    (8..=100).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || "-_.:".contains(c))
}

pub(crate) async fn replay(State(app): State<App>, req: Request, next: Next) -> Response {
    let Some(id) = req.headers().get("x-request-id").map(|v| v.to_str().unwrap_or("").to_string()) else {
        return next.run(req).await;
    };
    if matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS) {
        return next.run(req).await;
    }
    if !valid(&id) {
        return AppError::Invalid("X-Request-Id must be 8-100 letters, digits or -_.:").into_response();
    }
    let key = format!("hdr:{id}");
    let (parts, body) = req.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, LIMIT).await else {
        return (StatusCode::PAYLOAD_TOO_LARGE, axum::Json(json!({ "detail": "request too large" }))).into_response();
    };
    // One at a time: a second request with the same id waits for the first to finish, then replays it. These are
    // quick local writes, so one lock is enough. The claim itself is a short transaction (nothing held meanwhile).
    let turn = app.idem_turn.clone().lock_owned().await;
    // Claim, the handler and the stored answer run as ONE task that a dropped connection cannot cancel (the
    // caller only awaits its handle). Otherwise a phone that hangs up after the handler committed but before the
    // answer was stored would leave a claim with no answer, and the retry would run the committed write again.
    // A hard crash of the process inside that window is still possible; the retry then takes the claim over.
    let task = tokio::spawn(async move {
        let _turn = turn;
        apply(app, key, parts, bytes, next).await
    });
    task.await.unwrap_or_else(|_| (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(json!({ "detail": "the change did not finish" }))).into_response())
}

async fn apply(app: App, key: String, parts: axum::http::request::Parts, bytes: axum::body::Bytes, next: Next) -> Response {
    let what = json!({ "http": parts.method.as_str(), "uri": parts.uri.to_string(), "body": String::from_utf8_lossy(&bytes) });
    match store::claim_for_send(&app.db, &key, &what).await {
        Err(e) => return e.into_response(),
        Ok(Some(first)) => {
            let status = StatusCode::from_u16(first["status"].as_u64().unwrap_or(200) as u16).unwrap_or(StatusCode::OK);
            let mut res = Response::new(Body::from(first["body"].as_str().unwrap_or("").to_string()));
            *res.status_mut() = status;
            res.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
            res.headers_mut().insert("x-replayed", HeaderValue::from_static("true"));
            return res;
        }
        Ok(None) => {}
    }
    let res = next.run(Request::from_parts(parts, Body::from(bytes))).await;
    if !res.status().is_success() {
        store::release_request(&app.db, &key).await;
        return res;
    }
    let (rparts, rbody) = res.into_parts();
    let Ok(rbytes) = axum::body::to_bytes(rbody, 4 * LIMIT).await else {
        store::release_request(&app.db, &key).await;
        return (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(json!({ "detail": "answer too large" }))).into_response();
    };
    let kept = json!({ "requestId": key, "status": rparts.status.as_u16(), "body": String::from_utf8_lossy(&rbytes) });
    if let Err(e) = store::finish_request(&app.db, &key, kept).await {
        // The change is made; the answer just won't be replayed. The claim stays, so a retry takes it over.
        eprintln!("idem: could not keep the answer: {e:?}");
    }
    Response::from_parts(rparts, Body::from(rbytes))
}
