use dashmap::DashMap;
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// 每个连接使用有界队列；慢客户端被断开，避免后台广播积累内存。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HubEventKind {
    Sessions,
    LibraryChanged,
    UserDataChanged,
    Other,
}

#[derive(Clone, Debug)]
pub struct HubEvent {
    pub kind: HubEventKind,
    pub message: String,
}

impl HubEventKind {
    fn from_name(name: &str) -> Self {
        match name {
            "Sessions" => Self::Sessions,
            "LibraryChanged" => Self::LibraryChanged,
            "UserDataChanged" => Self::UserDataChanged,
            _ => Self::Other,
        }
    }
}

#[derive(Clone, Default)]
pub struct SessionHub {
    connections: Arc<DashMap<String, HubConnection>>,
}

struct HubConnection {
    token: String,
    user_id: String,
    is_admin: bool,
    tx: mpsc::Sender<HubEvent>,
    cancelled: CancellationToken,
}

impl SessionHub {
    pub fn register_with_role(
        &self,
        token: String,
        user_id: String,
        is_admin: bool,
    ) -> (String, mpsc::Receiver<HubEvent>, CancellationToken) {
        let id = uuid::Uuid::new_v4().to_string();
        let (tx, rx) = mpsc::channel(64);
        let cancelled = CancellationToken::new();
        self.connections.insert(
            id.clone(),
            HubConnection {
                token,
                user_id,
                is_admin,
                tx,
                cancelled: cancelled.clone(),
            },
        );
        (id, rx, cancelled)
    }

    pub fn unregister(&self, id: &str) {
        if let Some((_, connection)) = self.connections.remove(id) {
            connection.cancelled.cancel();
        }
    }

    pub fn broadcast(&self, user_id: Option<&str>, message_type: &str, data: serde_json::Value) {
        self.broadcast_where(message_type, data, |connection| {
            user_id.is_none_or(|id| id == connection.user_id)
        });
    }

    pub fn broadcast_admins(&self, message_type: &str, data: serde_json::Value) {
        self.broadcast_where(message_type, data, |connection| connection.is_admin);
    }

    fn broadcast_where(
        &self,
        message_type: &str,
        data: serde_json::Value,
        matches: impl Fn(&HubConnection) -> bool,
    ) {
        let event = HubEvent {
            kind: HubEventKind::from_name(message_type),
            message: serde_json::json!({"MessageType": message_type, "Data": data}).to_string(),
        };
        let mut evicted = Vec::new();
        for entry in self.connections.iter() {
            if matches(entry.value()) && entry.tx.try_send(event.clone()).is_err() {
                evicted.push(entry.key().clone());
            }
        }
        for id in evicted {
            self.unregister(&id);
        }
    }

    pub fn disconnect_tokens(&self, tokens: &[String]) {
        self.connections.retain(|_, connection| {
            if tokens.contains(&connection.token) {
                connection.cancelled.cancel();
                false
            } else {
                true
            }
        });
    }

    pub fn has_user_connections(&self, user_id: &str) -> bool {
        self.connections
            .iter()
            .any(|entry| entry.user_id == user_id)
    }
}
