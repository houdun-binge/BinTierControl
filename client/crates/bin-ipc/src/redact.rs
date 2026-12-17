//! 展示层脱敏。
//!
//! 客户端展示层**不得出现任何服务器节点信息**（IP、端口、主机名）。
//! 中心会把服务器 peer 下发到内核，拓扑/路由/日志里自然会出现它们；
//! 这里在 `bin-ipc` 的唯一出口统一替换，UI 不再各自过滤。
//!
//! 规则：
//! - `role = server` 的 peer：主机名固定为「接入网关」，IP 清空，key 换成
//!   稳定哈希（保证前端 diff / React key 不抖，又不泄漏原始地址）；
//! - 本机 node：公网 IP、listeners、raw 全部清空；
//! - 路由：下一跳地址清空（下一跳通常就是服务器）；
//! - 文本（日志）：中心地址、任意 `scheme://…`、`IPv4:port` 替换为占位符。

use bin_rpc::{NodeInfo, RouteInfo};
use bin_state::{PeerRole, PeerSnapshot, TopologyDiff};

/// 服务器 peer 在界面上的统一名称。
pub const GATEWAY_LABEL: &str = "接入网关";

pub fn scrub_peer(peer: &mut PeerSnapshot) {
    if peer.role != PeerRole::Server {
        return;
    }
    peer.hostname = Some(GATEWAY_LABEL.to_string());
    peer.ipv4 = None;
    peer.key = stable_server_key(&peer.key);
}

pub fn scrub_peers(peers: &mut [PeerSnapshot]) {
    for peer in peers {
        scrub_peer(peer);
    }
}

pub fn scrub_topology(diff: &mut TopologyDiff) {
    for peer in &mut diff.upserts {
        scrub_peer(peer);
    }
    // `removed` 里只存 key。服务器 key 在进入时已被替换成哈希，
    // 但如果这是升级前留在内存里的旧 diff，也要再洗一遍。
    for key in &mut diff.removed {
        if key.starts_with("ip:") || key.starts_with("host:") {
            // 无法判断是否服务器；保守起见只处理明显的地址形态。
            *key = stable_server_key(key);
        }
    }
}

/// 中心组网运行态：全部 peer 列表统一脱敏（服务器 → 接入网关）。
///
/// 汇总列表与每个房间的列表都要洗：漏掉 `rooms` 就等于把服务器地址
/// 从另一个出口原样交给了界面。
pub fn scrub_center_network(network: &mut bin_instance::CenterNetwork) {
    scrub_peers(&mut network.peers);
    for room in &mut network.rooms {
        scrub_peers(&mut room.peers);
    }
}

/// 本机节点信息：公网地址、监听器与 raw 一律不展示。
pub fn scrub_node(node: &mut NodeInfo) {
    node.public_ip = None;
    node.listeners.clear();
    node.raw = None;
}

/// 路由：下一跳（通常就是服务器节点）不展示。
pub fn scrub_route(route: &mut RouteInfo) {
    route.next_hop_ipv4 = None;
    route.next_hop_hostname = None;
    route.raw = None;
}

/// 日志/诊断文本脱敏。幂等：重复调用不会继续改变内容。
pub fn scrub_line(line: &str) -> String {
    let mut out = line.to_string();

    // 1) 编译期中心地址（含 dev 环境的 127.0.0.1:22020）。
    let base = bin_config::CENTER_SERVER;
    out = out.replace(base, "<center>");
    let authority = base
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(base);
    if !authority.is_empty() {
        out = out.replace(authority, "<center>");
    }
    let host = authority
        .strip_prefix('[')
        .and_then(|r| r.split_once(']').map(|(h, _)| h))
        .or_else(|| authority.rsplit_once(':').map(|(h, _)| h))
        .unwrap_or(authority);
    if host.len() >= 4 {
        out = out.replace(host, "<center>");
    }

    // 2) 任意 URL（scheme://…）。
    out = scrub_urls(&out);

    // 3) `IPv4:port` / `[IPv6]:port`。虚拟 IP 本身是用户设备，保留；
    //    带端口的地址在 EasyTier 日志里就是服务器/对端入口。
    out = scrub_socket_addrs(&out);

    out
}

pub fn scrub_lines(lines: &mut [String]) {
    for line in lines.iter_mut() {
        *line = scrub_line(line);
    }
}

fn stable_server_key(original: &str) -> String {
    // FNV-1a 64：只用于稳定标识，不做安全哈希。
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in original.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("server:{hash:016x}")
}

fn scrub_urls(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find("://") {
        // 从 `://` 往前找 scheme 起点。
        let scheme_start = rest[..pos]
            .char_indices()
            .rev()
            .take_while(|(_, c)| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
            .last()
            .map(|(i, _)| i)
            .unwrap_or(pos);
        out.push_str(&rest[..scheme_start]);
        out.push_str("<address>");
        // 往后跳过 URL 主体。
        let after = &rest[pos + 3..];
        let end = after
            .char_indices()
            .find(|(_, c)| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ')' | ']' | ','))
            .map(|(i, _)| i)
            .unwrap_or(after.len());
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

fn scrub_socket_addrs(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            if let Some((next, is_socket)) = parse_ipv4_socket(bytes, i) {
                if is_socket {
                    out.push_str("<address>");
                    i = next;
                    continue;
                }
            }
        }
        // 按 UTF-8 边界推进：ASCII 输入走 1 字节，非 ASCII 走完整字符。
        let ch_len = utf8_len(bytes[i]);
        let end = (i + ch_len).min(bytes.len());
        out.push_str(&input[i..end]);
        i = end;
    }
    out
}

