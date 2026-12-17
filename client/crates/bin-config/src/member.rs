//! 成员档案（`members.bin.toml`）。
//!
//! v0.5 是**本地成员簿**：不触云、不做账号，只把「这台网络里有谁、什么角色」
//! 记在本机，邀请时复用已有的 `bin://` 分享链接。
//!
//! 角色只是本机策略标签：「访客默认拒绝」目前是界面提示 + 本机 ACL 建议，
//! 不是网络内强制；中心房间的 ACL 策略由中心下发。

use serde::{Deserialize, Serialize};

use crate::error::{ConfigError, Result};
use crate::time::now_iso8601;

pub const MEMBER_SCHEMA_VERSION: u32 = 1;
pub const NAME_MAX_CHARS: usize = 64;
pub const NOTE_MAX_CHARS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemberRole {
    /// 所有者：本机的主人，默认信任。
    Owner,
    /// 成员：正常参与者。
    Member,
    /// 访客：默认拒绝，需要显式放行。
    Guest,
}

impl MemberRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Member => "member",
            Self::Guest => "guest",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberProfile {
    pub id: String,
    pub name: String,
    pub role: MemberRole,
    /// 绑定的实例（可空）：邀请时默认用这个网络。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// 最近一次生成邀请的时间（ISO 8601）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_invited_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl MemberProfile {
    pub fn new(name: &str, role: MemberRole) -> Self {
        let now = now_iso8601();
        Self {
            id: uuid::Uuid::now_v7().to_string(),
            name: name.trim().to_string(),
            role,
            instance_id: None,
            note: String::new(),
            last_invited_at: None,
            created_at: now.clone(),
            updated_at: now,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.name.is_empty() {
            return Err(ConfigError::validation("member.name", "must not be empty"));
        }
        if self.name.chars().count() > NAME_MAX_CHARS {
            return Err(ConfigError::validation(
                "member.name",
                format!("length must be <= {NAME_MAX_CHARS} chars"),
            ));
        }
        if self.name.chars().any(|c| c.is_control()) {
            return Err(ConfigError::validation(
                "member.name",
                "must not contain control characters",
            ));
        }
        if self.note.chars().count() > NOTE_MAX_CHARS {
            return Err(ConfigError::validation(
                "member.note",
                format!("length must be <= {NOTE_MAX_CHARS} chars"),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberBook {
    pub schema_version: u32,
    #[serde(default)]
    pub members: Vec<MemberProfile>,
}

impl Default for MemberBook {
    fn default() -> Self {
        Self {
            schema_version: MEMBER_SCHEMA_VERSION,
            members: Vec::new(),
        }
    }
}

impl MemberBook {
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != MEMBER_SCHEMA_VERSION {
            return Err(ConfigError::UnsupportedSchema {
                found: self.schema_version,
                expected: MEMBER_SCHEMA_VERSION,
            });
        }
        let mut seen = std::collections::HashSet::new();
        for m in &self.members {
            m.validate()?;
            if !seen.insert(m.name.as_str()) {
                return Err(ConfigError::validation(
                    "member.name",
                    format!("duplicate member name: `{}`", m.name),
                ));
            }
        }
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<&MemberProfile> {
        self.members.iter().find(|m| m.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_round_trips_lowercase() {
        assert_eq!(serde_json::to_string(&MemberRole::Guest).unwrap(), "\"guest\"");
    }

    #[test]
    fn rejects_empty_name_and_long_note() {
        let mut m = MemberProfile::new("小李", MemberRole::Member);
        m.validate().unwrap();
        m.name = " ".into();
        m.name = m.name.trim().into();
        assert!(m.validate().is_err());
        m.name = "ok".into();
        m.note = "x".repeat(NOTE_MAX_CHARS + 1);
        assert!(m.validate().is_err());
    }

    #[test]
    fn book_rejects_duplicate_names() {
        let mut a = MemberProfile::new("小李", MemberRole::Member);
        let mut b = MemberProfile::new("小李", MemberRole::Guest);
        b.id = "other".into();
        a.name = "same".into();
        b.name = "same".into();
        let book = MemberBook {
            schema_version: MEMBER_SCHEMA_VERSION,
            members: vec![a, b],
        };
        assert!(book.validate().is_err());
    }
}
