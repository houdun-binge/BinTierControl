//! `easytier-cli -o json` 的容错适配层。
//!
//! 上游 JSON 字段名没有对外承诺稳定，因此这里**不做严格反序列化**：
//! 每个字段用候选键列表逐个尝试，未知字段原样留在 `raw` 里，方便日后补映射。
//! 这样上游改名不会导致全线崩，只是对应字段退化为 `None`。

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{RpcError, Result};

/// 链路代价分类：直连（Local/p2p）还是中转（relay）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RouteCost {
    /// 本机自己。
    Local,
    /// P2P 直连。
    P2p,
    /// 经中继。
    Relay,
    /// 未识别（保留原始字符串，不猜）。
    Unknown(String),
}

impl RouteCost {
    pub fn from_value(v: &Value) -> Self {
        if let Some(s) = v.as_str() {
            let lower = s.trim().to_ascii_lowercase();
            return match lower.as_str() {
                "local" | "self" => Self::Local,
                "p2p" | "direct" | "peer" => Self::P2p,
                "relay" | "relayed" => Self::Relay,
                _ => Self::Unknown(s.to_string()),
            };
        }
        // 某些版本把 cost 输出为数字，语义未公开 → 不猜。
        Self::Unknown(v.to_string())
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Local => "local",
            Self::P2p => "p2p",
            Self::Relay => "relay",
            Self::Unknown(s) => s,
        }
    }

    pub fn is_direct(&self) -> bool {
        matches!(self, Self::Local | Self::P2p)
    }

    pub fn is_relay(&self) -> bool {
        matches!(self, Self::Relay)
    }
}

/// NAT 类型。2.6.4 的 `node` 只给数字（`stun_info.udp_nat_type`），`peer` 给名字，
/// 两边必须收敛到同一个枚举，否则拓扑页上同一台机器会显示两种 NAT。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NatType {
    Unknown,
    OpenInternet,
    NoPat,
    FullCone,
    Restricted,
    PortRestricted,
    Symmetric,
    SymUdpFirewall,
    SymmetricEasyInc,
    SymmetricEasyDec,
    /// 上游新增了枚举值而我们还不知道：保留原值，不猜。
    Other(String),
}

impl NatType {
    /// 数字 → 枚举。取自 EasyTier proto `NatType`，实测 2.6.4 对称 NAT 输出 6。
    pub fn from_code(code: u64) -> Self {
        match code {
            0 => Self::Unknown,
            1 => Self::OpenInternet,
            2 => Self::NoPat,
            3 => Self::FullCone,
            4 => Self::Restricted,
            5 => Self::PortRestricted,
            6 => Self::Symmetric,
            7 => Self::SymUdpFirewall,
            8 => Self::SymmetricEasyInc,
            9 => Self::SymmetricEasyDec,
            n => Self::Other(n.to_string()),
        }
    }

    /// 名字 → 枚举（`peer[].nat_type` 给的是名字，大小写不定）。
    pub fn from_name(s: &str) -> Self {
        let t = s.trim();
        if t.is_empty() {
            return Self::Unknown;
        }
        match t.to_ascii_lowercase().replace(['_', '-', ' '], "").as_str() {
            "unknown" => Self::Unknown,
            "openinternet" => Self::OpenInternet,
            "nopat" => Self::NoPat,
            "fullcone" => Self::FullCone,
            "restricted" => Self::Restricted,
            "portrestricted" => Self::PortRestricted,
            "symmetric" => Self::Symmetric,
            "symudpfirewall" => Self::SymUdpFirewall,
            "symmetriceasyinc" => Self::SymmetricEasyInc,
            "symmetriceasydec" => Self::SymmetricEasyDec,
            _ => Self::Other(t.to_string()),
        }
    }

    /// 中文展示名。UI 直接用，不要在页面里再写一遍映射。
    pub fn label(&self) -> &str {
        match self {
            Self::Unknown => "未知",
            Self::OpenInternet => "公网直连",
            Self::NoPat => "无 NAT",
            Self::FullCone => "全锥型",
            Self::Restricted => "受限锥型",
            Self::PortRestricted => "端口受限锥型",
            Self::Symmetric => "对称型",
            Self::SymUdpFirewall => "对称 + UDP 防火墙",
            Self::SymmetricEasyInc => "对称（易增量）",
            Self::SymmetricEasyDec => "对称（易减量）",
            Self::Other(_) => "未识别",
        }
    }

