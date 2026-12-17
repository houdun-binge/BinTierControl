//! 拓扑 diff：把两次 `peer` 采样变成增量事件。
//!
//! 计数口径集中在这里：P2P / Relay 只统计**远端** peer，`Local` 不算链路。

use std::collections::BTreeMap;

use bin_rpc::{PeerInfo, RouteCost};
use serde::{Deserialize, Serialize};

/// 节点角色：拓扑上必须一眼分清「自己 / 其他用户 / 服务器」。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeerRole {
    /// 本机。
    SelfNode,
    /// 其他用户设备（有虚拟 IP 的普通节点）。
    User,
    /// 服务器 / 公共中转（通常无虚拟 IP）。
    Server,
}

/// 角色判定：
/// - `is_self` / Local 成本 → 自己
/// - 无虚拟 IP，或主机名像 server/relay/public → 服务器
/// - 有虚拟 IP → 其他用户设备
fn role_of(p: &PeerInfo) -> PeerRole {
    if p.is_self || matches!(p.cost, RouteCost::Local) {
        return PeerRole::SelfNode;
    }
    let named_server = p
        .hostname
        .as_deref()
        .map(|h| {
            let l = h.to_ascii_lowercase();
            l.contains("server") || l.contains("relay") || l.contains("public")
        })
        .unwrap_or(false);
    let has_vip = p
        .ipv4
        .as_deref()
        .map(|s| !s.trim().is_empty() && s.trim() != "-")
        .unwrap_or(false);
    if named_server || !has_vip {
        PeerRole::Server
    } else {
        PeerRole::User
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PeerSnapshot {
    pub key: String,
    pub hostname: Option<String>,
    pub ipv4: Option<String>,
    pub cost: RouteCost,
    pub latency_ms: Option<f64>,
    pub tunnel_proto: Option<String>,
    pub role: PeerRole,
}

impl PeerSnapshot {
    pub fn from_peer(p: &PeerInfo) -> Self {
        Self {
            key: key_of(p),
            hostname: p.hostname.clone(),
            ipv4: p.ipv4.clone(),
            cost: p.cost.clone(),
            latency_ms: p.latency_ms,
            tunnel_proto: p.tunnel_proto.clone(),
            role: role_of(p),
        }
    }
}

/// 稳定标识：优先 peer_id，其次虚拟 IP，最后 hostname。
pub fn key_of(p: &PeerInfo) -> String {
    if let Some(id) = p.peer_id.as_ref().filter(|s| !s.is_empty()) {
        return format!("id:{id}");
    }
    if let Some(ip) = p.ipv4.as_ref().filter(|s| !s.is_empty()) {
        return format!("ip:{ip}");
    }
    if let Some(h) = p.hostname.as_ref().filter(|s| !s.is_empty()) {
        return format!("host:{h}");
    }
    "unknown".to_string()
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TopologyDiff {
    pub upserts: Vec<PeerSnapshot>,
    /// 下线的 key。
    pub removed: Vec<String>,
    /// 远端 peer 总数。
    pub online: usize,
    pub p2p: usize,
    pub relay: usize,
    /// cost 未识别的远端 peer 数（UI 应显示「未知链路」而不是假装 P2P）。
    pub unknown: usize,
}

impl TopologyDiff {
    pub fn is_empty(&self) -> bool {
        self.upserts.is_empty() && self.removed.is_empty()
    }

    /// 把更晚的 diff 并入自己。
    ///
    /// 合并窗口（200ms）内同一实例可能攒下多条 diff，逐条发给前端会让 React Flow
    /// 连做十几次同构重排。合并规则：
    /// - `upserts` 按 `key` 去重，后者覆盖前者（保留首次出现的位置）；
    /// - `removed` 取并集，但已被后来 `upserts` 重新加入的 key 要剔除；
    /// - 计数是**绝对值**不是增量，直接取后者的。
    pub fn absorb(&mut self, later: TopologyDiff) {
        for snap in later.upserts {
            match self.upserts.iter_mut().find(|s| s.key == snap.key) {
                Some(slot) => *slot = snap,
                None => self.upserts.push(snap),
            }
        }

        for key in &later.removed {
            if !self.removed.contains(key) {
                self.removed.push(key.clone());
            }
        }

        // 先下线又上线：最终状态是在线，不能留在 removed 里。
        let readded: Vec<String> = self
            .removed
            .iter()
            .filter(|k| self.upserts.iter().any(|s| &s.key == *k))
            .cloned()
            .collect();
        self.removed.retain(|k| !readded.contains(k));

        self.online = later.online;
        self.p2p = later.p2p;
        self.relay = later.relay;
        self.unknown = later.unknown;
    }
}

/// 计算 diff 并返回新快照表。
///
/// `force_all = true` 时每个远端 peer 都进 `upserts`（用于周期性全量刷新，
/// 避免界面延迟长期不更新）；否则只推相对 `prev` 有变化的。
pub fn diff_peers(
    prev: &BTreeMap<String, PeerSnapshot>,
    peers: &[PeerInfo],
    force_all: bool,
) -> (BTreeMap<String, PeerSnapshot>, TopologyDiff) {
    let mut next: BTreeMap<String, PeerSnapshot> = BTreeMap::new();
    let mut diff = TopologyDiff::default();

    for p in peers {
        if p.is_self {
            continue;
        }
        let snap = PeerSnapshot::from_peer(p);
        match snap.cost {
            RouteCost::P2p => diff.p2p += 1,
            RouteCost::Relay => diff.relay += 1,
            RouteCost::Local => {}
            RouteCost::Unknown(_) => diff.unknown += 1,
        }

        let changed = force_all || prev.get(&snap.key) != Some(&snap);
        if changed {
            diff.upserts.push(snap.clone());
        }
        next.insert(snap.key.clone(), snap);
    }

    for key in prev.keys() {
        if !next.contains_key(key) {
            diff.removed.push(key.clone());
        }
    }

    diff.online = next.len();
    (next, diff)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(id: &str, cost: &str) -> PeerInfo {
        PeerInfo {
            hostname: Some(format!("host-{id}")),
            ipv4: Some(format!("10.0.0.{id}")),
            peer_id: Some(id.to_string()),
            cost: RouteCost::from_value(&serde_json::Value::String(cost.to_string())),
            latency_ms: Some(10.0),
            loss_rate: Some(0.0),
            rx_bytes: Some(0),
            tx_bytes: Some(0),
            tunnel_proto: Some("udp".into()),
            nat_type: bin_rpc::NatType::Unknown,
            version: Some("2.6.4".into()),
            is_self: false,
            raw: None,
        }
    }

    #[test]
    fn counts_p2p_and_relay_only_for_remote() {
        let peers = vec![peer("1", "p2p"), peer("2", "relay")];
        let (map, diff) = diff_peers(&BTreeMap::new(), &peers, false);
        assert_eq!(map.len(), 2);
        assert_eq!(diff.online, 2);
        assert_eq!(diff.p2p, 1);
        assert_eq!(diff.relay, 1);
        assert_eq!(diff.upserts.len(), 2);
    }

    #[test]
    fn self_is_excluded() {
        let mut me = peer("0", "Local");
        me.is_self = true;
        let (map, diff) = diff_peers(&BTreeMap::new(), &[me, peer("1", "p2p")], false);
        assert_eq!(map.len(), 1);
        assert_eq!(diff.online, 1);
        assert_eq!(diff.p2p, 1);
    }

    #[test]
    fn unchanged_peer_produces_no_event() {
        let peers = vec![peer("1", "p2p")];
        let (map, first) = diff_peers(&BTreeMap::new(), &peers, false);
        assert_eq!(first.upserts.len(), 1);

        let (_, second) = diff_peers(&map, &peers, false);
        assert!(second.upserts.is_empty());
        assert!(second.is_empty());
    }

    #[test]
    fn force_all_resends_unchanged_peers() {
        let peers = vec![peer("1", "p2p")];
        let (map, _) = diff_peers(&BTreeMap::new(), &peers, false);
        let (_, forced) = diff_peers(&map, &peers, true);
        assert_eq!(forced.upserts.len(), 1, "周期性全量刷新要重发未变 peer");
    }

    #[test]
    fn disappeared_peer_is_removed() {
        let (map, _) = diff_peers(
            &BTreeMap::new(),
            &[peer("1", "p2p"), peer("2", "p2p")],
            false,
        );
        let (next, diff) = diff_peers(&map, &[peer("1", "p2p")], false);
        assert_eq!(next.len(), 1);
        assert_eq!(diff.removed, vec!["id:2".to_string()]);
    }

    #[test]
    fn cost_change_triggers_upsert() {
        let (map, _) = diff_peers(&BTreeMap::new(), &[peer("1", "p2p")], false);
        let (_, diff) = diff_peers(&map, &[peer("1", "relay")], false);
        assert_eq!(diff.upserts.len(), 1);
        assert_eq!(diff.relay, 1);
        assert_eq!(diff.p2p, 0);
    }

    #[test]
    fn unknown_cost_is_counted_separately() {
        let (_, diff) = diff_peers(&BTreeMap::new(), &[peer("1", "weird")], false);
        assert_eq!(diff.unknown, 1);
        assert_eq!(diff.p2p, 0);
        assert_eq!(diff.relay, 0);
    }

    #[test]
    fn key_falls_back_to_ip_then_hostname() {
        let mut p = peer("1", "p2p");
        p.peer_id = None;
        assert_eq!(key_of(&p), "ip:10.0.0.1");
        p.ipv4 = None;
        assert_eq!(key_of(&p), "host:host-1");
    }

    #[test]
    fn absorb_dedupes_upserts_by_key() {
        let mut a = TopologyDiff {
            upserts: vec![PeerSnapshot::from_peer(&peer("1", "p2p"))],
            removed: vec![],
            online: 1,
            p2p: 1,
            relay: 0,
            unknown: 0,
        };
        let mut later = peer("1", "relay");
        later.latency_ms = Some(50.0);
        let b = TopologyDiff {
            upserts: vec![PeerSnapshot::from_peer(&later)],
            removed: vec![],
            online: 1,
            p2p: 0,
            relay: 1,
            unknown: 0,
        };
        a.absorb(b);

        assert_eq!(a.upserts.len(), 1, "同一条链路只留一份");
        assert_eq!(a.upserts[0].cost, RouteCost::Relay, "后者覆盖前者");
        assert_eq!(a.upserts[0].latency_ms, Some(50.0));
        assert_eq!(a.relay, 1, "计数取绝对值");
        assert_eq!(a.p2p, 0);
    }

    #[test]
    fn absorb_drops_removed_keys_that_came_back() {
        let mut a = TopologyDiff {
            upserts: vec![],
            removed: vec!["id:2".into()],
            online: 0,
            p2p: 0,
            relay: 0,
            unknown: 0,
        };
        let b = TopologyDiff {
            upserts: vec![PeerSnapshot::from_peer(&peer("2", "p2p"))],
            removed: vec![],
            online: 1,
            p2p: 1,
            relay: 0,
            unknown: 0,
        };
        a.absorb(b);
        assert!(a.removed.is_empty(), "先下线又上线，最终是在线");
        assert_eq!(a.upserts.len(), 1);
    }

    #[test]
    fn absorb_unions_removed() {
        let mut a = TopologyDiff {
            removed: vec!["id:1".into()],
            ..Default::default()
        };
        let b = TopologyDiff {
            removed: vec!["id:1".into(), "id:3".into()],
            ..Default::default()
        };
        a.absorb(b);
        assert_eq!(a.removed, vec!["id:1".to_string(), "id:3".to_string()]);
    }

    #[test]
    fn role_distinguishes_self_user_server() {
        let mut me = peer("0", "local");
        me.is_self = true;
        assert_eq!(role_of(&me), PeerRole::SelfNode);

        let user = peer("1", "p2p");
        assert_eq!(role_of(&user), PeerRole::User);

        // 无虚拟 IP → 服务器
        let mut srv = peer("2", "p2p");
        srv.ipv4 = None;
        assert_eq!(role_of(&srv), PeerRole::Server);

        // 主机名像 server，即便有 IP 也算服务器
        let mut named = peer("3", "p2p");
        named.hostname = Some("PublicServer_VM".into());
        assert_eq!(role_of(&named), PeerRole::Server);

        assert_eq!(PeerSnapshot::from_peer(&user).role, PeerRole::User);
    }
}
