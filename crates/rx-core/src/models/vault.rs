use serde::{Deserialize, Serialize};

macro_rules! vault_enum {
    ($name:ident { $($variant:ident => $stored:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        pub enum $name {
            $(#[serde(rename = $stored)] $variant),+
        }

        impl $name {
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $stored),+ }
            }
        }

        impl std::str::FromStr for $name {
            type Err = crate::Error;

            fn from_str(stored: &str) -> crate::Result<Self> {
                match stored {
                    $($stored => Ok(Self::$variant),)+
                    _ => Err(crate::Error::InvalidInput(format!(
                        "{}: {stored}", stringify!($name)
                    ))),
                }
            }
        }
    };
}

vault_enum!(VaultMode {
    DirectShare => "direct_share",
    PermanentSharePurge => "permanent_share_purge",
});

vault_enum!(VaultInputKind {
    Share => "share",
    Magnet => "magnet",
    Ed2k => "ed2k",
});

vault_enum!(VaultStage {
    Queued => "queued",
    Receiving => "receiving",
    OfflineDownloading => "offline_downloading",
    Sharing => "sharing",
    Observing => "observing",
    Ingested => "ingested",
    Purged => "purged",
    ManualReview => "manual_review",
    Failed => "failed",
    Uncertain => "uncertain",
});

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultTaskInput {
    pub input_hash: String,
    pub mode: VaultMode,
    pub input_kind: VaultInputKind,
    pub input_raw: String,
}

/// Deadlines and timestamps use Unix seconds.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultTask {
    pub id: i64,
    #[serde(flatten)]
    pub input: VaultTaskInput,
    pub stage: VaultStage,
    #[serde(flatten)]
    pub progress: VaultTaskProgress,
    pub attempt_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VaultTaskProgress {
    pub remote_cid: Option<String>,
    pub remote_info_hash: Option<String>,
    pub share_code: Option<String>,
    pub receive_code: Option<String>,
    pub observe_until: Option<i64>,
    pub last_error: Option<String>,
}

impl VaultTask {
    pub fn can_transition_to(&self, next: VaultStage) -> bool {
        use VaultStage::*;

        matches!(
            (self.stage, next, self.input.mode, self.input.input_kind),
            (
                Receiving | OfflineDownloading | Sharing | Observing,
                ManualReview | Failed | Uncertain,
                _,
                _,
            ) | (
                Receiving,
                Ingested,
                VaultMode::DirectShare,
                VaultInputKind::Share
            ) | (
                Receiving,
                Sharing,
                VaultMode::PermanentSharePurge,
                VaultInputKind::Share
            ) | (
                Receiving,
                OfflineDownloading,
                VaultMode::PermanentSharePurge,
                VaultInputKind::Magnet | VaultInputKind::Ed2k,
            ) | (
                OfflineDownloading,
                OfflineDownloading | Sharing,
                VaultMode::PermanentSharePurge,
                _
            ) | (Sharing, Observing, VaultMode::PermanentSharePurge, _)
                | (
                    Observing,
                    Observing | Purged,
                    VaultMode::PermanentSharePurge,
                    _
                )
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultTaskEvent {
    pub id: i64,
    pub task_id: i64,
    pub from_stage: Option<VaultStage>,
    pub to_stage: VaultStage,
    pub action: String,
    pub detail: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct P115TempFile {
    pub file_id: String,
    pub source_path_hash: i64,
    pub expires_at: i64,
    pub deleted_at: Option<i64>,
    pub claim_until: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct P115Cooldown {
    pub until: i64,
    pub reason: String,
}
