//! easytier-web REST 客户端。
//!
//! 平台后端持 internal-auth-token 代表任意用户/机器操作，走 `/api/internal/*`；
//! 只读管理面（会话、机器）走同一令牌。所有错误统一成 [`WebError`]。

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::Config;

#[derive(Debug, thiserror::Error)]
pub enum WebError {
    #[error("easytier-web 请求失败：{0}")]
    Http(#[from] reqwest::Error),
    #[error("easytier-web 返回 {status}：{body}")]
    Status { status: u16, body: String },
}

pub type Result<T> = std::result::Result<T, WebError>;

impl WebError {
    /// 只用于日志：不包含上游响应体、URL、地址或令牌。
    pub fn safe_summary(&self) -> String {
        match self {
            WebError::Http(_) => "transport_error".to_string(),
            WebError::Status { status, .. } => format!("upstream_status_{status}"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionToken {
    pub token: String,
    pub client_url: String,
    pub machine_id: String,
    pub user_id: i64,
}

/// 官方封禁表里的一条设备记录。`id` 是 machine_id，只作不透明标识使用。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockedDeviceInfo {
    pub id: String,
    #[serde(default)]
    pub hostname: String,
    #[serde(default)]
    pub blocked_time: String,
    #[serde(default)]
    pub attempt_count: i64,
    #[serde(default)]
    pub last_attempt_time: Option<String>,
}

pub struct WebClient {
    http: reqwest::Client,
    base: String,
    token: String,
}

impl WebClient {
    pub fn new(cfg: &Config) -> Self {
        Self {
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(10))
                .build()
                .expect("构建 HTTP 客户端"),
            base: cfg.easytier_web_url.trim_end_matches('/').to_string(),
            token: cfg.internal_token.clone(),
        }
    }

    /// 轻量就绪探测：访问需要内部令牌的官方接口，只回报是否成功，不暴露地址或响应体。
    pub async fn probe_readiness(&self) -> bool {
        let url = format!("{}/api/internal/sessions", self.base);
        match self
            .http
            .get(url)
            .header("X-Internal-Auth", &self.token)
            .timeout(std::time::Duration::from_secs(2))
            .send()
            .await
        {
            Ok(resp) => resp.status().is_success(),
            Err(_) => false,
        }
    }

    async fn get_internal(&self, path: &str) -> Result<Value> {
        let url = format!("{}{}", self.base, path);
        let resp = self
            .http
            .get(url)
            .header("X-Internal-Auth", &self.token)
            .send()
            .await?;
        let status = resp.status();
        let body = resp.text().await?;
        if !status.is_success() {
            return Err(WebError::Status {
                status: status.as_u16(),
                body,
            });
        }
        Ok(serde_json::from_str(&body).unwrap_or(Value::Null))
    }

    /// 在线会话列表（含 machine_id / user_id / 客户端来源地址）。
    pub async fn list_sessions(&self) -> Result<Vec<SessionToken>> {
        let v = self.get_internal("/api/internal/sessions").await?;
        Ok(serde_json::from_value(v).unwrap_or_default())
    }

    /// 某个用户下的机器网络实例（透传原始结构，P1 只做在线状态展示）。
    pub async fn collect_network_info(
        &self,
        user_id: i64,
        machine_id: &str,
    ) -> Result<Value> {
        let path = format!(
            "/api/internal/users/{user_id}/machines/{machine_id}/networks/info"
        );
        let body = self
            .request(
                reqwest::Method::GET,
                &path,
                Some(r#"{"inst_ids":null}"#),
                &[("Content-Type", "application/json")],
            )
            .await?;
        Ok(serde_json::from_str(&body).unwrap_or(Value::Null))
    }

    pub async fn create_network(&self, auth: &SessionAuth, payload: &Value) -> Result<Value> {
        let body = self
            .request_with_cookie(
                reqwest::Method::POST,
                "/api/v1/networks",
                Some(&payload.to_string()),
                auth,
            )
            .await?;
        Ok(serde_json::from_str(&body).unwrap_or(Value::Null))
    }

    /// 用内部令牌把一组 managed network config 补丁写给某个设备。
    ///
    /// 只 PATCH 指定的实例（upsert / delete），不会覆盖该用户自己的 central 网络。
    pub async fn patch_managed_configs(
        &self,
        user_id: i64,
        machine_id: &str,
        payload: &Value,
    ) -> Result<()> {
        let url = format!(
            "{}/api/internal/users/{user_id}/machines/{machine_id}/networks",
            self.base
        );
        let resp = self
            .http
            .patch(url)
            .header("X-Internal-Auth", &self.token)
            .json(payload)
            .send()
            .await?;
        let status = resp.status();
        let body = resp.text().await?;
        if !status.is_success() {
            return Err(WebError::Status {
                status: status.as_u16(),
                body,
            });
        }
        Ok(())
    }

    pub async fn add_members(
        &self,
        auth: &SessionAuth,
        network_id: &str,
        payload: &Value,
    ) -> Result<Value> {
        let path = format!("/api/v1/networks/{network_id}/members");
        let body = self
            .request_with_cookie(reqwest::Method::POST, &path, Some(&payload.to_string()), auth)
            .await?;
        Ok(serde_json::from_str(&body).unwrap_or(Value::Null))
    }

    pub async fn update_member(
        &self,
        auth: &SessionAuth,
        network_id: &str,
        device_id: &str,
        payload: &Value,
    ) -> Result<Value> {
        let path = format!("/api/v1/networks/{network_id}/members/{device_id}");
        let body = self
            .request_with_cookie(reqwest::Method::PATCH, &path, Some(&payload.to_string()), auth)
            .await?;
        Ok(serde_json::from_str(&body).unwrap_or(Value::Null))
    }

    pub async fn remove_member(
        &self,
        auth: &SessionAuth,
        network_id: &str,
        device_id: &str,
    ) -> Result<Value> {
        let path = format!("/api/v1/networks/{network_id}/members/{device_id}");
        let body = self
            .request_with_cookie(reqwest::Method::DELETE, &path, None, auth)
            .await?;
        Ok(serde_json::from_str(&body).unwrap_or(Value::Null))
    }

    pub async fn generate_credential(
        &self,
        auth: &SessionAuth,
        network_id: &str,
        payload: &Value,
    ) -> Result<Value> {
        let path = format!("/api/v1/networks/{network_id}/credentials");
        let body = self
            .request_with_cookie(reqwest::Method::POST, &path, Some(&payload.to_string()), auth)
            .await?;
        Ok(serde_json::from_str(&body).unwrap_or(Value::Null))
    }

    pub async fn revoke_credential(
        &self,
        auth: &SessionAuth,
        network_id: &str,
        credential_id: &str,
    ) -> Result<Value> {
        let path = format!("/api/v1/networks/{network_id}/credentials/{credential_id}");
        let body = self
            .request_with_cookie(reqwest::Method::DELETE, &path, None, auth)
            .await?;
        Ok(serde_json::from_str(&body).unwrap_or(Value::Null))
    }

    pub async fn update_network(
        &self,
        auth: &SessionAuth,
        network_id: &str,
        payload: &Value,
    ) -> Result<Value> {
        let path = format!("/api/v1/networks/{network_id}");
        let body = self
            .request_with_cookie(reqwest::Method::PATCH, &path, Some(&payload.to_string()), auth)
            .await?;
        Ok(serde_json::from_str(&body).unwrap_or(Value::Null))
    }

    pub async fn delete_network(&self, auth: &SessionAuth, network_id: &str) -> Result<()> {
        let path = format!("/api/v1/networks/{network_id}");
        self.request_with_cookie(reqwest::Method::DELETE, &path, None, auth)
            .await?;
        Ok(())
    }

    /// 设置设备别名（官方 `devices.alias`，最长 64 字符；空串表示清除）。
    pub async fn set_device_alias(
        &self,
        auth: &SessionAuth,
        machine_id: &str,
        alias: &str,
    ) -> Result<()> {
        let path = format!("/api/v1/machines/{machine_id}/alias");
        let body = serde_json::json!({ "alias": alias }).to_string();
        self.request_with_cookie(reqwest::Method::PUT, &path, Some(&body), auth)
            .await?;
        Ok(())
    }

    /// 删除设备；`block=true` 时同时写入官方封禁表，设备重连会被拒绝。
    pub async fn delete_machine(
        &self,
        auth: &SessionAuth,
        machine_id: &str,
        block: bool,
    ) -> Result<()> {
        let path = format!("/api/v1/machines/{machine_id}?block={block}");
        self.request_with_cookie(reqwest::Method::DELETE, &path, None, auth)
            .await?;
        Ok(())
    }

    /// 当前用户在官方控制面的封禁设备列表。
    pub async fn list_blocked_devices(&self, auth: &SessionAuth) -> Result<Vec<BlockedDeviceInfo>> {
        let body = self
            .request_with_cookie(
                reqwest::Method::GET,
                "/api/v1/blocked-devices",
                None,
                auth,
            )
            .await?;
        let value: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
        Ok(serde_json::from_value(
            value
                .get("blocked")
                .cloned()
                .unwrap_or_else(|| serde_json::json!([])),
        )
        .unwrap_or_default())
    }

    /// 解除设备封禁；官方对不存在的记录同样返回成功。
    pub async fn unblock_device(&self, auth: &SessionAuth, machine_id: &str) -> Result<()> {
        let path = format!("/api/v1/blocked-devices/{machine_id}");
        self.request_with_cookie(reqwest::Method::DELETE, &path, None, auth)
            .await?;
        Ok(())
    }

    /// 断开指定用户的在线会话（内部令牌，管理员可用）。
    pub async fn disconnect_device(&self, user_id: i64, machine_id: &str) -> Result<()> {
        let path = format!("/api/internal/users/{user_id}/sessions/{machine_id}");
        self.request(reqwest::Method::DELETE, &path, None, &[]).await?;
        Ok(())
    }

    /// 用用户名与口令登录官方 easytier-web，返回带会话 cookie 的客户端。
    pub async fn login(&self, username: &str, password: &str) -> Result<SessionAuth> {
        let url = format!("{}/api/v1/auth/login", self.base);
        let resp = self
            .http
            .post(url)
            .json(&serde_json::json!({"username": username, "password": password}))
            .send()
            .await?;
        let status = resp.status();
        if !status.is_success() {
            return Err(WebError::Status {
                status: status.as_u16(),
                body: resp.text().await.unwrap_or_default(),
            });
        }
        let cookie = resp
            .headers()
            .get_all(reqwest::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .map(|v| v.split(';').next().unwrap_or("").to_string())
            .collect::<Vec<_>>()
            .join("; ");
        Ok(SessionAuth { cookie })
    }

    async fn request(&self, method: reqwest::Method, path: &str, body: Option<&str>, extra: &[(&str, &str)]) -> Result<String> {
        let url = format!("{}{}", self.base, path);
        let mut req = self
            .http
            .request(method, url)
            .header("X-Internal-Auth", &self.token);
        for (k, v) in extra {
            req = req.header(*k, *v);
        }
        if let Some(b) = body {
            req = req.body(b.to_string());
        }
        let resp = req.send().await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(WebError::Status {
                status: status.as_u16(),
                body: text,
            });
        }
        Ok(text)
    }

    async fn request_with_cookie(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&str>,
        auth: &SessionAuth,
    ) -> Result<String> {
        let url = format!("{}{}", self.base, path);
        let mut req = self
            .http
            .request(method, url)
            .header("X-Internal-Auth", &self.token)
            .header("Cookie", &auth.cookie);
        if let Some(b) = body {
            req = req.header("Content-Type", "application/json").body(b.to_string());
        }
        let resp = req.send().await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(WebError::Status {
                status: status.as_u16(),
                body: text,
            });
        }
        Ok(text)
    }
}

/// 官方 easytier-web 的登录会话（cookie）。
#[derive(Debug, Clone)]
pub struct SessionAuth {
    pub cookie: String,
}
