//! 编译期中心服务绑定。
//!
//! **客户端必须在编译期指定中心服务访问地址**：没有中心地址的客户端不允许产出。
//! 这样发布出去的二进制只会访问构建时选定的那一套中心，不存在运行时改中心、
//! 手填公共节点或切换到别的中心的入口。
//!
//! 指定方式（环境变量，二选一）：
//! - PowerShell：`$env:BINTIER_CENTER_SERVER = "http://127.0.0.1:18080"`
//! - bash：`BINTIER_CENTER_SERVER=https://center.example.com cargo build --release`
//!
//! 该地址是中心的 **HTTP API 入口**（注册 / 登录 / 领取组网入口）；
//! config-server 隧道地址由中心在登录成功后下发，不写进构建产物。

use std::env;

fn main() {
    println!("cargo:rerun-if-env-changed=BINTIER_CENTER_SERVER");
    println!("cargo:rerun-if-env-changed=BINTIER_ACCEPTANCE_HOME");

    if let Ok(home) = env::var("BINTIER_ACCEPTANCE_HOME") {
        let home = home.trim();
        if !home.is_empty() {
            if home.contains(['\r', '\n']) {
                fail("BINTIER_ACCEPTANCE_HOME 不能包含换行");
            }
            println!("cargo:rustc-env=BINTIER_ACCEPTANCE_HOME={home}");
        }
    }

    let raw = match env::var("BINTIER_CENTER_SERVER") {
        Ok(v) => v,
        Err(_) => fail(
            "未指定中心服务访问地址。\n\
             请设置环境变量 BINTIER_CENTER_SERVER 后重新编译，例如：\n\
             \x20 PowerShell: $env:BINTIER_CENTER_SERVER = \"http://127.0.0.1:18080\"\n\
             \x20 bash:       BINTIER_CENTER_SERVER=https://center.example.com cargo build --release\n\
             客户端只允许登录该中心，并使用中心下发的服务器组网。",
        ),
    };

    match normalize(&raw) {
        Ok(server) => println!("cargo:rustc-env=BINTIER_CENTER_SERVER={server}"),
        Err(e) => fail(&format!(
            "BINTIER_CENTER_SERVER 格式非法：{e}\n\
             当前值：{raw}\n\
             正确示例：http://127.0.0.1:18080 或 https://center.example.com（不能带路径或令牌）。"
        )),
    }
}

fn fail(message: &str) -> ! {
    // 用 panic 而不是 exit：cargo 会把消息原样显示在编译错误里，
    // 不会表现成「构建脚本莫名退出」。
    panic!("\n[BinTierControl] 客户端编译终止：{message}\n");
}

/// 规范化并校验中心 API 地址，返回 `scheme://host[:port]`。
fn normalize(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("不能为空".into());
    }
    if s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("不能包含空白或控制字符".into());
    }

    let Some((scheme, rest)) = s.split_once("://") else {
        return Err("缺少协议前缀（应为 http:// 或 https://）".into());
    };
    let scheme = scheme.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https") {
        return Err(format!(
            "不支持的协议 `{scheme}`（中心 API 只允许 http / https）"
        ));
    }
    if rest.contains(['?', '#']) {
        return Err("不能带查询参数或片段".into());
    }

    let authority = match rest.split_once('/') {
        Some((authority, path)) => {
            if !path.trim_matches('/').is_empty() {
                return Err("不能带路径（API 路径由客户端固定拼接）".into());
            }
            authority
        }
        None => rest,
    };

    let authority = authority.trim();
    if authority.is_empty() {
        return Err("缺少 host".into());
    }
    if authority.contains('@') {
        return Err("不能包含用户信息（不支持 user@host）".into());
    }

    let host = split_host_port(authority)?;
    if host.is_empty() {
        return Err("缺少主机名".into());
    }

    Ok(format!("{scheme}://{authority}"))
}

/// 校验 `host` 或 `host:port`，返回 host。
fn split_host_port(authority: &str) -> Result<&str, String> {
    if let Some(rest) = authority.strip_prefix('[') {
        // IPv6: [::1]:18080 / [::1]
        let Some((host, after)) = rest.split_once(']') else {
            return Err("IPv6 地址缺少 `]`".into());
        };
        if host.is_empty() {
            return Err("IPv6 地址不能为空".into());
        }
        if !after.is_empty() {
            let Some(port) = after.strip_prefix(':') else {
                return Err("IPv6 地址端口前必须有 `:`".into());
            };
            check_port(port)?;
        }
        return Ok(host);
    }

    match authority.rsplit_once(':') {
        Some((host, port)) => {
            if host.contains(':') {
                return Err("IPv6 地址请用 [..] 包起来".into());
            }
            if host.is_empty() {
                return Err("缺少主机名".into());
            }
            check_port(port)?;
            Ok(host)
        }
        None => Ok(authority),
    }
}

fn check_port(raw: &str) -> Result<(), String> {
    if raw.is_empty() {
        return Err("端口不能为空".into());
    }
    if !raw.chars().all(|c| c.is_ascii_digit()) {
        return Err(format!("端口 `{raw}` 不是数字"));
    }
    let port: u16 = raw
        .parse()
        .map_err(|_| format!("端口 `{raw}` 超出 1..=65535"))?;
    if port == 0 {
        return Err("端口必须大于 0".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_center_api_origins() {
        assert_eq!(
            normalize(" http://127.0.0.1:18080 ").unwrap(),
            "http://127.0.0.1:18080"
        );
        assert_eq!(
            normalize("HTTPS://center.example.com").unwrap(),
            "https://center.example.com"
        );
        assert_eq!(
            normalize("https://center.example.com:8443/").unwrap(),
            "https://center.example.com:8443"
        );
        assert_eq!(normalize("http://[::1]:18080").unwrap(), "http://[::1]:18080");
    }

    #[test]
    fn rejects_paths_tokens_and_non_http() {
        assert!(normalize("http://center:18080/api").is_err());
        assert!(normalize("udp://center:22020").is_err());
        assert!(normalize("center:18080").is_err());
        assert!(normalize("http://center:0").is_err());
        assert!(normalize("http://center:abc").is_err());
        assert!(normalize("http://user@center:18080").is_err());
    }
}
