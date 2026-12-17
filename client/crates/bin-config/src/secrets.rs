//! 网络密钥的存储与引用。
//!
//! 约定：`instance.bin.toml` 只存 `secret_ref`（如 `dpapi:<id>`），**永不存明文**。
//!
//! - Windows：DPAPI（`CryptProtectData`），绑定当前用户，密文落盘；
//! - 其他平台：`0600` 权限的文件（Phase 4 换 Secret Service）。
//!
//! 禁止自造「AES + 硬编码 key」——那只是混淆，不是加密。

use std::path::{Path, PathBuf};

use crate::error::{ConfigError, Result};
use crate::paths::BinPaths;

/// 密钥存储强度，供 UI 与 `doctor` 诊断使用。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strength {
    /// 操作系统密钥保护（DPAPI / Keychain / Secret Service）。
    OsProtected,
    /// 仅靠文件权限，弱。
    WeakFile,
}

impl Strength {
    pub fn is_weak(self) -> bool {
        matches!(self, Self::WeakFile)
    }
}

/// 密钥引用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretRef {
    Dpapi(String),
    Plain(String),
}

impl SecretRef {
    pub fn parse(s: &str) -> Result<Self> {
        let (scheme, key) = s
            .split_once(':')
            .ok_or_else(|| ConfigError::Secret(s.to_string(), "expected `<scheme>:<key>`".into()))?;
        let key_ok = !key.is_empty()
            && key.len() <= 64
            && key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !key_ok {
            return Err(ConfigError::Secret(
                s.to_string(),
                "key must match [A-Za-z0-9_-]{1,64}".into(),
            ));
        }
        match scheme {
            "dpapi" => Ok(Self::Dpapi(key.to_string())),
            "plain" => Ok(Self::Plain(key.to_string())),
            other => Err(ConfigError::Secret(
                s.to_string(),
                format!("unknown scheme `{other}`"),
            )),
        }
    }

    pub fn scheme(&self) -> &'static str {
        match self {
            Self::Dpapi(_) => "dpapi",
            Self::Plain(_) => "plain",
        }
    }

    pub fn key(&self) -> &str {
        match self {
            Self::Dpapi(k) | Self::Plain(k) => k,
        }
    }
}

impl std::fmt::Display for SecretRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.scheme(), self.key())
    }
}

/// `Send` 是硬要求：采集线程持有 `Arc<Backend>`，而 Backend 间接持有本 trait 对象。
/// 实现里只有 `PathBuf` / 句柄，跨线程安全。
pub trait SecretStore: Send {
    fn strength(&self) -> Strength;
    fn put(&self, key: &str, secret: &str) -> Result<SecretRef>;
    fn get(&self, r: &SecretRef) -> Result<String>;
    fn delete(&self, r: &SecretRef) -> Result<()>;
}

/// 按平台选择实现。
pub fn open(paths: &BinPaths) -> Box<dyn SecretStore> {
    #[cfg(windows)]
    {
        Box::new(DpapiStore::new(paths.secrets_dir()))
    }
    #[cfg(not(windows))]
    {
        Box::new(FileStore::new(paths.secrets_dir()))
    }
}

// ---------------------------------------------------------------------------
// 文件实现（类 Unix / 便携模式 / 测试）
// ---------------------------------------------------------------------------

pub struct FileStore {
    dir: PathBuf,
}

impl FileStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    fn path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.secret"))
    }
}

impl SecretStore for FileStore {
    fn strength(&self) -> Strength {
        Strength::WeakFile
    }

    fn put(&self, key: &str, secret: &str) -> Result<SecretRef> {
        std::fs::create_dir_all(&self.dir).map_err(|e| ConfigError::io(&self.dir, e))?;
        let path = self.path(key);
        std::fs::write(&path, secret).map_err(|e| ConfigError::io(&path, e))?;
        restrict_permissions(&path)?;
        Ok(SecretRef::Plain(key.to_string()))
    }

    fn get(&self, r: &SecretRef) -> Result<String> {
        let path = self.path(r.key());
        std::fs::read_to_string(&path).map_err(|e| {
            ConfigError::Secret(r.to_string(), format!("read {}: {e}", path.display()))
        })
    }

    fn delete(&self, r: &SecretRef) -> Result<()> {
        let path = self.path(r.key());
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(ConfigError::io(&path, e)),
        }
    }
}

fn restrict_permissions(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(path)
            .map_err(|e| ConfigError::io(path, e))?
            .permissions();
        perms.set_mode(0o600);
        std::fs::set_permissions(path, perms).map_err(|e| ConfigError::io(path, e))?;
    }
    #[cfg(not(unix))]
    {
        // Windows 上由 DPAPI 保证机密性；此分支只用于测试/便携模式。
        let _ = path;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// DPAPI 实现（Windows）
// ---------------------------------------------------------------------------

#[cfg(windows)]
pub struct DpapiStore {
    dir: PathBuf,
}

#[cfg(windows)]
impl DpapiStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    fn path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.dpapi"))
    }
}

