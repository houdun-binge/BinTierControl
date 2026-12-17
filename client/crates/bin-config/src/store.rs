//! 配置读写与磁盘布局落地。

use std::path::{Path, PathBuf};

use crate::error::{ConfigError, Result};
use crate::acl::{AclBook, AclRule, ACL_SCHEMA_VERSION};
use crate::member::{MemberBook, MemberProfile, MEMBER_SCHEMA_VERSION};
use crate::network::{normalize_cidr, NetworkBook, NetworkProfile, NETWORK_SCHEMA_VERSION};
use crate::paths::{BinPaths, INSTANCE_FILE};
use crate::render::build_core_toml;
use crate::schema::{GlobalConfig, InstanceConfig};
use crate::server::{ServerBook, ServerProfile, SERVER_SCHEMA_VERSION};
use crate::service::{
    ServiceBook, ServiceKind, ServiceProfile, SERVICE_SCHEMA_VERSION,
};
use crate::time::now_iso8601;

/// 配置仓储。所有落盘都走这里，便于统一加锁、审计、原子写。
pub struct ConfigStore {
    paths: BinPaths,
}

impl ConfigStore {
    pub fn new(paths: BinPaths) -> Self {
        Self { paths }
    }

    pub fn paths(&self) -> &BinPaths {
        &self.paths
    }

    // -- global -------------------------------------------------------------

    /// 读取全局配置；文件不存在时写入默认值再返回。
    pub fn global(&self) -> Result<GlobalConfig> {
        self.paths.ensure_layout()?;
        let path = self.paths.global_file();
        if !path.exists() {
            let cfg = GlobalConfig::default();
            self.save_global(&cfg)?;
            return Ok(cfg);
        }
        let mut cfg: GlobalConfig = toml::from_str(&read_to_string(&path)?)
            .map_err(|source| ConfigError::Parse { path, source })?;
        // 旧版本可能把默认内核留在 2.6.4；客户端唯一支持 2.7.1，读取时静默迁移。
        let mut migrated = false;
        if cfg.default_kernel_version != crate::REQUIRED_KERNEL_VERSION {
            cfg.default_kernel_version = crate::REQUIRED_KERNEL_VERSION.to_string();
            migrated = true;
        }
        if cfg.recommended_kernel_version.as_deref() != Some(crate::REQUIRED_KERNEL_VERSION) {
            cfg.recommended_kernel_version =
                Some(crate::REQUIRED_KERNEL_VERSION.to_string());
            migrated = true;
        }
        cfg.validate()?;
        if migrated {
            // 迁移结果立刻落盘，避免每次读取都重复改正。
            self.save_global(&cfg)?;
        }
        Ok(cfg)
    }

    pub fn save_global(&self, cfg: &GlobalConfig) -> Result<()> {
        cfg.validate()?;
        let body = toml::to_string_pretty(cfg)?;
        atomic_write(&self.paths.global_file(), &body)
    }

    // -- instance -----------------------------------------------------------