fn utf8_len(b: u8) -> usize {
    if b < 0x80 {
        1
    } else if b >> 5 == 0b110 {
        2
    } else if b >> 4 == 0b1110 {
        3
    } else if b >> 3 == 0b11110 {
        4
    } else {
        1
    }
}

/// 从 `start` 起解析 `a.b.c.d:port`，返回 `(结束后位置, 是否带端口)`。
fn parse_ipv4_socket(bytes: &[u8], start: usize) -> Option<(usize, bool)> {
    let mut i = start;
    for octet in 0..4 {
        let begin = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() && i - begin < 3 {
            i += 1;
        }
        if i == begin {
            return None;
        }
        let value: u16 = std::str::from_utf8(&bytes[begin..i]).ok()?.parse().ok()?;
        if value > 255 {
            return None;
        }
        if octet < 3 {
            if i >= bytes.len() || bytes[i] != b'.' {
                return None;
            }
            i += 1;
        }
    }

    // 必须带端口才算「服务器入口」。
    if i >= bytes.len() || bytes[i] != b':' {
        return Some((i, false));
    }
    i += 1;
    let port_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() && i - port_start < 5 {
        i += 1;
    }
    if i == port_start {
        return Some((i, false));
    }
    let port: u32 = std::str::from_utf8(&bytes[port_start..i])
        .ok()?
        .parse()
        .ok()?;
    if port == 0 || port > 65535 {
        return Some((i, false));
    }
    Some((i, true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bin_rpc::RouteCost;

    fn server_peer(key: &str, host: &str, ip: &str) -> PeerSnapshot {
        PeerSnapshot {
            key: key.into(),
            hostname: Some(host.into()),
            ipv4: Some(ip.into()),
            cost: RouteCost::Relay,
            latency_ms: Some(12.0),
            tunnel_proto: Some("udp".into()),
            role: PeerRole::Server,
        }
    }

    #[test]
    fn server_peer_never_exposes_address() {
        let mut p = server_peer("ip:203.0.113.9", "relay-1", "203.0.113.9");
        scrub_peer(&mut p);
        assert_eq!(p.hostname.as_deref(), Some(GATEWAY_LABEL));
        assert!(p.ipv4.is_none());
        assert!(p.key.starts_with("server:"));
        assert!(!p.key.contains("203.0.113.9"));
    }

    #[test]
    fn server_key_is_stable() {
        let a = stable_server_key("ip:203.0.113.9");
        let b = stable_server_key("ip:203.0.113.9");
        let c = stable_server_key("ip:203.0.113.10");
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn user_peer_is_untouched() {
        let mut p = server_peer("ip:10.0.0.2", "laptop", "10.0.0.2");
        p.role = PeerRole::User;
        scrub_peer(&mut p);
        assert_eq!(p.hostname.as_deref(), Some("laptop"));
        assert_eq!(p.ipv4.as_deref(), Some("10.0.0.2"));
    }

    #[test]
    fn text_scrubs_urls_and_socket_addrs() {
        let line = "connect to tcp://relay.example.com:11010 from 203.0.113.9:44321 ok";
        let out = scrub_line(line);
        assert!(!out.contains("relay.example.com"), "{out}");
        assert!(!out.contains("203.0.113.9"), "{out}");
        assert!(out.contains("<address>"), "{out}");
        // 虚拟 IP 没有端口时保留
        let keep = scrub_line("virtual ip 10.126.126.10 assigned");
        assert!(keep.contains("10.126.126.10"), "{keep}");
    }

    #[test]
    fn text_scrubs_compiled_center() {
        let out = scrub_line(&format!("web client started server={CENTER_SERVER}", CENTER_SERVER = bin_config::CENTER_SERVER));
        assert!(!out.contains(bin_config::CENTER_SERVER), "{out}");
        assert!(out.contains("<center>"), "{out}");
    }

    #[test]
    fn center_network_scrubs_server_peers() {
        let mut network = bin_instance::CenterNetwork {
            network_name: Some("room-a".into()),
            virtual_ipv4: Some("10.144.0.1".into()),
            peer_count: 1,
            peers: vec![server_peer("ip:203.0.113.9", "relay-1", "203.0.113.9")],
            rooms: vec![bin_instance::CenterRoomNetwork {
                network_name: Some("room-a".into()),
                peers: vec![server_peer("ip:198.51.100.7", "relay-2", "198.51.100.7")],
                ..Default::default()
            }],
            ..Default::default()
        };
        scrub_center_network(&mut network);
        assert_eq!(network.peers.len(), 1);
        assert_eq!(network.peers[0].hostname.as_deref(), Some(GATEWAY_LABEL));
        assert!(network.peers[0].ipv4.is_none());
        assert!(!network.peers[0].key.contains("203.0.113.9"));

        // 每个房间的列表也是展示出口，必须同样折叠成「接入网关」。
        let room_peer = &network.rooms[0].peers[0];
        assert_eq!(room_peer.hostname.as_deref(), Some(GATEWAY_LABEL));
        assert!(room_peer.ipv4.is_none());
        assert!(!room_peer.key.contains("198.51.100.7"));
    }
}