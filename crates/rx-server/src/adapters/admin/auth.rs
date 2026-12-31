use super::{internal, AdminAdapter, AdminResult};
use async_trait::async_trait;
use rx_admin_api::ports::auth::{AdminAuthPort, AdminLogin};
use rx_core::{models::User, repo::UserRepo};
use rx_emby_api::{AccountBackend, LoginRequest, LoginResult};
use std::net::IpAddr;

#[async_trait]
impl AdminAuthPort for AdminAdapter {
    async fn login(&self, username: &str, password: &str, peer: IpAddr) -> AdminResult<AdminLogin> {
        let request = LoginRequest {
            username,
            password,
            client_ip: Some(peer),
            device_id: "rx-admin",
            device_name: "Web",
            client_name: "RX-Emby Admin",
        };
        match self.repos.login(request).await.map_err(internal)? {
            LoginResult::Accepted(account) if account.user.is_admin => {
                self.emby.disconnect_tokens(&account.revoked_tokens).await;
                Ok(AdminLogin::Accepted {
                    token: account.access.token,
                    user: account.user,
                })
            }
            LoginResult::Accepted(account) => {
                self.repos
                    .db
                    .revoke_access_token(&account.access.token)
                    .await
                    .map_err(internal)?;
                Ok(AdminLogin::InvalidCredentials)
            }
            LoginResult::InvalidCredentials => Ok(AdminLogin::InvalidCredentials),
            LoginResult::RateLimited => Ok(AdminLogin::RateLimited),
        }
    }

    async fn user_for_token(&self, token: &str) -> AdminResult<Option<User>> {
        let Some(access) = self
            .repos
            .db
            .get_access_token(token)
            .await
            .map_err(internal)?
        else {
            return Ok(None);
        };
        self.repos
            .db
            .get_user(&access.user_id)
            .await
            .map_err(internal)
    }

    async fn logout(&self, token: &str) -> AdminResult<()> {
        self.repos
            .db
            .revoke_access_token(token)
            .await
            .map_err(internal)?;
        self.emby.disconnect_tokens(&[token.to_owned()]).await;
        Ok(())
    }
}