    pub fn instance(&self, id: &str) -> Result<InstanceConfig> {
        BinPaths::safe_id(id)?;
        let path = self.paths.instance_config(id);
        if !path.exists() {
            return Err(ConfigError::InstanceNotFound(id.to_string()));
        }
        let mut cfg: InstanceConfig = toml::from_str(&read_to_string(&path)?)
            .map_err(|source| ConfigError::Parse { path, source })?;
        // 旧实例可能记着 2.6.4；客户端只允许 2.7.1，读取时静默迁移并落盘。
        if cfg.kernel_version != crate::REQUIRED_KERNEL_VERSION {
            cfg.kernel_version = crate::REQUIRED_KERNEL_VERSION.to_string();
            cfg.validate()?;
            self.save_instance(&cfg)?;
        }
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn save_instance(&self, cfg: &InstanceConfig) -> Result<()> {
        cfg.validate()?;
        BinPaths::safe_id(&cfg.id)?;
        let dir = self.paths.instance_dir(&cfg.id);
        std::fs::create_dir_all(&dir).map_err(|e| ConfigError::io(&dir, e))?;
        let body = toml::to_string_pretty(cfg)?;
        atomic_write(&self.paths.instance_config(&cfg.id), &body)
    }

    /// 新建实例。目录已存在则报错，避免覆盖。
    pub fn create_instance(&self, cfg: &InstanceConfig) -> Result<PathBuf> {
        cfg.validate()?;
        BinPaths::safe_id(&cfg.id)?;
        let dir = self.paths.instance_dir(&cfg.id);
        if dir.exists() {
            return Err(ConfigError::Other(format!(
                "instance directory already exists: {}",
                dir.display()
            )));
        }
        std::fs::create_dir_all(self.paths.logs_dir(&cfg.id))
            .map_err(|e| ConfigError::io(&dir, e))?;
        self.save_instance(cfg)?;
        Ok(dir)
    }

    pub fn list_instances(&self) -> Result<Vec<InstanceConfig>> {
        let root = self.paths.instances_dir();
        let mut out = Vec::new();
        let entries = match std::fs::read_dir(&root) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(ConfigError::io(&root, e)),
        };
        for entry in entries {
            let entry = entry.map_err(|e| ConfigError::io(&root, e))?;
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            if !dir.join(INSTANCE_FILE).exists() {
                continue;
            }
            let id = match dir.file_name().and_then(|s| s.to_str()) {
                Some(s) => s.to_string(),
                None => continue,
            };
            // 单个实例坏掉不应让整个列表失败。
            match self.instance(&id) {
                Ok(cfg) => out.push(cfg),
                Err(_) => continue,
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        Ok(out)
    }

    /// 删除实例目录。只在目录确实是 BinTierControl 实例目录时才动手。
    pub fn delete_instance(&self, id: &str) -> Result<()> {
        BinPaths::safe_id(id)?;
        let dir = self.paths.instance_dir(id);
        if !dir.join(INSTANCE_FILE).exists() {
            return Err(ConfigError::InstanceNotFound(id.to_string()));
        }
        // 防误删：必须是 instances/ 的直接子目录。
        let parent = dir.parent().map(Path::to_path_buf);
        if parent.as_deref() != Some(self.paths.instances_dir().as_path()) {
            return Err(ConfigError::Other(format!(
                "refusing to delete {}: not a direct child of instances/",
                dir.display()
            )));
        }
        std::fs::remove_dir_all(&dir).map_err(|e| ConfigError::io(&dir, e))
    }

    // -- 网络档案 -----------------------------------------------------------

    /// 读全部网络档案。文件不存在返回空表（**不创建文件**：读操作不该有副作用）。
    pub fn networks(&self) -> Result<Vec<NetworkProfile>> {
        let path = self.paths.networks_file();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let book: NetworkBook = toml::from_str(&read_to_string(&path)?)
            .map_err(|source| ConfigError::Parse { path, source })?;
        book.validate()?;
        Ok(book.networks)
    }

    /// 按名字取一条档案。
    pub fn network(&self, name: &str) -> Result<Option<NetworkProfile>> {
        Ok(self.networks()?.into_iter().find(|p| p.name == name))
    }

    /// 新建或更新一条档案。
    ///
    /// `note` 传空串 = 清空备注；`cidr` 传 `None` / 空串 = 清空网段。
    /// `created_at` 保留首次写入的时间，只有 `updated_at` 会变。
    /// 档案落在**网络名**上，因此改实例的网络名等于换了一个网络，旧档案会留下来
    /// （实例删空后再建同名网络，备注就还在 —— 这是刻意的）。
    pub fn upsert_network(
        &self,
        name: &str,
        note: &str,
        cidr: Option<&str>,
    ) -> Result<NetworkProfile> {
        self.paths.ensure_layout()?;
        let cidr = match cidr {
            Some(c) => normalize_cidr(c)?,
            None => None,
        };

        let mut book = NetworkBook {
            schema_version: NETWORK_SCHEMA_VERSION,
            networks: self.networks()?,
        };

        let now = now_iso8601();
        let profile = match book.networks.iter_mut().find(|p| p.name == name.trim()) {
            Some(existing) => {
                existing.note = note.trim().to_string();
                existing.cidr = cidr;
                existing.updated_at = now;
                existing.clone()
            }
            None => {
                let mut p = NetworkProfile::new(name);
                p.note = note.trim().to_string();
                p.cidr = cidr;
                book.networks.push(p.clone());
                p
            }
        };
        profile.validate()?;

        book.networks.sort_by(|a, b| a.name.cmp(&b.name));
        let body = toml::to_string_pretty(&book)?;
        atomic_write(&self.paths.networks_file(), &body)?;
        Ok(profile)
    }

    // -- 服务器节点档案 ------------------------------------------------------

    /// 读全部服务器档案。文件不存在返回空表（**不创建文件**：读操作不该有副作用）。
    pub fn servers(&self) -> Result<Vec<ServerProfile>> {
        let path = self.paths.servers_file();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let book: ServerBook = toml::from_str(&read_to_string(&path)?)
            .map_err(|source| ConfigError::Parse { path, source })?;
        book.validate()?;
        Ok(book.servers)
    }

    /// 新增一条服务器档案（名字查重）。`note` 传空串 = 无备注。
    pub fn add_server(&self, name: &str, addr: &str, note: &str) -> Result<ServerProfile> {
        self.paths.ensure_layout()?;
        let mut book = self.server_book()?;
        if book.find_by_name(name.trim()).is_some() {
            return Err(ConfigError::validation(
                "server.name",
                format!("server name already exists: `{}`", name.trim()),
            ));
        }
        let mut profile = ServerProfile::new(name, addr);
        profile.note = note.trim().to_string();
        profile.validate()?;
        book.servers.push(profile.clone());
        self.save_server_book(book)?;
        Ok(profile)
    }

    /// 按 id 更新一条档案。名字改给自己以外的人要查重；`note` 传空串 = 清空备注。
    pub fn update_server(
        &self,
        id: &str,
        name: &str,
        addr: &str,
        note: &str,
    ) -> Result<ServerProfile> {
        self.paths.ensure_layout()?;
        let mut book = self.server_book()?;
        let profile = book.get(id).ok_or_else(|| {
            ConfigError::Other(format!("server not found: {id}"))
        })?;
        let clash = book
            .servers
            .iter()
            .any(|s| s.id != id && s.name == name.trim());
        if clash {
            return Err(ConfigError::validation(
                "server.name",
                format!("server name already exists: `{}`", name.trim()),
            ));
        }
        let mut updated = profile.clone();
        updated.name = name.trim().to_string();
        updated.addr = addr.trim().to_string();
        updated.note = note.trim().to_string();
        updated.updated_at = now_iso8601();
        updated.validate()?;
        *book.servers.iter_mut().find(|s| s.id == id).unwrap() = updated.clone();
        self.save_server_book(book)?;
        Ok(updated)
    }

    /// 按 id 删除档案。不存在则报错。
    pub fn delete_server(&self, id: &str) -> Result<()> {
        self.paths.ensure_layout()?;
        let mut book = self.server_book()?;
        let before = book.servers.len();
        book.servers.retain(|s| s.id != id);
        if book.servers.len() == before {
            return Err(ConfigError::Other(format!("server not found: {id}")));
        }
        self.save_server_book(book)
    }

    fn server_book(&self) -> Result<ServerBook> {
        let book = ServerBook {
            schema_version: SERVER_SCHEMA_VERSION,
            servers: self.servers()?,
        };
        // 已有账本若损坏（schema 不符等），在写路径上提前报错而不是落半截。
        book.validate()?;
        Ok(book)
    }

    fn save_server_book(&self, book: ServerBook) -> Result<()> {
        book.validate()?;
        let mut servers = book.servers;
        servers.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        let book = ServerBook {
            schema_version: SERVER_SCHEMA_VERSION,
            servers,
        };
        let body = toml::to_string_pretty(&book)?;
        atomic_write(&self.paths.servers_file(), &body)
    }

    // -- 服务档案 -----------------------------------------------------------

    /// 读全部服务档案（按名字排序）。文件不存在返回空表，不创建文件。
    pub fn services(&self) -> Result<Vec<ServiceProfile>> {
        let path = self.paths.services_file();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let book: ServiceBook = toml::from_str(&read_to_string(&path)?)
            .map_err(|source| ConfigError::Parse { path, source })?;
        book.validate()?;
        Ok(book.services)
    }

    /// 按 id 取一条服务档案。
    pub fn service(&self, id: &str) -> Result<Option<ServiceProfile>> {
        Ok(self.services()?.into_iter().find(|s| s.id == id))
    }

    /// 新增一条服务档案（名字查重）。
    #[allow(clippy::too_many_arguments)]
    pub fn add_service(
        &self,
        name: &str,
        kind: ServiceKind,
        instance_id: &str,
        host: &str,
        port: u16,
        username: &str,
        note: &str,
    ) -> Result<ServiceProfile> {
        self.paths.ensure_layout()?;
        let mut book = self.service_book()?;
        if book.find_by_name(name.trim()).is_some() {
            return Err(ConfigError::validation(
                "service.name",
                format!("service name already exists: `{}`", name.trim()),
            ));
        }
        let mut profile = ServiceProfile::new(name, kind, instance_id, host, port);
        profile.username = username.trim().to_string();
        profile.note = note.trim().to_string();
        profile.validate()?;
        book.services.push(profile.clone());
        self.save_service_book(book)?;
        Ok(profile)
    }

    /// 按 id 全量更新一条服务档案（名字改给别人要查重）。
    #[allow(clippy::too_many_arguments)]
    pub fn update_service(
        &self,
        id: &str,
        name: &str,
        kind: ServiceKind,
        instance_id: &str,
        host: &str,
        port: u16,
        username: &str,
        note: &str,
    ) -> Result<ServiceProfile> {
        self.paths.ensure_layout()?;
        let mut book = self.service_book()?;
        let current = book
            .get(id)
            .ok_or_else(|| ConfigError::Other(format!("service not found: {id}")))?
            .clone();
        let clash = book
            .services
            .iter()
            .any(|s| s.id != id && s.name == name.trim());
        if clash {
            return Err(ConfigError::validation(
                "service.name",
                format!("service name already exists: `{}`", name.trim()),
            ));
        }
        let mut updated = current;
        updated.name = name.trim().to_string();
        updated.kind = kind;
        updated.instance_id = instance_id.trim().to_string();
        updated.host = host.trim().to_string();
        updated.port = port;
        updated.username = username.trim().to_string();
        updated.note = note.trim().to_string();
        updated.updated_at = now_iso8601();
        updated.validate()?;
        *book.services.iter_mut().find(|s| s.id == id).unwrap() = updated.clone();
        self.save_service_book(book)?;
        Ok(updated)
    }

    /// 按 id 删除服务档案。不存在则报错。
    pub fn delete_service(&self, id: &str) -> Result<()> {
        self.paths.ensure_layout()?;
        let mut book = self.service_book()?;
        let before = book.services.len();
        book.services.retain(|s| s.id != id);
        if book.services.len() == before {
            return Err(ConfigError::Other(format!("service not found: {id}")));
        }
        self.save_service_book(book)
    }

    fn service_book(&self) -> Result<ServiceBook> {
        let book = ServiceBook {
            schema_version: SERVICE_SCHEMA_VERSION,
            services: self.services()?,
        };
        book.validate()?;
        Ok(book)
    }

    fn save_service_book(&self, book: ServiceBook) -> Result<()> {
        book.validate()?;
        let mut services = book.services;
        services.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        let book = ServiceBook {
            schema_version: SERVICE_SCHEMA_VERSION,
            services,
        };
        let body = toml::to_string_pretty(&book)?;
        atomic_write(&self.paths.services_file(), &body)
    }

    // -- ACL 规则 -----------------------------------------------------------

    /// 读全部 ACL 规则（按名字排序）。文件不存在返回空表。
    pub fn acl_rules(&self) -> Result<Vec<AclRule>> {
        let path = self.paths.acl_file();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let book: AclBook = toml::from_str(&read_to_string(&path)?)
            .map_err(|source| ConfigError::Parse { path, source })?;
        book.validate()?;
        Ok(book.rules)
    }

    /// 新增一条 ACL 规则（名字查重）。
    pub fn add_acl_rule(&self, mut rule: AclRule) -> Result<AclRule> {
        self.paths.ensure_layout()?;
        let mut book = self.acl_book()?;
        if book.rules.iter().any(|r| r.name == rule.name) {
            return Err(ConfigError::validation(
                "acl.name",
                format!("acl rule name already exists: `{}`", rule.name),
            ));
        }
        let now = now_iso8601();
        rule.created_at = now.clone();
        rule.updated_at = now;
        rule.validate()?;
        book.rules.push(rule.clone());
        self.save_acl_book(book)?;
        Ok(rule)
    }

    /// 按 id 全量更新一条规则（保留 created_at）。
    pub fn update_acl_rule(&self, id: &str, mut rule: AclRule) -> Result<AclRule> {
        self.paths.ensure_layout()?;
        let mut book = self.acl_book()?;
        let current = book
            .get(id)
            .ok_or_else(|| ConfigError::Other(format!("acl rule not found: {id}")))?
            .clone();
        if book
            .rules
            .iter()
            .any(|r| r.id != id && r.name == rule.name)
        {
            return Err(ConfigError::validation(
                "acl.name",
                format!("acl rule name already exists: `{}`", rule.name),
            ));
        }
        rule.id = current.id;
        rule.created_at = current.created_at;
        rule.updated_at = now_iso8601();
        rule.validate()?;
        *book.rules.iter_mut().find(|r| r.id == id).unwrap() = rule.clone();
        self.save_acl_book(book)?;
        Ok(rule)
    }

    /// 按 id 删除规则。不存在则报错。
    pub fn delete_acl_rule(&self, id: &str) -> Result<()> {
        self.paths.ensure_layout()?;
        let mut book = self.acl_book()?;
        let before = book.rules.len();
        book.rules.retain(|r| r.id != id);
        if book.rules.len() == before {
            return Err(ConfigError::Other(format!("acl rule not found: {id}")));
        }
        self.save_acl_book(book)
    }

    fn acl_book(&self) -> Result<AclBook> {
        let book = AclBook {
            schema_version: ACL_SCHEMA_VERSION,
            rules: self.acl_rules()?,
        };
        book.validate()?;
        Ok(book)
    }

    fn save_acl_book(&self, book: AclBook) -> Result<()> {
        book.validate()?;
        let mut rules = book.rules;
        rules.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        let book = AclBook {
            schema_version: ACL_SCHEMA_VERSION,
            rules,
        };
        let body = toml::to_string_pretty(&book)?;
        atomic_write(&self.paths.acl_file(), &body)
    }

    // -- 成员簿 -------------------------------------------------------------

    pub fn members(&self) -> Result<Vec<MemberProfile>> {
        let path = self.paths.members_file();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let book: MemberBook = toml::from_str(&read_to_string(&path)?)
            .map_err(|source| ConfigError::Parse { path, source })?;
        book.validate()?;
        Ok(book.members)
    }

    pub fn add_member(&self, mut member: MemberProfile) -> Result<MemberProfile> {
        self.paths.ensure_layout()?;
        let mut book = self.member_book()?;
        if book.members.iter().any(|m| m.name == member.name) {
            return Err(ConfigError::validation(
                "member.name",
                format!("member name already exists: `{}`", member.name),
            ));
        }
        let now = now_iso8601();
        member.created_at = now.clone();
        member.updated_at = now;
        member.validate()?;
        book.members.push(member.clone());
        self.save_member_book(book)?;
        Ok(member)
    }

    pub fn update_member(&self, id: &str, mut member: MemberProfile) -> Result<MemberProfile> {
        self.paths.ensure_layout()?;
        let mut book = self.member_book()?;
        let current = book
            .get(id)
            .ok_or_else(|| ConfigError::Other(format!("member not found: {id}")))?
            .clone();
        if book
            .members
            .iter()
            .any(|m| m.id != id && m.name == member.name)
        {
            return Err(ConfigError::validation(
                "member.name",
                format!("member name already exists: `{}`", member.name),
            ));
        }
        member.id = current.id;
        member.created_at = current.created_at;
        member.last_invited_at = current.last_invited_at;
        member.updated_at = now_iso8601();
        member.validate()?;
        *book.members.iter_mut().find(|m| m.id == id).unwrap() = member.clone();
        self.save_member_book(book)?;
        Ok(member)
    }

    pub fn delete_member(&self, id: &str) -> Result<()> {
        self.paths.ensure_layout()?;
        let mut book = self.member_book()?;
        let before = book.members.len();
        book.members.retain(|m| m.id != id);
        if book.members.len() == before {
            return Err(ConfigError::Other(format!("member not found: {id}")));
        }
        self.save_member_book(book)
    }

    /// 记录一次邀请：更新绑定实例与最近邀请时间。
    pub fn mark_member_invited(
        &self,
        id: &str,
        instance_id: &str,
    ) -> Result<MemberProfile> {
        self.paths.ensure_layout()?;
        let mut book = self.member_book()?;
        let member = book
            .members
            .iter_mut()
            .find(|m| m.id == id)
            .ok_or_else(|| ConfigError::Other(format!("member not found: {id}")))?;
        member.instance_id = Some(instance_id.to_string());
        member.last_invited_at = Some(now_iso8601());
        member.updated_at = now_iso8601();
        let updated = member.clone();
        self.save_member_book(book)?;
        Ok(updated)
    }

    fn member_book(&self) -> Result<MemberBook> {
        let book = MemberBook {
            schema_version: MEMBER_SCHEMA_VERSION,
            members: self.members()?,
        };
        book.validate()?;
        Ok(book)
    }

    fn save_member_book(&self, book: MemberBook) -> Result<()> {
        book.validate()?;
        let mut members = book.members;
        members.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        let book = MemberBook {
            schema_version: MEMBER_SCHEMA_VERSION,
            members,
        };
        let body = toml::to_string_pretty(&book)?;
        atomic_write(&self.paths.members_file(), &body)
    }

    // -- core.toml（生成物） -------------------------------------------------

    /// 渲染并写入 `core.toml`，写后置只读。
    ///
    /// 中心构建在落盘前清空 `[[peer]]`：即使磁盘上残留旧配置、或有别的入口
    /// 直接调到这里，内核也不会拿到任何用户手填的服务器地址。
    pub fn write_core_toml(&self, cfg: &InstanceConfig, network_secret: &str) -> Result<PathBuf> {
        let path = self.paths.core_toml(&cfg.id);
        let mut safe = cfg.clone();
        if crate::center::CENTER_ONLY {
            safe.peers.clear();
        }
        let body = build_core_toml(&safe, network_secret, &now_iso8601())?;
        atomic_write(&path, &body)?;
        set_readonly(&path)?;
        Ok(path)
    }
}

fn read_to_string(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).map_err(|e| ConfigError::io(path, e))
}

/// 原子写：先写 `.tmp` 再改名。Windows 上目标存在时先移除。
pub fn atomic_write(path: &Path, body: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| ConfigError::io(parent, e))?;
    }
    // 上一次可能被置了只读。
    clear_readonly(path);

    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, body).map_err(|e| ConfigError::io(&tmp, e))?;

    #[cfg(windows)]
    if path.exists() {
        std::fs::remove_file(path).map_err(|e| ConfigError::io(path, e))?;
    }

    std::fs::rename(&tmp, path).map_err(|e| ConfigError::io(path, e))
}

