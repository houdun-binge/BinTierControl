//! 端口探测。
//!
//! 只做一件事：判断某个端口现在能不能**独占**绑定。
//!
//! 为什么需要它：`easytier-core` 的监听端口默认写死 11010，第二个实例启动时
//! 内核会在几十毫秒内 `failed to listen on tcp://0.0.0.0:11010` 秒退，
//! 上层拿到的是含糊的 E2001「进程启动失败」。提前探一次端口，
//! 才能在用户点「启动」之前给出 E2002「端口已被占用」。

/// 端口能否独占绑定（TCP 与 UDP 都要能绑）。
///
/// 内核同时监听 tcp/udp 同一个端口号，只测 TCP 会把「UDP 被占」判成可用。
/// 探测会真的 bind 一次然后立刻释放，因此**不要**在持有其它句柄的端口上调它。
pub fn port_bindable(port: u16) -> bool {
    if port == 0 {
        return true;
    }
    if std::net::TcpListener::bind(("0.0.0.0", port)).is_err() {
        return false;
    }
    if std::net::UdpSocket::bind(("0.0.0.0", port)).is_err() {
        return false;
    }
    true
}

/// 从 `start` 起找一个空闲端口，最多试 `span` 个。
///
/// 返回 `None` 表示这一段全被占了——调用方应保留原值，让预检去报错，
/// 而不是随便给一个可能更糟的端口。
pub fn first_free_port(start: u16, span: u16) -> Option<u16> {
    (0..span)
        .map(|i| start.saturating_add(i))
        .find(|p| port_bindable(*p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_busy_port() {
        // 占住一个系统分配的端口，再去探它必然失败。
        let held = std::net::TcpListener::bind(("0.0.0.0", 0)).expect("bind ephemeral");
        let port = held.local_addr().expect("local_addr").port();
        assert!(!port_bindable(port), "已绑定的端口应判为不可用");
        drop(held);
    }

    #[test]
    fn free_port_is_bindable_after_release() {
        let port = {
            let held = std::net::TcpListener::bind(("0.0.0.0", 0)).expect("bind ephemeral");
            let p = held.local_addr().expect("local_addr").port();
            drop(held);
            p
        };
        // 释放后应当可用（极小概率被别的进程抢走，那时也只是跳过断言）。
        if port_bindable(port) {
            assert!(first_free_port(port, 1) == Some(port));
        }
    }

    #[test]
    fn zero_port_is_not_a_conflict() {
        // wg=0 表示关闭监听，不能当成「占用 0 端口」。
        assert!(port_bindable(0));
    }

    #[test]
    fn first_free_port_skips_the_busy_one() {
        let held = std::net::TcpListener::bind(("0.0.0.0", 0)).expect("bind ephemeral");
        let busy = held.local_addr().expect("local_addr").port();
        if busy >= u16::MAX {
            return;
        }
        let got = first_free_port(busy, 8);
        assert!(got.is_some(), "至少能找到一个空闲端口");
        assert_ne!(got, Some(busy), "不能返回已被占用的端口");
    }
}