    /// 对称 NAT 直接决定打洞能不能成——拓扑页必须据此降级为 Relay 预期。
    pub fn is_symmetric(&self) -> bool {
        matches!(
            self,
            Self::Symmetric | Self::SymUdpFirewall | Self::SymmetricEasyInc | Self::SymmetricEasyDec
        )
    }
}

/// `easytier-cli -o json node`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeInfo {
    pub hostname: Option<String>,
    /// 裸地址（已去掉 `/24` 后缀）。上游字段是 `ipv4_addr`，值是 `10.126.126.1/24`。
    pub ipv4: Option<String>,
    pub ipv4_cidr: Option<String>,
    pub peer_id: Option<String>,
    /// 内核版本字符串。
    pub version: Option<String>,
    pub nat_type: NatType,
    pub public_ip: Option<String>,
    /// 实例 id（上游 `inst_id`）。多实例场景下这是唯一可靠的关联键。
    pub inst_id: Option<String>,
    /// 实例名（上游 wrapper 的 `instance_name`）。中心房间用它关联展示名；
    /// 老版本没有这个字段时退回解析 `config` 里的 `instance_name`。
    pub inst_name: Option<String>,
    pub listeners: Vec<String>,
    pub proxy_cidrs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<Value>,
}

impl NodeInfo {
    pub fn from_value(v: &Value) -> Self {
        let stun = v.get("stun_info");

        // NAT：node 里是数字，peer 里是名字，两条路都要通。
        let nat_type = stun
            .and_then(|s| s.get("udp_nat_type").or_else(|| s.get("tcp_nat_type")))
            .and_then(|n| match n {
                Value::Number(num) => num.as_u64().map(NatType::from_code),
                Value::String(s) => s.parse::<u64>().ok().map(NatType::from_code),
                _ => None,
            })
            .unwrap_or_else(|| {
                first_str(v, &["udp_stun_type", "nat_type", "stun_type"])
                    .map(|s| NatType::from_name(&s))
                    .unwrap_or(NatType::Unknown)
            });

        // 公网地址：2.6.4 放在 stun_info.public_ip 数组里（v4 在前，v6 在后）。
        let public_ip = stun
            .and_then(|s| s.get("public_ip"))
            .and_then(|p| match p {
                Value::Array(arr) => arr
                    .iter()
                    .filter_map(Value::as_str)
                    .find(|s| !s.is_empty() && !s.contains(':'))
                    .map(str::to_string),
                Value::String(s) if !s.is_empty() => Some(s.clone()),
                _ => None,
            })
            .or_else(|| first_str(v, &["public_ip", "public_addr"]));

        let ipv4_cidr = first_str(v, &["ipv4_addr", "ipv4", "ip", "virtual_ipv4", "address"]);
        let ipv4 = ipv4_cidr.as_deref().map(strip_cidr);

        Self {
            hostname: first_str(v, &["hostname", "host_name", "name"]),
            ipv4,
            ipv4_cidr,
            peer_id: first_str(v, &["peer_id", "id", "peerid"]),
            version: first_str(v, &["version", "core_version"]),
            nat_type,
            public_ip,
            inst_id: first_str(v, &["inst_id", "instance_id"]),
            inst_name: first_str(v, &["instance_name"]),
            listeners: first_str_array(v, &["listeners", "listener"]),
            proxy_cidrs: first_str_array(v, &["proxy_cidrs", "proxy_networks"]),
            raw: Some(v.clone()),
        }
    }
}

/// `10.126.126.1/24` → `10.126.126.1`。空串保持空。
fn strip_cidr(s: &str) -> String {
    s.split('/').next().unwrap_or(s).trim().to_string()
}

