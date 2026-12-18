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

/// Same limit as the rest of the API (`lib::BODY_LIMIT`): a body that is fine without the header is fine with it.
const LIMIT: usize = crate::BODY_LIMIT;

/// One lock per request id, made on first use and dropped when nobody holds or waits for it. A slow handler that
/// carries an id (the Kroger cart, a recipe import) therefore holds up only a repeat of the SAME id, never another
/// phone's write (sprint 1 review L5; before, one process-wide lock).
#[derive(Default)]
pub struct KeyedLocks {
    map: std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<tokio::sync::Mutex<()>>>>,
}

impl KeyedLocks {
    pub async fn lock(&self, key: &str) -> tokio::sync::OwnedMutexGuard<()> {
        let m = self.map.lock().expect("idem locks").entry(key.to_string()).or_default().clone();
        m.lock_owned().await
    }

    /// Forgets a key's lock when no other request is waiting for it (call after dropping the guard).
    pub fn tidy(&self, key: &str) {
        let mut map = self.map.lock().expect("idem locks");
        if map.get(key).is_some_and(|m| std::sync::Arc::strong_count(m) == 1) {
            map.remove(key);
        }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.map.lock().expect("idem locks").len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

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
    // One at a time PER ID: a second request with the same id waits for the first to finish, then replays it.
    // Other ids are not held up, however slow this handler is. The claim itself is a short transaction.
    let locks = app.idem_turn.clone();
    let turn = locks.lock(&key).await;
    // Claim, the handler and the stored answer run as ONE task that a dropped connection cannot cancel (the
    // caller only awaits its handle). Otherwise a phone that hangs up after the handler committed but before the
    // answer was stored would leave a claim with no answer, and the retry would run the committed write again.
    // A hard crash of the process inside that window is still possible; the retry then takes the claim over.
    let task = tokio::spawn(async move {
        let out = apply(app, key.clone(), parts, bytes, next).await;
        drop(turn);
        locks.tidy(&key);
        out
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

#[cfg(test)]
mod tests {
    use super::KeyedLocks;
    use std::sync::Arc;
    use std::time::Duration;

    #[tokio::test]
    async fn one_id_waits_another_does_not_and_unused_locks_are_dropped() {
        let locks = Arc::new(KeyedLocks::default());
        let a = locks.lock("a").await;
        // A different id is not held up by `a`.
        tokio::time::timeout(Duration::from_millis(200), locks.lock("b")).await.expect("b must not wait for a");
        locks.tidy("b");
        assert_eq!(locks.len(), 1, "b's lock is gone as soon as nobody holds it");
        // The same id is.
        let l2 = locks.clone();
        let waiter = tokio::spawn(async move { l2.lock("a").await });
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(!waiter.is_finished(), "the same id waits for the first");
        drop(a);
        let second = tokio::time::timeout(Duration::from_millis(500), waiter).await.expect("released").unwrap();
        locks.tidy("a");
        assert_eq!(locks.len(), 1, "the waiter still holds a's lock: kept");
        drop(second);
        locks.tidy("a");
        assert!(locks.is_empty(), "nothing held, nothing kept");
    }
}
