use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

#[derive(Debug)]
pub enum AppError {
    NotFound(&'static str),
    Unauthorized,
    Invalid(&'static str),
    /// The request contradicts itself (400), as opposed to a well-formed one we won't do (422).
    BadRequest(&'static str),
    /// The same request id was sent before with a different change.
    Conflict(&'static str),
    /// Another service (Kroger) failed or is rate limiting us.
    Upstream(&'static str),
    Db(sqlx::Error),
}

impl From<sqlx::Error> for AppError {
    fn from(e: sqlx::Error) -> Self {
        AppError::Db(e)
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, detail) = match self {
            AppError::NotFound(what) => (StatusCode::NOT_FOUND, what.to_string()),
            AppError::Unauthorized => (StatusCode::UNAUTHORIZED, "bad api key".to_string()),
            AppError::Invalid(why) => (StatusCode::UNPROCESSABLE_ENTITY, why.to_string()),
            AppError::BadRequest(why) => (StatusCode::BAD_REQUEST, why.to_string()),
            AppError::Conflict(why) => (StatusCode::CONFLICT, why.to_string()),
            AppError::Upstream(why) => (StatusCode::BAD_GATEWAY, why.to_string()),
            AppError::Db(e) => {
                eprintln!("database error: {e}");
                (StatusCode::SERVICE_UNAVAILABLE, "database unavailable".to_string())
            }
        };
        (status, Json(json!({ "detail": detail }))).into_response()
    }
}

pub type AppResult<T> = Result<T, AppError>;
