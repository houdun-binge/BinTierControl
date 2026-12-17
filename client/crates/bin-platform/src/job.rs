//! 进程生命周期绑定。
//!
//! Windows 用 Job Object + `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`：BinTierControl 被强杀
//! （任务管理器结束进程、崩溃）时，内核句柄随之关闭，`easytier-core` 子进程
//! 被系统一并终止 —— 否则会留下一堆看不见的 core 在后台占着 TUN 和端口。
//!
//! Linux 侧后续用 `PR_SET_PDEATHSIG`，本阶段为 no-op。

#[cfg(windows)]
pub use win::{is_pid_alive, terminate_pid, ProcessJob};

#[cfg(not(windows))]
pub use fallback::{is_pid_alive, terminate_pid, ProcessJob};

#[cfg(windows)]
mod win {
    use std::ffi::c_void;

    use crate::error::{PlatformError, Result};

    #[repr(C)]
    struct BasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    struct ExtendedLimitInformation {
        basic: BasicLimitInformation,
        io: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    #[allow(non_snake_case)]
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateJobObjectW(attributes: *mut c_void, name: *const u16) -> isize;
        fn SetInformationJobObject(
            job: isize,
            info_class: u32,
            info: *mut c_void,
            info_len: u32,
        ) -> i32;
        fn AssignProcessToJobObject(job: isize, process: isize) -> i32;
        fn OpenProcess(desired_access: u32, inherit: i32, process_id: u32) -> isize;
        fn GetExitCodeProcess(process: isize, exit_code: *mut u32) -> i32;
        fn TerminateProcess(process: isize, exit_code: u32) -> i32;
        fn CloseHandle(handle: isize) -> i32;
    }

    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: u32 = 9;
    const PROCESS_SET_QUOTA: u32 = 0x0100;
    const PROCESS_TERMINATE: u32 = 0x0001;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;

    /// 进程是否还活着（按 pid，可跨进程）。
    pub fn is_pid_alive(pid: u32) -> bool {
        if pid == 0 {
            return false;
        }
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process == 0 {
                return false;
            }
            let mut code: u32 = 0;
            let ok = GetExitCodeProcess(process, &mut code);
            CloseHandle(process);
            ok != 0 && code == STILL_ACTIVE
        }
    }

    /// 按 pid 强杀（跨进程 `stop` 兜底；本进程内有句柄时用 `LaunchedProcess::stop`）。
    pub fn terminate_pid(pid: u32) -> Result<()> {
        if pid == 0 {
            return Err(PlatformError::JobObject("terminate_pid: pid is 0".into()));
        }
        unsafe {
            let process = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if process == 0 {
                return Err(PlatformError::JobObject(format!(
                    "OpenProcess({pid}) failed: {}",
                    std::io::Error::last_os_error()
                )));
            }
            let ok = TerminateProcess(process, 1);
            let err = std::io::Error::last_os_error();
            CloseHandle(process);
            if ok == 0 {
                return Err(PlatformError::JobObject(format!(
                    "TerminateProcess({pid}) failed: {err}"
                )));
            }
            Ok(())
        }
    }

    pub struct ProcessJob {
        handle: isize,
    }

    impl ProcessJob {
        /// 创建一个「句柄关闭即杀进程」的 Job。
        pub fn create() -> Result<Self> {
            Self::create_with_limit(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)
        }

        /// 创建一个**不**随句柄关闭杀进程的 Job（分离式拉起）。
        ///
        /// 用于 CLI `instance start`：命令退出后内核继续跑。此时「不留孤儿」
        /// 不再靠 Job，而靠落盘的 pid + `instance stop` / 下次启动时的陈留检测。
        pub fn create_detached() -> Result<Self> {
            Self::create_with_limit(0)
        }

        fn create_with_limit(limit_flags: u32) -> Result<Self> {
            unsafe {
                let handle = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
                if handle == 0 {
                    return Err(PlatformError::JobObject(format!(
                        "CreateJobObject failed: {}",
                        std::io::Error::last_os_error()
                    )));
                }

                let mut info: ExtendedLimitInformation = std::mem::zeroed();
                info.basic.limit_flags = limit_flags;

                let size = std::mem::size_of::<ExtendedLimitInformation>() as u32;
                let ok = SetInformationJobObject(
                    handle,
                    JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
                    &mut info as *mut ExtendedLimitInformation as *mut c_void,
                    size,
                );
                if ok == 0 {
                    let err = std::io::Error::last_os_error();
                    CloseHandle(handle);
                    return Err(PlatformError::JobObject(format!(
                        "SetInformationJobObject failed: {err}"
                    )));
                }

                Ok(Self { handle })
            }
        }

        /// 把已启动的子进程挂进 Job。必须在子进程创建后、用户看到它之前完成。
        pub fn assign_pid(&self, pid: u32) -> Result<()> {
            unsafe {
                let process = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
                if process == 0 {
                    return Err(PlatformError::JobObject(format!(
                        "OpenProcess({pid}) failed: {}",
                        std::io::Error::last_os_error()
                    )));
                }
                let ok = AssignProcessToJobObject(self.handle, process);
                let err = std::io::Error::last_os_error();
                CloseHandle(process);
                if ok == 0 {
                    return Err(PlatformError::JobObject(format!(
                        "AssignProcessToJobObject failed: {err}"
                    )));
                }
                Ok(())
            }
        }

        /// 本平台是否提供原生保障。
        pub fn is_native(&self) -> bool {
            true
        }
    }

    impl Drop for ProcessJob {
        fn drop(&mut self) {
            if self.handle != 0 {
                unsafe {
                    CloseHandle(self.handle);
                }
                self.handle = 0;
            }
        }
    }
}

#[cfg(not(windows))]
mod fallback {
    use crate::error::Result;

    #[derive(Debug, Default)]
    pub struct ProcessJob;

    impl ProcessJob {
        pub fn create() -> Result<Self> {
            Ok(Self)
        }

        pub fn create_detached() -> Result<Self> {
            Ok(Self)
        }

        /// no-op：Linux 的 `PR_SET_PDEATHSIG` 在 Phase 2 接入。
        pub fn assign_pid(&self, _pid: u32) -> Result<()> {
            Ok(())
        }

        pub fn is_native(&self) -> bool {
            false
        }
    }

    pub fn is_pid_alive(_pid: u32) -> bool {
        false
    }

    pub fn terminate_pid(_pid: u32) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_and_drop_is_safe() {
        let job = ProcessJob::create().expect("job object should be creatable");
        let _ = job.is_native();
        drop(job);
    }
}
