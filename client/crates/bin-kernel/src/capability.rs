//! 能力探测：用 `--help` 指纹替代版本号判断。
//!
//! 方案 v2.0 §5.3 的核心约定——**永远不写 `if version >= 2.7`**。
//! 上游加参数不需要我们改代码；上游删参数我们也不会瞎传。

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    flags: BTreeSet<String>,
}

impl Capabilities {
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn from_flags<I, S>(flags: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            flags: flags.into_iter().map(Into::into).collect(),
        }
    }

    /// 从 `easytier-core --help` 的输出中提取全部长参数。
    pub fn from_help_text(text: &str) -> Self {
        let bytes = text.as_bytes();
        let mut flags = BTreeSet::new();
        let mut i = 0usize;
        while i + 2 < bytes.len() {
            if bytes[i] == b'-' && bytes[i + 1] == b'-' {
                let mut j = i + 2;
                while j < bytes.len()
                    && (bytes[j].is_ascii_lowercase()
                        || bytes[j].is_ascii_digit()
                        || bytes[j] == b'-')
                {
                    j += 1;
                }
                if j - (i + 2) >= 2 {
                    // 只按 ASCII 边界切片，且已确认全部为 ASCII。
                    let raw = &text[i..j];
                    let name = raw.trim_end_matches('-');
                    if name.len() > 2 {
                        flags.insert(name.to_string());
                    }
                }
                i = j.max(i + 2);
            } else {
                i += 1;
            }
        }
        Self { flags }
    }

    pub fn has(&self, flag: &str) -> bool {
        self.flags.contains(flag)
    }

    pub fn len(&self) -> usize {
        self.flags.len()
    }

    pub fn is_empty(&self) -> bool {
        self.flags.is_empty()
    }

    pub fn to_vec(&self) -> Vec<String> {
        self.flags.iter().cloned().collect()
    }

    /// 缺少的能力位（用于启动前提示，而不是启动后静默失败）。
    pub fn missing(&self, required: &[&str]) -> Vec<String> {
        required
            .iter()
            .filter(|f| !self.has(f))
            .map(|f| (*f).to_string())
            .collect()
    }

    // -- 具名能力位（bin-process 拼参数时使用） --------------------------

    /// RPC 源地址白名单。缺失时只能靠 `-r 127.0.0.1` 绑定。
    pub fn rpc_portal_whitelist(&self) -> bool {
        self.has("--rpc-portal-whitelist")
    }

    /// 关闭 TOML 内 `${VAR}` 展开（与 `ET_*` 环境变量是两件事）。
    pub fn disable_env_parsing(&self) -> bool {
        self.has("--disable-env-parsing")
    }

    /// 稳定 TUN 网卡名。Windows 上 2.6.x 的网卡复用问题靠它兜底。
    pub fn dev_name(&self) -> bool {
        self.has("--dev-name")
    }

    /// 不建 TUN，仅转发（relay 型的备选实现）。
    pub fn no_tun(&self) -> bool {
        self.has("--no-tun")
    }

    /// 多配置文件 / 多网络目录。
    pub fn config_dir(&self) -> bool {
        self.has("--config-dir")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELP: &str = r#"
Usage: easytier-core [OPTIONS]

Options:
  -c, --config-file <CONFIG_FILE>    Configuration file path [env: ET_CONFIG_FILE=]
  -r, --rpc-portal <RPC_PORTAL>      RPC portal address [env: ET_RPC_PORTAL=]
      --rpc-portal-whitelist <LIST>  RPC portal whitelist
      --dev-name <DEV_NAME>          Optional TUN interface name
      --disable-env-parsing          Disable environment variable parsing
  -h, --help                         Print help
  -V, --version                      Print version
"#;

    #[test]
    fn extracts_long_flags_only() {
        let caps = Capabilities::from_help_text(HELP);
        assert!(caps.has("--rpc-portal"));
        assert!(caps.has("--rpc-portal-whitelist"));
        assert!(caps.has("--config-file"));
        // 短参数不应被误收集
        assert!(!caps.has("-c"));
    }

    #[test]
    fn named_accessors_work() {
        let caps = Capabilities::from_help_text(HELP);
        assert!(caps.rpc_portal_whitelist());
        assert!(caps.disable_env_parsing());
        assert!(caps.dev_name());
        assert!(!caps.config_dir());
    }

    #[test]
    fn missing_reports_absent_flags() {
        let caps = Capabilities::from_help_text(HELP);
        let missing = caps.missing(&["--rpc-portal-whitelist", "--dhcpv6"]);
        assert_eq!(missing, vec!["--dhcpv6".to_string()]);
    }

    #[test]
    fn handles_chinese_help_text() {
        let text = "选项:\n  -r, --rpc-portal <地址>  RPC 门户地址,默认 15888\n      --dev-name <名称>  TUN 设备名称\n";
        let caps = Capabilities::from_help_text(text);
        assert!(caps.has("--rpc-portal"));
        assert!(caps.has("--dev-name"));
    }

    #[test]
    fn trailing_dash_is_trimmed() {
        let caps = Capabilities::from_help_text("--foo-bar-- baz");
        assert!(caps.has("--foo-bar"));
    }

    #[test]
    fn serde_roundtrip() {
        let caps = Capabilities::from_help_text(HELP);
        let json = serde_json::to_string(&caps).unwrap();
        let back: Capabilities = serde_json::from_str(&json).unwrap();
        assert_eq!(caps, back);
    }
}