fn set_readonly(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(path)
            .map_err(|e| ConfigError::io(path, e))?
            .permissions();
        perms.set_mode(0o400);
        std::fs::set_permissions(path, perms).map_err(|e| ConfigError::io(path, e))?;
    }
    #[cfg(not(unix))]
    {
        let mut perms = std::fs::metadata(path)
            .map_err(|e| ConfigError::io(path, e))?
            .permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(path, perms).map_err(|e| ConfigError::io(path, e))?;
    }
    Ok(())
}

fn clear_readonly(path: &Path) {
    if !path.exists() {
        return;
    }
    if let Ok(meta) = std::fs::metadata(path) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = std::fs::set_permissions(path, perms);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::PeerEntry;

    fn store() -> (ConfigStore, PathBuf) {
        let base = std::env::temp_dir().join(format!("bintier-cfg-{}", uuid::Uuid::new_v4()));
        (ConfigStore::new(BinPaths::with_base(&base)), base)
    }

    fn sample(name: &str) -> InstanceConfig {
        let mut cfg = InstanceConfig::new(name);
        cfg.network.name = name.to_string();
        let id = cfg.id.clone();
        cfg.network.secret_ref = format!("dpapi:{id}");
        cfg.network.ipv4 = Some("10.126.126.10".into());
        cfg.peers.push(PeerEntry {
            uri: "tcp://public.easytier.cn:11010".into(),
        });
        cfg
    }

    #[test]
    fn global_is_created_with_stable_default() {
        let (s, base) = store();
        let g = s.global().unwrap();
        assert_eq!(g.default_kernel_version, "2.7.1");
        assert!(s.paths().global_file().exists());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn legacy_global_kernel_is_migrated_to_required_version() {
        let (s, base) = store();
        let mut g = GlobalConfig::default();
        g.default_kernel_version = "2.6.4".into();
        g.recommended_kernel_version = Some("2.6.4".into());
        s.save_global(&g).unwrap();

        let loaded = s.global().unwrap();
        assert_eq!(loaded.default_kernel_version, "2.7.1");
        assert_eq!(loaded.recommended_kernel_version.as_deref(), Some("2.7.1"));
        // 迁移必须落盘，而不是每次读取都重算。
        let text = std::fs::read_to_string(s.paths().global_file()).unwrap();
        assert!(text.contains("2.7.1"));
        assert!(!text.contains("2.6.4"));

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn legacy_instance_kernel_is_migrated_to_required_version() {
        let (s, base) = store();
        let mut cfg = sample("legacy");
        cfg.kernel_version = "2.6.4".into();
        s.create_instance(&cfg).unwrap();

        let loaded = s.instance(&cfg.id).unwrap();
        assert_eq!(loaded.kernel_version, "2.7.1");
        let text = std::fs::read_to_string(s.paths().instance_config(&cfg.id)).unwrap();
        assert!(text.contains("kernel_version = \"2.7.1\""));
        assert!(!text.contains("2.6.4"));

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn instance_roundtrip_and_list() {
        let (s, base) = store();
        let cfg = sample("home-lan");
        s.create_instance(&cfg).unwrap();

        let loaded = s.instance(&cfg.id).unwrap();
        assert_eq!(loaded.name, "home-lan");
        assert_eq!(loaded.kernel_version, "2.7.1");

        let all = s.list_instances().unwrap();
        assert_eq!(all.len(), 1);

        // 目录以 id 命名，改名不搬目录
        assert!(s.paths().instance_dir(&cfg.id).is_dir());

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn create_twice_fails() {
        let (s, base) = store();
        let cfg = sample("dup");
        s.create_instance(&cfg).unwrap();
        assert!(s.create_instance(&cfg).is_err());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn core_toml_is_written_readonly_and_idempotent() {
        let (s, base) = store();
        let cfg = sample("home-lan");
        s.create_instance(&cfg).unwrap();

        let p1 = s.write_core_toml(&cfg, "s3cret").unwrap();
        let text = std::fs::read_to_string(&p1).unwrap();
        assert!(text.contains("network_secret = \"s3cret\""));
        assert!(std::fs::metadata(&p1).unwrap().permissions().readonly());

        // 第二次覆盖必须成功（内部先清只读）
        let p2 = s.write_core_toml(&cfg, "s3cret2").unwrap();
        assert_eq!(p1, p2);
        assert!(std::fs::read_to_string(&p2).unwrap().contains("s3cret2"));

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn delete_refuses_foreign_dir() {
        let (s, base) = store();
        assert!(s.delete_instance("nope").is_err());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn networks_are_empty_until_written() {
        let (s, base) = store();
        // 读不能建文件：否则「第一次打开总览」就会在用户目录里留一个空账本。
        assert_eq!(s.networks().unwrap().len(), 0);
        assert!(!s.paths().networks_file().exists());

        let p = s.upsert_network("home-lan", "家里两台机器", Some("10.126.126.0/24")).unwrap();
        assert_eq!(p.name, "home-lan");
        assert!(s.paths().networks_file().exists());

        let back = s.network("home-lan").unwrap().unwrap();
        assert_eq!(back.note, "家里两台机器");
        assert_eq!(back.cidr.as_deref(), Some("10.126.126.0/24"));

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn upsert_keeps_created_at_and_can_clear_fields() {
        let (s, base) = store();
        let first = s.upsert_network("n", "旧备注", Some("10.0.0.0/8")).unwrap();
        let again = s.upsert_network("n", "  ", None).unwrap();

        assert_eq!(again.note, "", "空白备注等于清空");
        assert_eq!(again.cidr, None);
        assert_eq!(again.created_at, first.created_at, "created_at 不该被覆盖");
        assert_eq!(s.networks().unwrap().len(), 1, "同名只 update，不新增");

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn upsert_rejects_bad_cidr_without_touching_file() {
        let (s, base) = store();
        s.upsert_network("n", "ok", Some("10.0.0.0/8")).unwrap();
        let before = std::fs::read_to_string(s.paths().networks_file()).unwrap();

        assert!(s.upsert_network("n", "改了", Some("10.0.0.9/8")).is_err());
        let after = std::fs::read_to_string(s.paths().networks_file()).unwrap();
        assert_eq!(before, after, "校验失败不能落半截");

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn servers_are_empty_until_added_and_read_has_no_side_effect() {
        let (s, base) = store();
        assert_eq!(s.servers().unwrap().len(), 0);
        assert!(!s.paths().servers_file().exists());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn server_add_update_delete_roundtrip() {
        let (s, base) = store();
        let p = s.add_server("公共节点", "tcp://public.easytier.cn:11010", "").unwrap();
        assert_eq!(p.name, "公共节点");
        assert!(s.paths().servers_file().exists());

        // 名字查重
        assert!(s.add_server(" 公共节点 ", "tcp://x:1", "").is_err());

        let updated = s
            .update_server(&p.id, "家里 NAS", "tcp://nas.example.com:11010", "千兆中继")
            .unwrap();
        assert_eq!(updated.name, "家里 NAS");
        assert_eq!(updated.note, "千兆中继");
        // updated_at 会刷新；秒级时间戳下与 created_at 同秒是合法的，不比大小。

        let all = s.servers().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, p.id, "id 稳定");

        s.delete_server(&p.id).unwrap();
        assert_eq!(s.servers().unwrap().len(), 0);
        assert!(s.delete_server(&p.id).is_err(), "重复删除报错");

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn server_rejects_bad_addr_without_touching_file() {
        let (s, base) = store();
        s.add_server("ok", "tcp://a.b:11010", "").unwrap();
        let before = std::fs::read_to_string(s.paths().servers_file()).unwrap();

        assert!(s.add_server("bad", "public.easytier.cn:11010", "").is_err(), "缺 scheme");
        assert!(s.add_server("bad2", "tcp://host with space:1", "").is_err(), "含空白");
        let after = std::fs::read_to_string(s.paths().servers_file()).unwrap();
        assert_eq!(before, after, "校验失败不能落半截");

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn server_update_keeps_others_and_id_cannot_be_reused_as_name_slot() {
        let (s, base) = store();
        let a = s.add_server("A", "tcp://a:1", "").unwrap();
        let b = s.add_server("B", "tcp://b:1", "").unwrap();
        // 改名撞上别的档案
        assert!(s.update_server(&b.id, "A", "tcp://b2:1", "").is_err());
        // 清空备注用空串
        s.update_server(&a.id, "A2", "tcp://a:1", "  ").unwrap();
        let back = s.servers().unwrap().into_iter().find(|x| x.id == a.id).unwrap();
        assert_eq!(back.name, "A2");
        assert_eq!(back.note, "");
        let _ = std::fs::remove_dir_all(base);
    }
}