/// `easytier-cli -o json peer` 的单行。
///
/// 2.6.4 实测样本（远程 peer）：
/// ```json
/// { "cidr": "", "ipv4": "", "hostname": "calib-relay", "cost": "p2p",
///   "lat_ms": "0.06", "loss_rate": "0.0%", "rx_bytes": "1.75 kB",
///   "tx_bytes": "1.76 kB", "tunnel_proto": "tcp", "nat_type": "Symmetric",
///   "id": "1868564956", "version": "2.6.4-8428a89d" }
/// ```
/// 注意：**id 是字符串**、**lat_ms / rx_bytes 是带单位的字符串**、无意义值一律是 `"-"`。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerInfo {
    pub hostname: Option<String>,
    pub ipv4: Option<String>,
    pub peer_id: Option<String>,
    pub cost: RouteCost,
    pub latency_ms: Option<f64>,
    /// 丢包百分比（0.0 表示 0%），不是 0..1 的比例。
    pub loss_rate: Option<f64>,
    pub rx_bytes: Option<u64>,
    pub tx_bytes: Option<u64>,
    pub tunnel_proto: Option<String>,
    pub nat_type: NatType,
    pub version: Option<String>,
    pub is_self: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<Value>,
}

impl PeerInfo {
    pub fn from_value(v: &Value) -> Self {
        let cost = v
            .get("cost")
            .or_else(|| v.get("route_cost"))
            .or_else(|| v.get("link"))
            .map(RouteCost::from_value)
            .unwrap_or(RouteCost::Unknown(String::new()));

        let is_self = v
            .get("is_self")
            .and_then(Value::as_bool)
            .or_else(|| v.get("self").and_then(Value::as_bool))
            .unwrap_or(matches!(cost, RouteCost::Local));

        Self {
            hostname: first_str(v, &["hostname", "host_name", "name"]),
            ipv4: first_str(v, &["ipv4", "ip", "virtual_ipv4"]),
            peer_id: first_str(v, &["peer_id", "id", "peerid"]),
            cost,
            latency_ms: first_f64(v, &["lat_ms", "latency_ms", "latency", "rtt_ms"]),
            loss_rate: first_percent(v, &["loss_rate", "loss", "loss_pct"]),
            rx_bytes: first_bytes(v, &["rx_bytes", "rx", "rx_byte"]),
            tx_bytes: first_bytes(v, &["tx_bytes", "tx", "tx_byte"]),
            tunnel_proto: first_str(v, &["tunnel_proto", "proto", "protocol"]),
            nat_type: first_str(v, &["nat_type", "udp_stun_type"])
                .map(|s| NatType::from_name(&s))
                .unwrap_or(NatType::Unknown),
            version: first_str(v, &["version", "core_version"]),
            is_self,
            raw: Some(v.clone()),
        }
    }

    /// 是否通过中继（UI 必须如实标注，不能把 Relay 画成 P2P）。
    pub fn is_via_relay(&self) -> bool {
        self.cost.is_relay()
    }
}

/// `easytier-cli -o json route`
///
/// 2.6.4 实测样本：
/// ```json
/// { "ipv4": "", "hostname": "calib-relay", "proxy_cidrs": "",
///   "next_hop_ipv4": "DIRECT", "next_hop_hostname": "DIRECT",
///   "next_hop_lat": 0.059, "path_len": 1, "path_latency": 0,
///   "next_hop_ipv4_lat_first": "DIRECT", "path_len_lat_first": 1,
///   "path_latency_lat_first": 0, "version": "2.6.4-8428a89d" }
/// ```
/// **route 没有 `cost` 字段**——链路性质只能从 `path_len` / `next_hop_*` 推出来，
/// 早期实现直接读 `cost` 会永远得到 `Unknown`。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RouteInfo {
    pub ipv4: Option<String>,
    pub hostname: Option<String>,
    pub proxy_cidrs: Vec<String>,
    pub next_hop_ipv4: Option<String>,
    pub next_hop_hostname: Option<String>,
    pub cost: RouteCost,
    /// 0 = 本机；1 = 直达；>1 = 经中转。
    pub path_len: u32,
    pub next_hop_latency_ms: Option<f64>,
    /// 整条路径的累计延迟（上游字段名是 `path_latency`）。
    pub path_latency_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<Value>,
}

