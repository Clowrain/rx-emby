use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
};

pub type AdminResult<T> = Result<T, AdminError>;

#[derive(Debug)]
pub struct AdminError(pub AdminErrorKind, pub String);

#[derive(Debug)]
pub enum AdminErrorKind {
    InvalidInput,
    Unauthorized,
    Forbidden,
    NotFound,
    Conflict,
    Unprocessable,
    RateLimited,
    Unavailable,
    Upstream,
    Internal,
}

impl IntoResponse for AdminError {
    fn into_response(self) -> Response {
        let status = match self.0 {
            AdminErrorKind::InvalidInput => StatusCode::BAD_REQUEST,
            AdminErrorKind::Unauthorized => StatusCode::UNAUTHORIZED,
            AdminErrorKind::Forbidden => StatusCode::FORBIDDEN,
            AdminErrorKind::NotFound => StatusCode::NOT_FOUND,
            AdminErrorKind::Conflict => StatusCode::CONFLICT,
            AdminErrorKind::Unprocessable => StatusCode::UNPROCESSABLE_ENTITY,
            AdminErrorKind::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            AdminErrorKind::Unavailable => StatusCode::NOT_IMPLEMENTED,
            AdminErrorKind::Upstream => StatusCode::BAD_GATEWAY,
            AdminErrorKind::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, self.1).into_response()
    }
}
