use crate::{
    auth::{authenticate, AuthQuery},
    missing, ApiResult, EmbyApiState, EmbyQuery,
};
use async_trait::async_trait;
use axum::{
    extract::{Path, State},
    http::{HeaderMap, Method, StatusCode},
    response::Response,
};
use rx_core::models::User;
use std::sync::Arc;

pub enum ImageSubject<'a> {
    DefaultUserAvatar,
    Item {
        user: &'a User,
        id: &'a str,
        image_type: &'a str,
        index: Option<&'a str>,
    },
}

pub struct ImageRequest<'a> {
    pub subject: ImageSubject<'a>,
    pub method: Method,
    pub headers: &'a HeaderMap,
}

#[async_trait]
pub trait ImageBackend: Send + Sync {
    /// Checks subject visibility before consulting shared image caches.
    async fn image(&self, request: ImageRequest<'_>) -> Result<Response, (StatusCode, String)>;

    async fn invalidate_item(&self, id: &str);
}

pub(crate) async fn get_item_image(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    method: Method,
    Path((id, image_type)): Path<(String, String)>,
    EmbyQuery(query): EmbyQuery<AuthQuery>,
) -> ApiResult<Response> {
    item_image(&state, &headers, method, (&id, &image_type, None), query).await
}

pub(crate) async fn get_item_image_indexed(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    method: Method,
    Path((id, image_type, index)): Path<(String, String, String)>,
    EmbyQuery(query): EmbyQuery<AuthQuery>,
) -> ApiResult<Response> {
    item_image(
        &state,
        &headers,
        method,
        (&id, &image_type, Some(&index)),
        query,
    )
    .await
}

async fn item_image(
    state: &EmbyApiState,
    headers: &HeaderMap,
    method: Method,
    (id, image_type, index): (&str, &str, Option<&str>),
    query: AuthQuery,
) -> ApiResult<Response> {
    if !image_type.eq_ignore_ascii_case("Primary") && !image_type.eq_ignore_ascii_case("Backdrop") {
        return Err(missing("暂无图片"));
    }
    let identity = authenticate(state, headers, query.api_key.as_deref()).await?;
    let subject = ImageSubject::Item {
        user: &identity.user,
        id,
        image_type,
        index,
    };
    state
        .images
        .image(ImageRequest {
            subject,
            method,
            headers,
        })
        .await
}

pub(crate) async fn get_user_image(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    method: Method,
) -> ApiResult<Response> {
    // 登录页统一使用默认头像，避免暴露路径中的用户是否存在。
    state
        .images
        .image(ImageRequest {
            subject: ImageSubject::DefaultUserAvatar,
            method,
            headers: &headers,
        })
        .await
}

pub(crate) fn image_path_tag(path: Option<&str>) -> String {
    path.map(|path| format!("{:016x}", xxhash_rust::xxh3::xxh3_64(path.as_bytes())))
        .unwrap_or_default()
}