impl RouteInfo {
    pub fn from_value(v: &Value) -> Self {
        let path_len = v
            .get("path_len")
            .or_else(|| v.get("path_len_lat_first"))
            .and_then(|n| n.as_u64())
            .unwrap_or(0) as u32;

        let next_hop = first_str(v, &["next_hop_hostname", "next_hop_ipv4", "next_hop"])
            .unwrap_or_default();
        let next_hop_is_direct = next_hop.eq_ignore_ascii_case("direct");

        // 优先用上游给的 cost；2.6.4 没有，则按 path_len + next_hop 推导。
        let cost = v
            .get("cost")
            .or_else(|| v.get("route_cost"))
            .map(RouteCost::from_value)
            .unwrap_or_else(|| {
                if path_len == 0 || next_hop.eq_ignore_ascii_case("local") {
                    RouteCost::Local
                } else if next_hop_is_direct {
                    RouteCost::P2p
                } else {
                    RouteCost::Relay
                }
            });

        Self {
            ipv4: first_str(v, &["ipv4", "ip", "virtual_ipv4"]),
            hostname: first_str(v, &["hostname", "host_name"]),
            proxy_cidrs: first_str_array(v, &["proxy_cidrs", "proxy_networks"]),
            next_hop_ipv4: first_str(v, &["next_hop_ipv4", "next_hop", "nexthop"]),
            next_hop_hostname: first_str(v, &["next_hop_hostname"]),
            cost,
            path_len,
            next_hop_latency_ms: first_f64(v, &["next_hop_lat", "next_hop_latency"]),
            path_latency_ms: first_f64(v, &["path_latency", "path_lat_first"]),
            raw: Some(v.clone()),
        }
    }
}

/// `easytier-cli -o json stats` 的一次快照。
///
/// 上游输出是 Prometheus 风格的 `[{name, value, labels}]`。流量曲线**必须**从这里取：
/// `peer[].rx_bytes` 是给人看的格式化字符串（`"1.75 kB"`），小数位会吃掉增量，
/// 而且它是每条链路的量，不是整机吞吐。
///
/// 2.6.4 实测存在的计数器（单调递增，实例重启归零）：
/// `traffic_bytes_self_rx` / `traffic_bytes_self_tx`（本机收发）
/// `traffic_bytes_rx` / `traffic_bytes_tx`（转发）
/// `traffic_bytes_forwarded`
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrafficCounters {
    pub self_rx_bytes: u64,
    pub self_tx_bytes: u64,
    pub forward_rx_bytes: u64,
    pub forward_tx_bytes: u64,
    pub forwarded_bytes: u64,
    pub self_rx_packets: u64,
    pub self_tx_packets: u64,
}

impl TrafficCounters {
    /// 上游改名时会缺项，缺项按 0 处理而不是整条失败——曲线掉底比没有曲线好排查。
    pub fn from_stats(items: &[&Value]) -> Self {
        let mut c = Self::default();
        for it in items {
            let name = match it.get("name").and_then(Value::as_str) {
                Some(n) => n,
                None => continue,
            };
            let value = it.get("value").and_then(|v| v.as_u64()).unwrap_or(0);
            match name {
                "traffic_bytes_self_rx" => c.self_rx_bytes = value,
                "traffic_bytes_self_tx" => c.self_tx_bytes = value,
                "traffic_bytes_rx" => c.forward_rx_bytes = value,
                "traffic_bytes_tx" => c.forward_tx_bytes = value,
                "traffic_bytes_forwarded" => c.forwarded_bytes = value,
                "traffic_packets_self_rx" => c.self_rx_packets = value,
                "traffic_packets_self_tx" => c.self_tx_packets = value,
                _ => continue,
            }
        }
        c
    }

    /// 出向总量（本机发出 + 转发出去）。
    pub fn total_tx(&self) -> u64 {
        self.self_tx_bytes.saturating_add(self.forward_tx_bytes)
    }

    /// 入向总量。
    pub fn total_rx(&self) -> u64 {
        self.self_rx_bytes.saturating_add(self.forward_rx_bytes)
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

// ---------------------------------------------------------------------------
// 容错取值
// ---------------------------------------------------------------------------

/// 从 `node` / `peer` / `route` 的输出里取出条目数组。
///
/// 兼容三种形态：顶层数组、`{ "peers": [...] }`、`{ "data": [...] }`。
pub fn collect_items<'a>(root: &'a Value, keys: &[&str]) -> Result<Vec<&'a Value>> {
    if let Some(arr) = root.as_array() {
        return Ok(arr.iter().collect());
    }
    if let Some(obj) = root.as_object() {
        for key in keys {
            if let Some(arr) = obj.get(*key).and_then(Value::as_array) {
                return Ok(arr.iter().collect());
            }
        }
        for key in ["data", "items", "result"] {
            if let Some(arr) = obj.get(key).and_then(Value::as_array) {
                return Ok(arr.iter().collect());
            }
        }
        // 单个对象（node 输出常见）
        if !obj.is_empty() {
            return Ok(Vec::new());
        }
    }
    Err(RpcError::Decode {
        reason: "expected array or object containing a list".into(),
        snippet: snippet(root),
    })
}

