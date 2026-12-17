//! 提权内核助手的本机通道。
//!
//! 父进程只把随机管道名交给 `ShellExecuteW("runas")` 子进程；会话令牌与
//! 启动参数经受限的命名管道传输，不出现在命令行、日志或落盘文件中。

use crate::error::{PlatformError, Result};

pub const HELPER_ARG_PREFIX: &str = "--bintier-elevated-helper=";
pub const MAX_FRAME_BYTES: usize = 64 * 1024;
const PIPE_PREFIX: &str = "bintier-elevated-";

/// 从命令行参数中提取助手随机令牌；没有该参数时返回 `None`。
pub fn helper_token_from_args<I>(args: I) -> Option<String>
where
    I: IntoIterator<Item = String>,
{
    for arg in args {
        if let Some(token) = arg.strip_prefix(HELPER_ARG_PREFIX) {
            return Some(token.trim().to_string());
        }
    }
    None
}

pub fn valid_helper_token(token: &str) -> bool {
    (16..=64).contains(&token.len())
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn pipe_name(token: &str) -> Result<String> {
    if !valid_helper_token(token) {
        return Err(PlatformError::Ipc("invalid helper token".into()));
    }
    Ok(format!(r"\\.\pipe\{PIPE_PREFIX}{token}"))
}

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;
    use std::thread;
    use std::time::{Duration, Instant};

    use crate::error::{PlatformError, Result};

    use super::{pipe_name, MAX_FRAME_BYTES};

    const INVALID_HANDLE_VALUE: isize = -1;
    const PIPE_ACCESS_DUPLEX: u32 = 0x0000_0003;
    const FILE_FLAG_FIRST_PIPE_INSTANCE: u32 = 0x0008_0000;
    const PIPE_TYPE_BYTE: u32 = 0x0000_0000;
    const PIPE_READMODE_BYTE: u32 = 0x0000_0000;
    const PIPE_WAIT: u32 = 0x0000_0000;
    const PIPE_REJECT_REMOTE_CLIENTS: u32 = 0x0000_0008;
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const OPEN_EXISTING: u32 = 3;
    const ERROR_FILE_NOT_FOUND: u32 = 2;
    const ERROR_ACCESS_DENIED: u32 = 5;
    const ERROR_BROKEN_PIPE: u32 = 109;
    const ERROR_PIPE_BUSY: u32 = 231;
    const ERROR_PIPE_CONNECTED: u32 = 535;
    const ERROR_IO_PENDING: u32 = 997;
    const WAIT_OBJECT_0: u32 = 0;
    const WAIT_TIMEOUT: u32 = 258;

    #[repr(C)]
    #[derive(Default)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        h_event: isize,
    }

    #[allow(non_snake_case)]
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateNamedPipeW(
            name: *const u16,
            open_mode: u32,
            pipe_mode: u32,
            max_instances: u32,
            out_buffer_size: u32,
            in_buffer_size: u32,
            default_timeout: u32,
            security_attributes: *mut c_void,
        ) -> isize;
        fn CreateFileW(
            name: *const u16,
            desired_access: u32,
            share_mode: u32,
            security_attributes: *mut c_void,
            creation_disposition: u32,
            flags_and_attributes: u32,
            template_file: isize,
        ) -> isize;
        fn ConnectNamedPipe(handle: isize, overlapped: *mut Overlapped) -> i32;
        fn GetOverlappedResult(
            handle: isize,
            overlapped: *mut Overlapped,
            transferred: *mut u32,
            wait: i32,
        ) -> i32;
        fn CancelIoEx(handle: isize, overlapped: *mut Overlapped) -> i32;
        fn ReadFile(
            handle: isize,
            buffer: *mut u8,
            to_read: u32,
            read: *mut u32,
            overlapped: *mut Overlapped,
        ) -> i32;
        fn WriteFile(
            handle: isize,
            buffer: *const u8,
            to_write: u32,
            written: *mut u32,
            overlapped: *mut Overlapped,
        ) -> i32;
        fn PeekNamedPipe(
            handle: isize,
            buffer: *mut u8,
            buffer_size: u32,
            bytes_read: *mut u32,
            total_available: *mut u32,
            bytes_left: *mut u32,
        ) -> i32;
        fn CreateEventW(
            security_attributes: *mut c_void,
            manual_reset: i32,
            initial_state: i32,
            name: *const u16,
        ) -> isize;
        fn WaitForSingleObject(handle: isize, milliseconds: u32) -> u32;
        fn CloseHandle(handle: isize) -> i32;
        fn GetLastError() -> u32;
    }

    fn wide(value: &str) -> Vec<u16> {
        std::ffi::OsStr::new(value)
            .encode_wide()
            .chain(Some(0))
            .collect()
    }

    fn last_error(context: &str) -> PlatformError {
        let code = unsafe { GetLastError() };
        PlatformError::Ipc(format!("{context} (win32={code})"))
    }

    struct WinHandle {
        raw: isize,
    }

    impl WinHandle {
        fn new(raw: isize, context: &str) -> Result<Self> {
            if raw == 0 || raw == INVALID_HANDLE_VALUE {
                return Err(last_error(context));
            }
            Ok(Self { raw })
        }

    }

    impl Drop for WinHandle {
        fn drop(&mut self) {
            if self.raw != 0 && self.raw != INVALID_HANDLE_VALUE {
                unsafe {
                    CloseHandle(self.raw);
                }
            }
        }
    }

    pub struct NamedPipeServer {
        handle: WinHandle,
    }

    impl NamedPipeServer {
        pub fn bind(token: &str) -> Result<Self> {
            let name = wide(&pipe_name(token)?);
            let mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
            let raw = unsafe {
                CreateNamedPipeW(
                    name.as_ptr(),
                    PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                    mode,
                    1,
                    64 * 1024,
                    64 * 1024,
                    0,
                    ptr::null_mut(),
                )
            };
            Ok(Self {
                handle: WinHandle::new(raw, "create helper pipe")?,
            })
        }

        pub fn accept(self, timeout: Duration) -> Result<PipeConnection> {
            let event = WinHandle::new(
                unsafe { CreateEventW(ptr::null_mut(), 1, 0, ptr::null()) },
                "create helper pipe event",
            )?;
            let mut overlapped = Overlapped {
                h_event: event.raw,
                ..Default::default()
            };
            let result = unsafe { ConnectNamedPipe(self.handle.raw, &mut overlapped) };
            if result == 0 {
                let code = unsafe { GetLastError() };
                match code {
                    ERROR_PIPE_CONNECTED => {}
                    ERROR_IO_PENDING => {
                        let wait_ms = timeout.as_millis().min(u32::MAX as u128) as u32;
                        let waited = unsafe { WaitForSingleObject(event.raw, wait_ms) };
                        if waited == WAIT_OBJECT_0 {
                            let mut transferred = 0u32;
                            if unsafe {
                                GetOverlappedResult(
                                    self.handle.raw,
                                    &mut overlapped,
                                    &mut transferred,
                                    0,
                                )
                            } == 0
                            {
                                return Err(last_error("finish helper pipe connection"));
                            }
                        } else if waited == WAIT_TIMEOUT {
                            unsafe {
                                CancelIoEx(self.handle.raw, &mut overlapped);
                            }
                            return Err(PlatformError::Ipc(
                                "timed out waiting for helper connection".into(),
                            ));
                        } else {
                            return Err(last_error("wait for helper pipe connection"));
                        }
                    }
                    _ => {
                        return Err(PlatformError::Ipc(format!(
                            "connect helper pipe failed (win32={code})"
                        )));
                    }
                }
            }
            Ok(PipeConnection {
                handle: self.handle,
            })
        }
    }

    pub struct NamedPipeClient;

    impl NamedPipeClient {
        pub fn connect(token: &str, timeout: Duration) -> Result<PipeConnection> {
            let name = wide(&pipe_name(token)?);
            let deadline = Instant::now() + timeout;
            loop {
                let raw = unsafe {
                    CreateFileW(
                        name.as_ptr(),
                        GENERIC_READ | GENERIC_WRITE,
                        0,
                        ptr::null_mut(),
                        OPEN_EXISTING,
                        0,
                        0,
                    )
                };
                if raw != INVALID_HANDLE_VALUE {
                    return Ok(PipeConnection {
                        handle: WinHandle { raw },
                    });
                }
                let code = unsafe { GetLastError() };
                if !matches!(code, ERROR_FILE_NOT_FOUND | ERROR_PIPE_BUSY) {
                    return Err(PlatformError::Ipc(format!(
                        "open helper pipe failed (win32={code})"
                    )));
                }
                if Instant::now() >= deadline {
                    return Err(PlatformError::Ipc(
                        "timed out opening helper pipe".into(),
                    ));
                }
                thread::sleep(Duration::from_millis(25));
            }
        }
    }

    pub struct PipeConnection {
        handle: WinHandle,
    }

    impl PipeConnection {
        fn wait_available(&self, needed: usize, timeout: Duration) -> Result<()> {
            let deadline = Instant::now() + timeout;
            loop {
                let mut available = 0u32;
                let ok = unsafe {
                    PeekNamedPipe(
                        self.handle.raw,
                        ptr::null_mut(),
                        0,
                        ptr::null_mut(),
                        &mut available,
                        ptr::null_mut(),
                    )
                };
                if ok == 0 {
                    let code = unsafe { GetLastError() };
                    if code == ERROR_BROKEN_PIPE || code == ERROR_ACCESS_DENIED {
                        return Err(PlatformError::Ipc("helper channel closed".into()));
                    }
                    return Err(PlatformError::Ipc(format!(
                        "peek helper pipe failed (win32={code})"
                    )));
                }
                if available as usize >= needed {
                    return Ok(());
                }
                if Instant::now() >= deadline {
                    return Err(PlatformError::Ipc(
                        "timed out waiting for helper response".into(),
                    ));
                }
                thread::sleep(Duration::from_millis(10));
            }
        }

        fn write_all(&mut self, bytes: &[u8]) -> Result<()> {
            let mut offset = 0usize;
            while offset < bytes.len() {
                let remaining = (bytes.len() - offset).min(u32::MAX as usize) as u32;
                let mut written = 0u32;
                let ok = unsafe {
                    WriteFile(
                        self.handle.raw,
                        bytes[offset..].as_ptr(),
                        remaining,
                        &mut written,
                        ptr::null_mut(),
                    )
                };
                if ok == 0 {
                    return Err(last_error("write helper pipe"));
                }
                if written == 0 {
                    return Err(PlatformError::Ipc("helper pipe write made no progress".into()));
                }
                offset += written as usize;
            }
            Ok(())
        }

        fn read_exact(&mut self, buffer: &mut [u8]) -> Result<()> {
            let mut offset = 0usize;
            while offset < buffer.len() {
                let remaining = (buffer.len() - offset).min(u32::MAX as usize) as u32;
                let mut read = 0u32;
                let ok = unsafe {
                    ReadFile(
                        self.handle.raw,
                        buffer[offset..].as_mut_ptr(),
                        remaining,
                        &mut read,
                        ptr::null_mut(),
                    )
                };
                if ok == 0 {
                    return Err(last_error("read helper pipe"));
                }
                if read == 0 {
                    return Err(PlatformError::Ipc("helper channel closed".into()));
                }
                offset += read as usize;
            }
            Ok(())
        }

        pub fn write_frame(&mut self, payload: &[u8]) -> Result<()> {
            if payload.len() > MAX_FRAME_BYTES {
                return Err(PlatformError::Ipc("helper message too large".into()));
            }
            let mut frame = Vec::with_capacity(4 + payload.len());
            frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            frame.extend_from_slice(payload);
            self.write_all(&frame)
        }

        pub fn read_frame(&mut self, timeout: Duration) -> Result<Vec<u8>> {
            self.wait_available(4, timeout)?;
            let mut len_bytes = [0u8; 4];
            self.read_exact(&mut len_bytes)?;
            let len = u32::from_le_bytes(len_bytes) as usize;
            if len > MAX_FRAME_BYTES {
                return Err(PlatformError::Ipc("helper message too large".into()));
            }
            if len == 0 {
                return Ok(Vec::new());
            }
            self.wait_available(len, timeout)?;
            let mut payload = vec![0u8; len];
            self.read_exact(&mut payload)?;
            Ok(payload)
        }

        pub fn read_frame_blocking(&mut self) -> Result<Vec<u8>> {
            let mut len_bytes = [0u8; 4];
            self.read_exact(&mut len_bytes)?;
            let len = u32::from_le_bytes(len_bytes) as usize;
            if len > MAX_FRAME_BYTES {
                return Err(PlatformError::Ipc("helper message too large".into()));
            }
            let mut payload = vec![0u8; len];
            if len > 0 {
                self.read_exact(&mut payload)?;
            }
            Ok(payload)
        }

        pub fn is_alive(&self) -> bool {
            let mut available = 0u32;
            unsafe {
                PeekNamedPipe(
                    self.handle.raw,
                    ptr::null_mut(),
                    0,
                    ptr::null_mut(),
                    &mut available,
                    ptr::null_mut(),
                ) != 0
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::time::Duration;

    use crate::error::{PlatformError, Result};

    pub struct NamedPipeServer;
    pub struct NamedPipeClient;
    pub struct PipeConnection;

    impl NamedPipeServer {
        pub fn bind(_token: &str) -> Result<Self> {
            Err(PlatformError::NotSupported("elevated helper pipe"))
        }

        pub fn accept(self, _timeout: Duration) -> Result<PipeConnection> {
            Err(PlatformError::NotSupported("elevated helper pipe"))
        }
    }

    impl NamedPipeClient {
        pub fn connect(_token: &str, _timeout: Duration) -> Result<PipeConnection> {
            Err(PlatformError::NotSupported("elevated helper pipe"))
        }
    }

    impl PipeConnection {
        pub fn write_frame(&mut self, _payload: &[u8]) -> Result<()> {
            Err(PlatformError::NotSupported("elevated helper pipe"))
        }

        pub fn read_frame(&mut self, _timeout: Duration) -> Result<Vec<u8>> {
            Err(PlatformError::NotSupported("elevated helper pipe"))
        }

        pub fn read_frame_blocking(&mut self) -> Result<Vec<u8>> {
            Err(PlatformError::NotSupported("elevated helper pipe"))
        }

        pub fn is_alive(&self) -> bool {
            false
        }
    }
}

pub use imp::{NamedPipeClient, NamedPipeServer, PipeConnection};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_token_is_extracted_and_validated() {
        let token = "0123456789abcdef0123456789abcdef";
        let args = vec![
            "BinTierControl.exe".to_string(),
            format!("{HELPER_ARG_PREFIX}{token}"),
        ];
        assert_eq!(helper_token_from_args(args).as_deref(), Some(token));
        assert!(valid_helper_token(token));
        assert!(!valid_helper_token("short"));
        assert!(!valid_helper_token("../escape-0123456789"));
        assert!(pipe_name("short").is_err());
        assert!(helper_token_from_args(vec!["--other".to_string()]).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn named_pipe_roundtrips_framed_messages() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let token = format!("test-{}-{seq}-0123456789abcdef", std::process::id());
        let server = NamedPipeServer::bind(&token).expect("bind named pipe");
        let worker = std::thread::spawn(move || {
            let mut conn = server
                .accept(std::time::Duration::from_secs(5))
                .expect("accept pipe client");
            let request = conn
                .read_frame(std::time::Duration::from_secs(5))
                .expect("read request");
            assert!(conn.is_alive());
            conn.write_frame(b"pong").expect("write response");
            request
        });
        let mut client = NamedPipeClient::connect(&token, std::time::Duration::from_secs(5))
            .expect("connect named pipe");
        client.write_frame(b"ping").expect("write request");
        let response = client
            .read_frame(std::time::Duration::from_secs(5))
            .expect("read response");
        assert_eq!(response, b"pong");
        assert_eq!(worker.join().unwrap(), b"ping");
    }
}
