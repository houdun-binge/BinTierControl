//! 端口分配。
//!
//! 为什么不复用 EasyTier 的默认 15888：
//! 用户机器上很可能已经有一个 EasyTier 实例（官方 GUI、一键脚本、旧版 BinEasyTier）
//! 占着 15888–15900 的某一段，盲目复用会连错进程、读错状态。
//!
//! 因此 RPC 从 15890 起算，监听端口从 11010 起算、每实例步进 10000，
//! 并且全部落盘持久化 —— 重启后同一实例拿回同一端口。

use std::collections::{BTreeMap, BTreeSet};
use std::net::{Ipv4Addr, TcpListener, UdpSocket};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{ProcessError, Result};

pub const DEFAULT_RPC_BASE: u16 = 15890;
pub const DEFAULT_LISTEN_BASE: u16 = 11010;
pub const LISTEN_STEP: u16 = 10000;
/// RPC 端口最多向上探测多少个。
pub const RPC_SCAN_LIMIT: u16 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortPair {
    pub rpc: u16,
    pub listen: u16,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PortsFile {
    /// key 形如 `"15888:其他 EasyTier"`，只取冒号前的端口号。
    #[serde(default)]
    pub reserved: BTreeMap<String, String>,
    #[serde(default)]
    pub allocated: BTreeMap<String, PortPair>,
}

pub struct PortAllocator {
    path: PathBuf,
    rpc_base: u16,
    listen_base: u16,
    state: PortsFile,
}

impl PortAllocator {
    pub fn load(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        let state = match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| {
                ProcessError::io(
                    &path,
                    std::io::Error::new(std::io::ErrorKind::InvalidData, e),
                )
            })?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => PortsFile::default(),
            Err(e) => return Err(ProcessError::io(&path, e)),
        };
        Ok(Self {
            path,
            rpc_base: DEFAULT_RPC_BASE,
            listen_base: DEFAULT_LISTEN_BASE,
            state,
        })
    }

    /// 自定义起算端口（测试、便携部署）。
    pub fn with_bases(path: impl Into<PathBuf>, rpc_base: u16, listen_base: u16) -> Result<Self> {
        let mut me = Self::load(path)?;
        me.rpc_base = rpc_base;
        me.listen_base = listen_base;
        Ok(me)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn get(&self, id: &str) -> Option<PortPair> {
        self.state.allocated.get(id).copied()
    }

    pub fn allocated(&self) -> &BTreeMap<String, PortPair> {
        &self.state.allocated
    }

    /// 为实例取号。已分配且端口仍空闲则复用。
    pub fn allocate(&mut self, id: &str) -> Result<PortPair> {
        if let Some(existing) = self.state.allocated.get(id).copied() {
            if tcp_free(existing.rpc) && tcp_free(existing.listen) && udp_free(existing.listen) {
                return Ok(existing);
            }
        }

        let reserved = self.reserved_ports();
        let used_rpc: BTreeSet<u16> = self
            .state
            .allocated
            .values()
            .map(|p| p.rpc)
            .chain(reserved.iter().copied())
            .collect();
        let used_listen: BTreeSet<u16> = self
            .state
            .allocated
            .values()
            .map(|p| p.listen)
            .chain(reserved.iter().copied())
            .collect();

        for i in 0..RPC_SCAN_LIMIT {
            let rpc = self.rpc_base.saturating_add(i);
            if used_rpc.contains(&rpc) || !tcp_free(rpc) {
                continue;
            }
            let listen = self
                .listen_base
                .saturating_add(i.saturating_mul(LISTEN_STEP));
            if used_listen.contains(&listen) || !tcp_free(listen) || !udp_free(listen) {
                continue;
            }

            let pair = PortPair { rpc, listen };
            self.state.allocated.insert(id.to_string(), pair);
            self.save()?;
            return Ok(pair);
        }

        Err(ProcessError::PortExhausted)
    }

    pub fn release(&mut self, id: &str) -> Result<()> {
        if self.state.allocated.remove(id).is_some() {
            self.save()?;
        }
        Ok(())
    }

    fn reserved_ports(&self) -> BTreeSet<u16> {
        self.state
            .reserved
            .keys()
            .filter_map(|k| k.split(':').next())
            .filter_map(|p| p.trim().parse::<u16>().ok())
            .collect()
    }

    fn save(&self) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| ProcessError::io(parent, e))?;
        }
        let body = serde_json::to_string_pretty(&self.state)
            .map_err(|e| ProcessError::io(&self.path, std::io::Error::other(e)))?;
        std::fs::write(&self.path, body).map_err(|e| ProcessError::io(&self.path, e))
    }
}

fn tcp_free(port: u16) -> bool {
    TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok()
}

fn udp_free(port: u16) -> bool {
    UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn temp_path() -> PathBuf {
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!("bintier-ports-{}-{}.json", std::process::id(), n))
    }

    /// 每个测试独占一段端口，避免测试并行时互相抢端口造成假失败。
    fn range(tag: u16) -> (u16, u16) {
        (16_000 + tag * 40, 13_000 + tag * 500)
    }

    fn allocator(tag: u16) -> (PortAllocator, PathBuf) {
        let (rpc, listen) = range(tag);
        let p = temp_path();
        let a = PortAllocator::with_bases(&p, rpc, listen).unwrap();
        (a, p)
    }

    #[test]
    fn allocation_is_stable_per_instance() {
        let (mut a, path) = allocator(1);
        let p1 = a.allocate("alpha").unwrap();
        let p2 = a.allocate("alpha").unwrap();
        assert_eq!(p1, p2, "same instance must keep its ports");

        let p3 = a.allocate("beta").unwrap();
        assert_ne!(p1.rpc, p3.rpc);
        assert_ne!(p1.listen, p3.listen);

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn allocation_persists_across_reload() {
        let (mut a, path) = allocator(2);
        let p = a.allocate("alpha").unwrap();
        drop(a);

        let (rpc, listen) = range(2);
        let reloaded = PortAllocator::with_bases(&path, rpc, listen).unwrap();
        assert_eq!(reloaded.get("alpha"), Some(p));

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn release_frees_the_number() {
        let (mut a, path) = allocator(3);
        let p = a.allocate("alpha").unwrap();
        a.release("alpha").unwrap();
        assert!(a.get("alpha").is_none());
        let again = a.allocate("alpha").unwrap();
        assert_eq!(p, again, "released port should be reused");

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn reserved_ports_are_skipped() {
        let (rpc, listen) = range(4);
        let path = temp_path();
        let body = format!(
            "{{\"reserved\":{{\"{rpc}:已有的 EasyTier\":\"外部实例\"}},\"allocated\":{{}}}}"
        );
        std::fs::write(&path, body).unwrap();

        let mut a = PortAllocator::with_bases(&path, rpc, listen).unwrap();
        let p = a.allocate("alpha").unwrap();
        assert_ne!(p.rpc, rpc);

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn busy_port_is_avoided() {
        let (rpc, listen) = range(5);
        let path = temp_path();
        let mut a = PortAllocator::with_bases(&path, rpc, listen).unwrap();

        let hog = TcpListener::bind((Ipv4Addr::LOCALHOST, rpc)).unwrap();
        let p = a.allocate("alpha").unwrap();
        assert_ne!(p.rpc, rpc);
        drop(hog);

        let _ = std::fs::remove_file(path);
    }
}