fn snippet(v: &Value) -> String {
    let s = v.to_string();
    s.chars().take(160).collect()
}

fn first_str(v: &Value, keys: &[&str]) -> Option<String> {
    for k in keys {
        match v.get(*k) {
            Some(Value::String(s)) if !s.is_empty() => return Some(s.clone()),
            Some(Value::Number(n)) => return Some(n.to_string()),
            _ => continue,
        }
    }
    None
}

fn first_f64(v: &Value, keys: &[&str]) -> Option<f64> {
    for k in keys {
        match v.get(*k) {
            Some(Value::Number(n)) => return n.as_f64(),
            Some(Value::String(s)) => {
                let cleaned = s.trim().trim_end_matches("ms").trim();
                if let Ok(f) = cleaned.parse::<f64>() {
                    return Some(f);
                }
            }
            _ => continue,
        }
    }
    None
}

/// 解析百分比字段。2.6.4 的 `peer[].loss_rate` 形如 `"0.0%"`；
/// 早期实现只 trim `ms`，`"0.0%"` 解析失败 → 丢包永远显示「—」。
fn first_percent(v: &Value, keys: &[&str]) -> Option<f64> {
    for k in keys {
        match v.get(*k) {
            Some(Value::Number(n)) => return n.as_f64(),
            Some(Value::String(s)) => {
                let cleaned = s.trim().trim_end_matches('%').trim();
                if cleaned.is_empty() || cleaned == "-" {
                    continue;
                }
                if let Ok(f) = cleaned.parse::<f64>() {
                    return Some(f);
                }
            }
            _ => continue,
        }
    }
    None
}

fn first_str_array(v: &Value, keys: &[&str]) -> Vec<String> {
    for k in keys {
        match v.get(*k) {
            Some(Value::Array(arr)) => {
                return arr
                    .iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            }
            Some(Value::String(s)) if !s.is_empty() => {
                return s
                    .split(',')
                    .map(|p| p.trim().to_string())
                    .filter(|p| !p.is_empty())
                    .collect()
            }
            _ => continue,
        }
    }
    Vec::new()
}

fn first_bytes(v: &Value, keys: &[&str]) -> Option<u64> {
    for k in keys {
        if let Some(val) = v.get(*k) {
            if let Some(n) = parse_bytes(val) {
                return Some(n);
            }
        }
    }
    None
}

