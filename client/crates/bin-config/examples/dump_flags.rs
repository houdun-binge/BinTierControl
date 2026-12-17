//! 内核兼容性验证工具：渲染全非默认 advanced 的 core.toml，
//! 供 core.exe --check-config 与逐键类型探针校验。
//! 内核升级（如 2.7.x）后重跑一次，确认 [flags]/[secure_mode] 键名仍然有效。
use bin_config::render::build_core_toml;
use bin_config::schema::{AdvancedFlags, InstanceConfig};

fn main() {
    let mut cfg = InstanceConfig::new("adv-net");
    cfg.network.name = "adv-net".into();
    cfg.network.secret_ref = "dpapi:inst:test".into();
    cfg.network.ipv4 = Some("10.55.55.1".into());
    cfg.advanced = AdvancedFlags {
        latency_first: true,
        private_mode: false,
        enable_encryption: false,
        encryption_algorithm: "aes-ccm".into(),
        enable_kcp_proxy: true,
        disable_kcp_input: true,
        enable_quic_proxy: true,
        disable_quic_input: true,
        disable_relay_kcp: true,
        disable_relay_quic: true,
        enable_relay_foreign_network_kcp: true,
        enable_relay_foreign_network_quic: true,
        default_protocol: "quic".into(),
        p2p_only: true,
        disable_p2p: true,
        need_p2p: true,
        lazy_p2p: true,
        disable_udp_hole_punching: true,
        disable_tcp_hole_punching: true,
        disable_upnp: true,
        disable_sym_hole_punching: true,
        relay_all_peer_rpc: true,
        bind_device: false,
        multi_thread: false,
        use_smoltcp: true,
        no_tun: true,
        enable_ipv6: false,
        mtu: 1400,
        dev_name: "bintier-test0".into(),
        enable_exit_node: true,
        proxy_forward_by_system: true,
        accept_dns: true,
        enable_foreign_network_whitelist: true,
        foreign_network_whitelist: "netA netB".into(),
        secure_mode_enabled: true,
        local_private_key: "dGVzdC1wcml2YXRlLWtleQ==".into(),
    };
    let out = build_core_toml(&cfg, "s3cret", "2026-12-09T18:15:00+08:00").unwrap();
    print!("{out}");
}
