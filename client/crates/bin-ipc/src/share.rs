//! 生成 `bin://` 分享链接。
//!
//! 放在后端而不是前端，只因为**含密钥的那一版需要读密钥**：密钥存在平台的
//! 凭据存储里，前端永远拿不到（DTO 里只有 `has_secret`）。让后端一次性把
//! 整条链接拼好，前端只负责展示与复制，明文密钥就不会经过 UI 状态。
//!
//! 链接格式与 `ui/src/share.ts` 完全一致：`bin://` + base64url(JSON)，
//! 去掉 `=` 填充（塞进聊天软件时不会被链接识别末端的 `=` 吃掉）。

use bin_config::{InstanceKind, ListenersSection};
use serde::Serialize;

use crate::dto::InstanceView;

/// 链接体。字段顺序与前端 `SharePayload` 对齐，方便两边对照排查。
#[derive(Serialize)]
struct SharePayload<'a> {
    v: u32,
    name: &'a str,
    network_name: &'a str,
    /// 只有用户勾了「包含密钥」才会出现。
    #[serde(skip_serializing_if = "Option::is_none")]
    secret: Option<&'a str>,
    kind: &'a str,
    /// DHCP 实例在拿到地址前没有 ipv4，缺省即可。
    #[serde(skip_serializing_if = "Option::is_none")]
    ipv4: Option<&'a str>,
    dhcp: bool,
    peers: Vec<&'a str>,
    listeners: &'a ListenersSection,
    proxy_networks: Vec<&'a str>,
}

fn kind_str(kind: InstanceKind) -> &'static str {
    match kind {
        InstanceKind::Tun => "tun",
        InstanceKind::Relay => "relay",
        InstanceKind::Proxy => "proxy",
    }
}

/// 拼一条分享链接。`secret = None` 表示不含密钥——对方得自己问你要。
pub fn encode(view: &InstanceView, secret: Option<&str>) -> String {
    encode_parts(ShareInput {
        name: &view.name,
        network_name: &view.network_name,
        secret,
        kind: kind_str(view.kind),
        ipv4: view.ipv4.as_deref(),
        dhcp: view.dhcp,
        peers: view.peers.iter().map(|p| p.uri.as_str()).collect(),
        listeners: &view.listeners,
        proxy_networks: view.proxy_networks.iter().map(|p| p.cidr.as_str()).collect(),
    })
}

/// 建链接真正需要的字段。抽出来是为了能不起 `Backend` 就测序列化。
pub struct ShareInput<'a> {
    pub name: &'a str,
    pub network_name: &'a str,
    pub secret: Option<&'a str>,
    pub kind: &'a str,
    pub ipv4: Option<&'a str>,
    pub dhcp: bool,
    pub peers: Vec<&'a str>,
    pub listeners: &'a ListenersSection,
    pub proxy_networks: Vec<&'a str>,
}

fn encode_parts(input: ShareInput<'_>) -> String {
    let secret = input.secret.map(str::trim).filter(|s| !s.is_empty());
    let payload = SharePayload {
        v: 1,
        name: input.name,
        network_name: input.network_name,
        secret,
        kind: input.kind,
        ipv4: input.ipv4.filter(|s| !s.trim().is_empty()),
        dhcp: input.dhcp,
        // 中心构建里服务器地址由中心下发，分享链接绝不携带 peer。
        peers: if bin_config::CENTER_ONLY {
            Vec::new()
        } else {
            input.peers
        },
        listeners: input.listeners,
        proxy_networks: input.proxy_networks,
    };
    // 结构体只含 String / bool，序列化不可能失败；真失败了也不能给前端
    // 一条半截链接，所以退回空对象再由前端提示「链接无效」。
    let json = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
    format!("bin://{}", b64url(json.as_bytes()))
}

/// base64url（RFC 4648 §5，无填充）。
///
/// 为了 20 行编码引一个依赖不值：这里只用得上编码，且输入永远是 UTF-8 JSON。
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn b64url(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[(n >> 18) as usize & 0x3f] as char);
        out.push(ALPHABET[(n >> 12) as usize & 0x3f] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[(n >> 6) as usize & 0x3f] as char);
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[n as usize & 0x3f] as char);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用解码器：与前端 `b64urlDecode` 同语义，顺便验证编码可逆。
    fn decode(link: &str) -> String {
        let body = link.strip_prefix("bin://").expect("前缀必须是 bin://");
        let mut acc: u32 = 0;
        let mut bits = 0;
        let mut out = Vec::new();
        for c in body.bytes() {
            let v = ALPHABET.iter().position(|x| *x == c).expect("非法字符") as u32;
            acc = (acc << 6) | v;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((acc >> bits) as u8);
            }
        }
        String::from_utf8(out).expect("必须是 UTF-8")
    }

    fn listeners() -> ListenersSection {
        ListenersSection {
            tcp: 11010,
            udp: 11010,
            wg: 0,
            ws: false,
        }
    }

    fn input<'a>(secret: Option<&'a str>, listeners: &'a ListenersSection) -> ShareInput<'a> {
        ShareInput {
            name: "home-lan",
            network_name: "home",
            secret,
            kind: "tun",
            ipv4: Some("10.126.126.10"),
            dhcp: false,
            peers: vec!["tcp://public.example:11010"],
            listeners,
            proxy_networks: vec![],
        }
    }

    #[test]
    fn link_without_secret_omits_the_field() {
        let l = listeners();
        let link = encode_parts(input(None, &l));
        assert!(link.starts_with("bin://"));
        assert!(!link.contains('='), "不能留 base64 填充：{link}");
        let json = decode(&link);
        assert!(!json.contains("secret"), "不含密钥时字段必须整个消失：{json}");
        assert!(json.contains("\"name\":\"home-lan\""));
        assert!(json.contains("\"kind\":\"tun\""));
        assert!(json.contains("\"listeners\":{\"tcp\":11010"));
    }

    #[test]
    fn link_with_secret_carries_it_verbatim() {
        let l = listeners();
        let link = encode_parts(input(Some(" s3cret-key "), &l));
        let json = decode(&link);
        assert!(json.contains("\"secret\":\"s3cret-key\""), "{json}");
    }

    #[test]
    fn blank_secret_counts_as_absent() {
        let l = listeners();
        let json = decode(&encode_parts(input(Some("   "), &l)));
        assert!(!json.contains("secret"), "{json}");
    }
}