/// 解析 `17.33kB` / `1.2 MB` / `512` 这类表示。
///
/// `kB` 按 1024 处理（与 CLI 表格一致），`KiB/MiB` 同理。
pub fn parse_bytes(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => n.as_u64().or_else(|| n.as_f64().map(|f| f.max(0.0) as u64)),
        Value::String(s) => {
            let s = s.trim();
            if s.is_empty() {
                return None;
            }
            let mut num = String::new();
            let mut unit = String::new();
            for c in s.chars() {
                if c.is_ascii_digit() || c == '.' {
                    if unit.is_empty() {
                        num.push(c);
                    }
                } else if !c.is_whitespace() {
                    unit.push(c);
                }
            }
            let value: f64 = num.parse().ok()?;
            let factor: f64 = match unit.to_ascii_lowercase().as_str() {
                "" | "b" => 1.0,
                "k" | "kb" | "kib" => 1024.0,
                "m" | "mb" | "mib" => 1024.0 * 1024.0,
                "g" | "gb" | "gib" => 1024.0 * 1024.0 * 1024.0,
                "t" | "tb" | "tib" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
                _ => return None,
            };
            Some((value * factor) as u64)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn peer_parses_common_field_names() {
        let v = json!({
            "hostname": "abc-dec",
            "ipv4": "10.144.144.1",
            "cost": "p2p",
            "lat_ms": 13.45,
            "loss_rate": 0,
            "rx_bytes": "17.33kB",
            "tx_bytes": "20.42kB",
            "tunnel_proto": "udp",
            "nat_type": "FullCone",
            "peer_id": 390879727
        });
        let p = PeerInfo::from_value(&v);
        assert_eq!(p.hostname.as_deref(), Some("abc-dec"));
        assert_eq!(p.cost, RouteCost::P2p);
        assert!(p.cost.is_direct());
        assert_eq!(p.latency_ms, Some(13.45));
        assert_eq!(p.rx_bytes, Some((17.33 * 1024.0) as u64));
        assert_eq!(p.peer_id.as_deref(), Some("390879727"));
        assert!(!p.is_self);
    }

    #[test]
    fn self_peer_is_detected_from_cost() {
        let v = json!({ "hostname": "me", "cost": "Local" });
        let p = PeerInfo::from_value(&v);
        assert!(p.is_self);
        assert_eq!(p.cost, RouteCost::Local);
    }

    #[test]
    fn relay_is_reported_as_relay() {
        let v = json!({ "hostname": "far", "cost": "relay" });
        let p = PeerInfo::from_value(&v);
        assert!(p.is_via_relay());
    }

    #[test]
    fn unknown_cost_keeps_raw_string() {
        let v = json!({ "cost": "weird-mode" });
        let p = PeerInfo::from_value(&v);
        assert_eq!(p.cost, RouteCost::Unknown("weird-mode".into()));
    }

    #[test]
    fn bytes_units() {
        assert_eq!(parse_bytes(&json!("512")), Some(512));
        assert_eq!(parse_bytes(&json!("1 kB")), Some(1024));
        assert_eq!(parse_bytes(&json!("1.5MB")), Some(1024 * 1024 + 512 * 1024));
        assert_eq!(parse_bytes(&json!(2048)), Some(2048));
        assert_eq!(parse_bytes(&json!("oops")), None);
    }

    #[test]
    fn collect_items_accepts_array_and_wrapper() {
        let arr = json!([{"hostname": "a"}, {"hostname": "b"}]);
        assert_eq!(collect_items(&arr, &["peers"]).unwrap().len(), 2);

        let wrapped = json!({ "peers": [{"hostname": "a"}] });
        assert_eq!(collect_items(&wrapped, &["peers"]).unwrap().len(), 1);

        let data = json!({ "data": [1, 2, 3] });
        assert_eq!(collect_items(&data, &["peers"]).unwrap().len(), 3);
    }

    #[test]
    fn collect_items_rejects_scalars() {
        let bad = json!("nope");
        assert!(collect_items(&bad, &["peers"]).is_err());
    }

    #[test]
    fn node_parses_listeners_from_comma_string() {
        let v = json!({
            "hostname": "archlinux-base",
            "ipv4": "10.144.144.1",
            "listeners": "tcp://0.0.0.0:11010,udp://0.0.0.0:11010"
        });
        let n = NodeInfo::from_value(&v);
        assert_eq!(n.listeners.len(), 2);
        assert_eq!(n.ipv4.as_deref(), Some("10.144.144.1"));
    }

    // -----------------------------------------------------------------------
    // 以下 fixtures 全部来自 2.6.4-8428a89d 的真实输出（2026-12-08 采集）。
    // 上游一改字段，这几条会先红，而不是等用户看到空白拓扑页。
    // -----------------------------------------------------------------------

    /// 真实 `node` 输出，已截去 ip_list / feature_flag 等未映射字段。
    const REAL_NODE: &str = r#"{
      "peer_id": 1114963682,
      "ipv4_addr": "10.126.126.1/24",
      "proxy_cidrs": [],
      "hostname": "calib-a",
      "stun_info": {
        "udp_nat_type": 6,
        "tcp_nat_type": 6,
        "last_update_time": 1796703112,
        "public_ip": ["223.160.115.181", "240a:42c2:e002:d66:a0e4:746b:4a38:683a"],
        "min_port": 15002,
        "max_port": 30682
      },
      "inst_id": "280f1f51-e2d3-43c9-9a5a-5cf5ae0626f8",
      "listeners": ["ring://280f1f51", "tcp://0.0.0.0:21010", "udp://0.0.0.0:21010"],
      "version": "2.6.4-8428a89d",
      "public_ipv6_addr": null,
      "ipv6_public_addr_prefix": null
    }"#;

    #[test]
    fn real_node_snapshot_264() {
        let v: Value = serde_json::from_str(REAL_NODE).unwrap();
        let n = NodeInfo::from_value(&v);

        // 上游字段是 ipv4_addr 且带 /24；裸地址和原始 CIDR 都要拿到。
        assert_eq!(n.ipv4.as_deref(), Some("10.126.126.1"));
        assert_eq!(n.ipv4_cidr.as_deref(), Some("10.126.126.1/24"));
        // peer_id 是数字，不能丢。
        assert_eq!(n.peer_id.as_deref(), Some("1114963682"));
        assert_eq!(n.inst_id.as_deref(), Some("280f1f51-e2d3-43c9-9a5a-5cf5ae0626f8"));
        // NAT 只在 stun_info 里，且是数字 6。
        assert_eq!(n.nat_type, NatType::Symmetric);
        assert!(n.nat_type.is_symmetric());
        assert_eq!(n.nat_type.label(), "对称型");
        // public_ip 是数组，v4 在前。
        assert_eq!(n.public_ip.as_deref(), Some("223.160.115.181"));
        assert_eq!(n.listeners.len(), 3);
        assert_eq!(n.version.as_deref(), Some("2.6.4-8428a89d"));
    }

    /// 真实 `peer` 输出（本机 + 一个 p2p 直连 peer）。注意全是带单位的字符串。
    const REAL_PEER: &str = r#"[
      { "cidr": "10.126.126.1/24", "ipv4": "10.126.126.1", "hostname": "calib-a",
        "cost": "Local", "lat_ms": "-", "loss_rate": "-", "rx_bytes": "-", "tx_bytes": "-",
        "tunnel_proto": "-", "nat_type": "Symmetric", "id": "1114963682",
        "version": "2.6.4-8428a89d" },
      { "cidr": "", "ipv4": "", "hostname": "calib-relay",
        "cost": "p2p", "lat_ms": "0.06", "loss_rate": "0.0%", "rx_bytes": "1.75 kB",
        "tx_bytes": "1.76 kB", "tunnel_proto": "tcp", "nat_type": "Symmetric",
        "id": "1868564956", "version": "2.6.4-8428a89d" }
    ]"#;

    #[test]
    fn real_peer_snapshot_264() {
        let root: Value = serde_json::from_str(REAL_PEER).unwrap();
        let items = collect_items(&root, &["peers"]).unwrap();
        let peers: Vec<PeerInfo> = items.into_iter().map(PeerInfo::from_value).collect();
        assert_eq!(peers.len(), 2);

        let me = &peers[0];
        assert!(me.is_self);
        assert_eq!(me.cost, RouteCost::Local);
        // "-" 必须解析成 None，而不是 0（0 会让 UI 显示「延迟 0ms」的假数据）。
        assert_eq!(me.latency_ms, None);
        assert_eq!(me.rx_bytes, None);
        assert_eq!(me.loss_rate, None);

        let far = &peers[1];
        assert!(!far.is_self);
        assert!(!far.is_via_relay());
        assert_eq!(far.latency_ms, Some(0.06));
        assert_eq!(far.loss_rate, Some(0.0));
        assert_eq!(far.rx_bytes, Some((1.75 * 1024.0) as u64));
        assert_eq!(far.tunnel_proto.as_deref(), Some("tcp"));
        assert_eq!(far.nat_type, NatType::Symmetric);
        assert_eq!(far.peer_id.as_deref(), Some("1868564956"));
    }

    /// 真实 `route` 输出：**没有 cost 字段**，链路性质要从 path_len / next_hop 推。
    const REAL_ROUTE: &str = r#"[
      { "ipv4": "10.126.126.1/24", "hostname": "calib-a", "proxy_cidrs": "",
        "next_hop_ipv4": "-", "next_hop_hostname": "Local", "next_hop_lat": 0.0,
        "path_len": 0, "path_latency": 0,
        "next_hop_ipv4_lat_first": "-", "next_hop_hostname_lat_first": "Local",
        "path_len_lat_first": 0, "path_latency_lat_first": 0,
        "version": "2.6.4-8428a89d" },
      { "ipv4": "", "hostname": "calib-relay", "proxy_cidrs": "",
        "next_hop_ipv4": "DIRECT", "next_hop_hostname": "DIRECT", "next_hop_lat": 0.059,
        "path_len": 1, "path_latency": 0,
        "next_hop_ipv4_lat_first": "DIRECT", "next_hop_hostname_lat_first": "DIRECT",
        "path_len_lat_first": 1, "path_latency_lat_first": 0,
        "version": "2.6.4-8428a89d" }
    ]"#;

    #[test]
    fn real_route_snapshot_264_derives_cost() {
        let root: Value = serde_json::from_str(REAL_ROUTE).unwrap();
        let items = collect_items(&root, &["routes"]).unwrap();
        let routes: Vec<RouteInfo> = items.into_iter().map(RouteInfo::from_value).collect();
        assert_eq!(routes.len(), 2);

        // 本机：path_len 0 + Local
        assert_eq!(routes[0].cost, RouteCost::Local);
        assert_eq!(routes[0].path_len, 0);
        // 直连：上游写 "DIRECT"，不是 "p2p"
        assert_eq!(routes[1].cost, RouteCost::P2p);
        assert_eq!(routes[1].path_len, 1);
        assert_eq!(routes[1].next_hop_latency_ms, Some(0.059));

        // 关键回归：不能再返回 Unknown
        assert_ne!(routes[1].cost, RouteCost::Unknown(String::new()));
    }

    /// 中转场景：next_hop 是具体主机名 + path_len > 1。
    #[test]
    fn relay_route_is_derived_from_next_hop() {
        let v = json!({
            "hostname": "far", "next_hop_hostname": "relay-1", "path_len": 2,
            "next_hop_lat": 31.2, "path_latency": 58
        });
        let r = RouteInfo::from_value(&v);
        assert_eq!(r.cost, RouteCost::Relay);
        assert_eq!(r.path_len, 2);
        assert_eq!(r.path_latency_ms, Some(58.0));
    }

    /// 真实 `stats` 里流量相关的部分。
    const REAL_STATS: &str = r#"[
      {"name":"compression_bytes_rx_after","value":1842,"labels":{"network_name":"bintier-calib"}},
      {"name":"traffic_bytes_forwarded","value":0,"labels":{}},
      {"name":"traffic_bytes_rx","value":0,"labels":{}},
      {"name":"traffic_bytes_self_rx","value":2990,"labels":{}},
      {"name":"traffic_bytes_self_tx","value":1943,"labels":{}},
      {"name":"traffic_bytes_tx","value":0,"labels":{}},
      {"name":"traffic_packets_self_rx","value":17,"labels":{}},
      {"name":"traffic_packets_self_tx","value":11,"labels":{}}
    ]"#;

    #[test]
    fn real_stats_snapshot_264() {
        let root: Value = serde_json::from_str(REAL_STATS).unwrap();
        let items = collect_items(&root, &["stats"]).unwrap();
        let c = TrafficCounters::from_stats(&items);

        assert_eq!(c.self_rx_bytes, 2990);
        assert_eq!(c.self_tx_bytes, 1943);
        assert_eq!(c.forwarded_bytes, 0);
        assert_eq!(c.self_rx_packets, 17);
        assert_eq!(c.self_tx_packets, 11);
        assert!(!c.is_empty());
        assert_eq!(c.total_rx(), 2990);
        assert_eq!(c.total_tx(), 1943);
    }

    /// 上游删掉某个计数器时，缺项按 0 处理，不整条失败。
    #[test]
    fn stats_tolerates_missing_counters() {
        let v = json!([{"name":"traffic_bytes_self_rx","value":100,"labels":{}}]);
        let items = collect_items(&v, &["stats"]).unwrap();
        let c = TrafficCounters::from_stats(&items);
        assert_eq!(c.self_rx_bytes, 100);
        assert_eq!(c.self_tx_bytes, 0);
    }

    #[test]
    fn nat_type_codes_and_names_agree() {
        assert_eq!(NatType::from_code(6), NatType::Symmetric);
        assert_eq!(NatType::from_name("Symmetric"), NatType::Symmetric);
        assert_eq!(NatType::from_name("full_cone"), NatType::FullCone);
        assert_eq!(NatType::from_code(99), NatType::Other("99".into()));
        assert_eq!(NatType::from_name(""), NatType::Unknown);
        assert!(NatType::from_code(6).is_symmetric());
        assert!(!NatType::from_code(3).is_symmetric());
    }
}