#[cfg(windows)]
impl SecretStore for DpapiStore {
    fn strength(&self) -> Strength {
        Strength::OsProtected
    }

    fn put(&self, key: &str, secret: &str) -> Result<SecretRef> {
        std::fs::create_dir_all(&self.dir).map_err(|e| ConfigError::io(&self.dir, e))?;
        let blob = dpapi::protect(secret.as_bytes())
            .map_err(|e| ConfigError::Secret(key.to_string(), e))?;
        let path = self.path(key);
        std::fs::write(&path, hex::encode(blob)).map_err(|e| ConfigError::io(&path, e))?;
        Ok(SecretRef::Dpapi(key.to_string()))
    }

    fn get(&self, r: &SecretRef) -> Result<String> {
        let path = self.path(r.key());
        let text = std::fs::read_to_string(&path)
            .map_err(|e| ConfigError::Secret(r.to_string(), format!("read: {e}")))?;
        let blob = hex::decode(text.trim())
            .map_err(|e| ConfigError::Secret(r.to_string(), format!("decode: {e}")))?;
        let plain = dpapi::unprotect(&blob).map_err(|e| ConfigError::Secret(r.to_string(), e))?;
        String::from_utf8(plain)
            .map_err(|e| ConfigError::Secret(r.to_string(), format!("utf8: {e}")))
    }

    fn delete(&self, r: &SecretRef) -> Result<()> {
        let path = self.path(r.key());
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(ConfigError::io(&path, e)),
        }
    }
}

#[cfg(windows)]
mod dpapi {
    use std::ffi::c_void;

    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    #[allow(non_snake_case)]
    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            p_data_in: *const DataBlob,
            sz_data_descr: *const u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *mut c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;

        fn CryptUnprotectData(
            p_data_in: *const DataBlob,
            ppsz_data_descr: *mut *mut u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *mut c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;

        fn LocalFree(h_mem: isize) -> isize;
    }

    /// 不弹任何 UI：后台服务/守护进程必须静默。
    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    pub fn protect(plain: &[u8]) -> Result<Vec<u8>, String> {
        let mut input = DataBlob {
            cb_data: plain.len() as u32,
            pb_data: plain.as_ptr() as *mut u8,
        };
        let mut output = DataBlob {
            cb_data: 0,
            pb_data: std::ptr::null_mut(),
        };

        let ok = unsafe {
            CryptProtectData(
                &mut input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(format!(
                "CryptProtectData failed: {}",
                std::io::Error::last_os_error()
            ));
        }

        let bytes = unsafe { std::slice::from_raw_parts(output.pb_data, output.cb_data as usize) };
        let owned = bytes.to_vec();
        unsafe {
            LocalFree(output.pb_data as isize);
        }
        Ok(owned)
    }

    pub fn unprotect(blob: &[u8]) -> Result<Vec<u8>, String> {
        let mut input = DataBlob {
            cb_data: blob.len() as u32,
            pb_data: blob.as_ptr() as *mut u8,
        };
        let mut output = DataBlob {
            cb_data: 0,
            pb_data: std::ptr::null_mut(),
        };

        let ok = unsafe {
            CryptUnprotectData(
                &mut input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(format!(
                "CryptUnprotectData failed: {}",
                std::io::Error::last_os_error()
            ));
        }

        let bytes = unsafe { std::slice::from_raw_parts(output.pb_data, output.cb_data as usize) };
        let owned = bytes.to_vec();
        unsafe {
            LocalFree(output.pb_data as isize);
        }
        Ok(owned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_ref_roundtrip() {
        let r = SecretRef::parse("dpapi:01JE7ZK3Q9X2M4T8").unwrap();
        assert_eq!(r.scheme(), "dpapi");
        assert_eq!(r.key(), "01JE7ZK3Q9X2M4T8");
        assert_eq!(r.to_string(), "dpapi:01JE7ZK3Q9X2M4T8");
    }

    #[test]
    fn secret_ref_rejects_bad_input() {
        assert!(SecretRef::parse("dpapi").is_err());
        assert!(SecretRef::parse("dpapi:").is_err());
        assert!(SecretRef::parse("dpapi:a/b").is_err());
        assert!(SecretRef::parse("nope:key").is_err());
    }

    #[test]
    fn file_store_roundtrip() {
        let dir = std::env::temp_dir().join(format!("bintier-secret-{}", uuid::Uuid::new_v4()));
        let store = FileStore::new(&dir);
        let r = store.put("t1", "s3cret").unwrap();
        assert_eq!(store.get(&r).unwrap(), "s3cret");
        store.delete(&r).unwrap();
        assert!(store.get(&r).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn dpapi_roundtrip() {
        let dir = std::env::temp_dir().join(format!("bintier-dpapi-{}", uuid::Uuid::new_v4()));
        let store = DpapiStore::new(&dir);
        assert_eq!(store.strength(), Strength::OsProtected);
        let r = store.put("t1", "s3cret").unwrap();
        assert_eq!(r.scheme(), "dpapi");
        assert_eq!(store.get(&r).unwrap(), "s3cret");
        store.delete(&r).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
