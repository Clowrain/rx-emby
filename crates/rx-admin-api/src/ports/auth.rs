use crate::AdminResult;
use async_trait::async_trait;
use rx_core::models::User;
use std::net::IpAddr;

pub enum AdminLogin {
    Accepted { token: String, user: User },
    InvalidCredentials,
    RateLimited,
}

#[async_trait]
pub trait AdminAuthPort: Send + Sync {
    async fn login(&self, username: &str, password: &str, peer: IpAddr) -> AdminResult<AdminLogin>;
    async fn user_for_token(&self, token: &str) -> AdminResult<Option<User>>;
    async fn logout(&self, token: &str) -> AdminResult<()>;
}
