// Take a look at the license at the top of the repository in the LICENSE file.

use crate::sys::ffi::{self, ProcfsInfo, ProcfsStatus};
use crate::{
    DiskUsage, Gid, Pid, Process, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, Signal, Uid,
};

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File};
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::time::{SystemTime, UNIX_EPOCH};

const NANOS_PER_SEC: u64 = 1_000_000_000;
const NANOS_PER_MILLISECOND: u64 = 1_000_000;

#[doc(hidden)]
impl From<u8> for ProcessStatus {
    fn from(state: u8) -> ProcessStatus {
        match i32::from(state) {
            libc::STATE_RUNNING | libc::STATE_READY => ProcessStatus::Run,
            libc::STATE_RECEIVE
            | libc::STATE_REPLY
            | libc::STATE_SEND
            | libc::STATE_CONDVAR
            | libc::STATE_MUTEX
            | libc::STATE_SEM
            | libc::STATE_NANOSLEEP
            | libc::STATE_JOIN
            | libc::STATE_SIGWAITINFO
            | libc::STATE_WAITPAGE => ProcessStatus::Sleep,
            libc::STATE_STOPPED => ProcessStatus::Stop,
            libc::STATE_DEAD => ProcessStatus::Zombie,
            state => ProcessStatus::Unknown(state as u32),
        }
    }
}

impl fmt::Display for ProcessStatus {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match *self {
            ProcessStatus::Idle => "Idle",
            ProcessStatus::Run => "Runnable",
            ProcessStatus::Sleep => "Sleeping",
            ProcessStatus::Stop => "Stopped",
            ProcessStatus::Zombie => "Zombie",
            ProcessStatus::Tracing => "Tracing",
            ProcessStatus::Dead => "Dead",
            ProcessStatus::Wakekill => "Wakekill",
            ProcessStatus::Waking => "Waking",
            ProcessStatus::Parked => "Parked",
            ProcessStatus::LockBlocked => "LockBlocked",
            ProcessStatus::UninterruptibleDiskSleep => "UninterruptibleDiskSleep",
            ProcessStatus::Suspended => "Suspended",
            ProcessStatus::Unknown(_) => "Unknown",
        })
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct QnxThreadStatus {
    tid: i32,
    state: u8,
}

pub(crate) struct ProcessInner {
    pub(crate) name: OsString,
    pub(crate) cmd: Vec<OsString>,
    pub(crate) exe: Option<PathBuf>,
    pub(crate) pid: Pid,
    pub(crate) parent: Option<Pid>,
    pub(crate) environ: Vec<OsString>,
    pub(crate) cwd: Option<PathBuf>,
    pub(crate) root: Option<PathBuf>,
    pub(crate) memory: u64,
    pub(crate) virtual_memory: u64,
    pub(crate) updated: bool,
    pub(crate) cpu_usage: f32,
    pub(crate) start_time: u64,
    pub(crate) run_time: u64,
    pub(crate) status: ProcessStatus,
    pub(crate) user_id: Uid,
    pub(crate) effective_user_id: Uid,
    pub(crate) group_id: Gid,
    pub(crate) effective_group_id: Gid,
    pub(crate) tasks: Option<HashSet<Pid>>,
    pub(crate) accumulated_cpu_time: u64,
    pub(crate) exists: bool,
    utime: u64,
    stime: u64,
    old_utime: u64,
    old_stime: u64,
    last_wall_time: u64,
    start_time_raw: u64,
}

impl ProcessInner {
    fn new(pid: Pid) -> Self {
        Self {
            name: OsString::new(),
            cmd: Vec::new(),
            exe: None,
            pid,
            parent: None,
            environ: Vec::new(),
            cwd: None,
            root: None,
            memory: 0,
            virtual_memory: 0,
            updated: true,
            cpu_usage: 0.,
            start_time: 0,
            run_time: 0,
            status: ProcessStatus::Unknown(0),
            user_id: Uid(0),
            effective_user_id: Uid(0),
            group_id: Gid(0),
            effective_group_id: Gid(0),
            tasks: None,
            accumulated_cpu_time: 0,
            exists: true,
            utime: 0,
            stime: 0,
            old_utime: 0,
            old_stime: 0,
            last_wall_time: 0,
            start_time_raw: 0,
        }
    }

    pub(crate) fn kill_with(&self, signal: Signal) -> Option<bool> {
        let c_signal = crate::sys::system::convert_signal(signal)?;
        unsafe { Some(libc::kill(self.pid.0, c_signal) == 0) }
    }

    pub(crate) fn name(&self) -> &OsStr {
        &self.name
    }

    pub(crate) fn cmd(&self) -> &[OsString] {
        &self.cmd
    }

    pub(crate) fn exe(&self) -> Option<&Path> {
        self.exe.as_deref()
    }

    pub(crate) fn pid(&self) -> Pid {
        self.pid
    }

    pub(crate) fn cgroup_limits(&self) -> Option<crate::CGroupLimits> {
        None
    }

    pub(crate) fn environ(&self) -> &[OsString] {
        &self.environ
    }

    pub(crate) fn cwd(&self) -> Option<&Path> {
        self.cwd.as_deref()
    }

    pub(crate) fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    pub(crate) fn memory(&self) -> u64 {
        self.memory
    }

    pub(crate) fn virtual_memory(&self) -> u64 {
        self.virtual_memory
    }

    pub(crate) fn parent(&self) -> Option<Pid> {
        self.parent
    }

    pub(crate) fn status(&self) -> ProcessStatus {
        self.status
    }

    pub(crate) fn start_time(&self) -> u64 {
        self.start_time
    }

    pub(crate) fn run_time(&self) -> u64 {
        self.run_time
    }

    pub(crate) fn cpu_usage(&self) -> f32 {
        self.cpu_usage
    }

    pub(crate) fn accumulated_cpu_time(&self) -> u64 {
        self.accumulated_cpu_time
    }

    pub(crate) fn disk_usage(&self) -> DiskUsage {
        DiskUsage {
            written_bytes: 0,
            total_written_bytes: 0,
            read_bytes: 0,
            total_read_bytes: 0,
        }
    }

    pub(crate) fn user_id(&self) -> Option<&Uid> {
        Some(&self.user_id)
    }

    pub(crate) fn effective_user_id(&self) -> Option<&Uid> {
        Some(&self.effective_user_id)
    }

    pub(crate) fn group_id(&self) -> Option<Gid> {
        Some(self.group_id)
    }

    pub(crate) fn effective_group_id(&self) -> Option<Gid> {
        Some(self.effective_group_id)
    }

    pub(crate) fn wait(&self) -> Option<ExitStatus> {
        match try_read_process_info(self.pid) {
            Ok((_, info)) => {
                if info.start_time != self.start_time_raw {
                    sysinfo_debug!("process {} was replaced before wait", self.pid);
                    return None;
                }
            }
            Err(ProcessInfoError::Open(error))
                if error.kind() == io::ErrorKind::PermissionDenied =>
            {
                // A parent can reap its child even when QNX denies debugging access to ctl.
            }
            Err(ProcessInfoError::Devctl(ret)) if ret == libc::EPERM || ret == libc::EACCES => {
                // A parent can reap its child even when QNX denies debugging access to ctl.
            }
            Err(_) => return None,
        }

        let mut status = 0;
        if unsafe { retry_eintr!(libc::waitpid(self.pid.0, &mut status, 0)) } == self.pid.0 {
            return Some(ExitStatus::from_raw(status));
        }

        // Only child processes provide an exit status through waitpid. For any other process,
        // wait until the observed process disappears but do not invent a successful exit status.
        wait_for_process_exit(self.pid, self.start_time_raw);
        None
    }

    pub(crate) fn session_id(&self) -> Option<Pid> {
        unsafe {
            let session_id = libc::getsid(self.pid.0);
            if session_id < 0 {
                None
            } else {
                Some(Pid(session_id))
            }
        }
    }

    pub(crate) fn switch_updated(&mut self) -> bool {
        std::mem::replace(&mut self.updated, false)
    }

    pub(crate) fn set_nonexistent(&mut self) {
        self.exists = false;
    }

    pub(crate) fn exists(&self) -> bool {
        self.exists
    }

    pub(crate) fn open_files(&self) -> Option<usize> {
        None
    }

    pub(crate) fn open_files_limit(&self) -> Option<usize> {
        None
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn gpu_usage(&self) -> Option<f32> {
        None
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn gpu_memory(&self) -> Option<u64> {
        None
    }
}

/// Refreshes QNX processes in `process_list`.
///
/// This function is intentionally owned by the process backend. `SystemInner` keeps the process
/// map and delegates all `/proc` process enumeration here.
pub(crate) fn refresh_processes(
    process_list: &mut HashMap<Pid, Process>,
    processes_to_update: ProcessesToUpdate<'_>,
    refresh_kind: ProcessRefreshKind,
) -> usize {
    let pids = match processes_to_update {
        ProcessesToUpdate::Some(&[]) => return 0,
        ProcessesToUpdate::Some(pids) => pids.to_vec(),
        ProcessesToUpdate::All => list_numeric_proc_entries(),
    };

    let now = unix_time_seconds();
    let wall_time = monotonic_time_ns();
    let page_size = page_size();
    let mut updated = 0;

    for pid in pids {
        if refresh_process(process_list, pid, refresh_kind, now, wall_time, page_size) {
            updated += 1;
        }
    }
    updated
}

fn list_numeric_proc_entries() -> Vec<Pid> {
    let Ok(entries) = fs::read_dir("/proc") else {
        sysinfo_debug!("failed to read /proc");
        return Vec::new();
    };

    entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().to_str()?.parse::<libc::pid_t>().ok())
        .filter(|pid| *pid >= 0)
        .map(Pid)
        .collect()
}

fn refresh_process(
    process_list: &mut HashMap<Pid, Process>,
    pid: Pid,
    refresh_kind: ProcessRefreshKind,
    now: u64,
    wall_time: u64,
    page_size: u64,
) -> bool {
    let Some((ctl, info)) = read_process_info(pid) else {
        return false;
    };
    if info.pid != pid.0 {
        return false;
    }

    if let Some(process) = process_list.get_mut(&pid)
        && process.inner.start_time_raw == info.start_time
    {
        update_process_inner(
            &mut process.inner,
            &ctl,
            &info,
            refresh_kind,
            now,
            wall_time,
            page_size,
        );
        return true;
    }

    let mut inner = ProcessInner::new(pid);
    update_process_inner(
        &mut inner,
        &ctl,
        &info,
        refresh_kind,
        now,
        wall_time,
        page_size,
    );
    process_list.insert(pid, Process { inner });
    true
}

fn update_process_inner(
    process: &mut ProcessInner,
    ctl: &File,
    info: &ProcfsInfo,
    refresh_kind: ProcessRefreshKind,
    now: u64,
    wall_time: u64,
    page_size: u64,
) {
    process.updated = true;
    process.exists = true;
    process.parent = if info.parent > 0 {
        Some(Pid(info.parent))
    } else {
        None
    };
    process.start_time_raw = info.start_time;
    process.start_time = info.start_time / NANOS_PER_SEC;
    process.run_time = now.saturating_sub(process.start_time);
    process.user_id = Uid(info.uid);
    process.effective_user_id = Uid(info.euid);
    process.group_id = Gid(info.gid);
    process.effective_group_id = Gid(info.egid);

    if refresh_kind.cpu() {
        update_cpu_usage(process, info, wall_time);
    }

    let thread_count = if refresh_kind.tasks() {
        info.num_threads
    } else {
        1
    };
    let threads = read_threads(ctl, thread_count);
    process.status = threads
        .first()
        .map(|thread| ProcessStatus::from(thread.state))
        .unwrap_or(ProcessStatus::Unknown(0));
    if refresh_kind.tasks() {
        if threads.is_empty() {
            process.tasks = None;
        } else {
            process.tasks = Some(threads.iter().map(|thread| Pid(thread.tid)).collect());
        }
    }
    if refresh_kind.memory() {
        let (memory, virtual_memory) = read_memory(process.pid, page_size);
        process.memory = memory;
        process.virtual_memory = virtual_memory;
    }

    let exe_updated = refresh_kind.exe().needs_update(|| process.exe.is_none());
    if exe_updated {
        process.exe = read_exe(process.pid);
    }
    let cmd_updated = refresh_kind.cmd().needs_update(|| process.cmd.is_empty());
    if cmd_updated {
        process.cmd = read_cmdline(process.pid);
    }
    if process.name.is_empty() || exe_updated {
        let exe_for_name = process.exe.clone().or_else(|| read_exe(process.pid));
        process.name = process_name(exe_for_name.as_deref(), &process.cmd);
    }
}

enum ProcessInfoError {
    Open(io::Error),
    Devctl(i32),
}

fn read_process_info(pid: Pid) -> Option<(File, ProcfsInfo)> {
    try_read_process_info(pid).ok()
}

fn try_read_process_info(pid: Pid) -> Result<(File, ProcfsInfo), ProcessInfoError> {
    let path = format!("/proc/{pid}/ctl");
    let ctl = loop {
        match File::open(&path) {
            Ok(ctl) => break ctl,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(ProcessInfoError::Open(error)),
        }
    };
    loop {
        let mut info = MaybeUninit::<ProcfsInfo>::uninit();
        let ret = unsafe {
            ffi::devctl(
                ctl.as_raw_fd(),
                ffi::DCMD_PROC_INFO,
                info.as_mut_ptr().cast(),
                std::mem::size_of::<ProcfsInfo>() as _,
                std::ptr::null_mut(),
            )
        };
        if ret == 0 {
            return unsafe { Ok((ctl, info.assume_init())) };
        }
        if ret != libc::EINTR {
            sysinfo_debug!("DCMD_PROC_INFO failed for process {pid}: {ret}");
            return Err(ProcessInfoError::Devctl(ret));
        }
    }
}

fn wait_for_process_exit(pid: Pid, start_time_raw: u64) {
    let duration = std::time::Duration::from_millis(10);
    loop {
        match try_read_process_info(pid) {
            Ok((_, info)) if info.start_time == start_time_raw => std::thread::sleep(duration),
            Ok(_) => return,
            Err(ProcessInfoError::Open(error))
                if error.kind() == io::ErrorKind::PermissionDenied =>
            {
                if !Path::new(&format!("/proc/{pid}")).exists() {
                    return;
                }
                std::thread::sleep(duration);
            }
            Err(ProcessInfoError::Devctl(ret)) if ret == libc::EPERM || ret == libc::EACCES => {
                if !Path::new(&format!("/proc/{pid}")).exists() {
                    return;
                }
                std::thread::sleep(duration);
            }
            Err(_) => return,
        }
    }
}

fn read_thread_status(ctl: &File, tid: i32) -> Option<ProcfsStatus> {
    loop {
        let mut status = ProcfsStatus::new(tid);
        let ret = unsafe {
            ffi::devctl(
                ctl.as_raw_fd(),
                ffi::DCMD_PROC_TIDSTATUS,
                (&mut status as *mut ProcfsStatus).cast(),
                std::mem::size_of::<ProcfsStatus>() as _,
                std::ptr::null_mut(),
            )
        };
        if ret == 0 {
            return Some(status);
        }
        if ret != libc::EINTR {
            return None;
        }
    }
}

fn read_threads(ctl: &File, num_threads: u32) -> Vec<QnxThreadStatus> {
    let mut threads = Vec::with_capacity(num_threads.max(1) as usize);
    let mut next_tid = 1;

    while threads.len() < num_threads.max(1) as usize {
        let Some(status) = read_thread_status(ctl, next_tid) else {
            break;
        };
        let tid = status.tid();
        if tid < next_tid {
            break;
        }
        threads.push(QnxThreadStatus {
            tid,
            state: status.state(),
        });
        if tid == i32::MAX {
            break;
        }
        next_tid = tid.saturating_add(1);
    }
    threads
}

fn update_cpu_usage(process: &mut ProcessInner, info: &ProcfsInfo, wall_time: u64) {
    process.old_utime = process.utime;
    process.old_stime = process.stime;
    process.utime = info.utime;
    process.stime = info.stime;
    process.accumulated_cpu_time = info.utime.saturating_add(info.stime) / NANOS_PER_MILLISECOND;

    if process.last_wall_time != 0 {
        let process_delta = process
            .utime
            .saturating_add(process.stime)
            .saturating_sub(process.old_utime.saturating_add(process.old_stime));
        let wall_delta = wall_time.saturating_sub(process.last_wall_time);
        if wall_delta != 0 {
            process.cpu_usage = (process_delta as f32 / wall_delta as f32) * 100.;
        }
    }
    process.last_wall_time = wall_time;
}

fn read_exe(pid: Pid) -> Option<PathBuf> {
    let exefile = format!("/proc/{pid}/exefile");
    let metadata = fs::symlink_metadata(&exefile).ok()?;
    if metadata.file_type().is_symlink() {
        return fs::read_link(exefile).ok();
    }

    let bytes = fs::read(exefile).ok()?;
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    if end == 0 {
        None
    } else {
        Some(PathBuf::from(OsString::from_vec(bytes[..end].to_vec())))
    }
}

fn read_cmdline(pid: Pid) -> Vec<OsString> {
    let Ok(bytes) = fs::read(format!("/proc/{pid}/cmdline")) else {
        return Vec::new();
    };
    parse_cmdline(&bytes)
}

fn parse_cmdline(bytes: &[u8]) -> Vec<OsString> {
    let mut parts: Vec<_> = bytes.split(|byte| *byte == 0).collect();
    if parts.last().is_some_and(|part| part.is_empty()) {
        parts.pop();
    }
    parts
        .into_iter()
        .map(|part| OsString::from_vec(part.to_vec()))
        .collect()
}

fn process_name(exe: Option<&Path>, cmd: &[OsString]) -> OsString {
    let candidates = exe.into_iter().chain(cmd.first().map(Path::new));
    for candidate in candidates {
        if let Some(name) = candidate.file_name()
            && !name.is_empty()
        {
            return name.to_os_string();
        }
    }
    OsString::new()
}

fn read_memory(pid: Pid, page_size: u64) -> (u64, u64) {
    let Ok(vmstat) = fs::read_to_string(format!("/proc/{pid}/vmstat")) else {
        return (0, 0);
    };
    let mut rss_pages = 0;
    let mut map_size_pages = 0;

    for line in vmstat.lines() {
        if let Some(value) = line.strip_prefix("as_stats.rss=") {
            rss_pages = parse_vmstat_value(value).unwrap_or(0);
        } else if let Some(value) = line.strip_prefix("as_stats.map_size=") {
            map_size_pages = parse_vmstat_value(value).unwrap_or(0);
        }
    }

    (
        rss_pages.saturating_mul(page_size),
        map_size_pages.saturating_mul(page_size),
    )
}

fn parse_vmstat_value(value: &str) -> Option<u64> {
    let value = value.split_whitespace().next()?;
    if let Some(hex) = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
    {
        u64::from_str_radix(hex, 16).ok()
    } else {
        value.parse().ok()
    }
}

fn unix_time_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn monotonic_time_ns() -> u64 {
    unsafe {
        let mut time = MaybeUninit::<libc::timespec>::uninit();
        if libc::clock_gettime(libc::CLOCK_MONOTONIC, time.as_mut_ptr()) != 0 {
            return 0;
        }
        let time = time.assume_init();
        (time.tv_sec as u64)
            .saturating_mul(NANOS_PER_SEC)
            .saturating_add(time.tv_nsec as u64)
    }
}

fn page_size() -> u64 {
    unsafe { libc::sysconf(libc::_SC_PAGESIZE).max(1) as u64 }
}

#[cfg(test)]
mod tests {
    use super::parse_cmdline;

    #[test]
    fn cmdline_removes_only_the_final_nul() {
        assert_eq!(parse_cmdline(b"sleep\x0030\x00"), ["sleep", "30"]);
    }

    #[test]
    fn cmdline_preserves_empty_arguments() {
        assert_eq!(parse_cmdline(b"a\0\0b\0"), ["a", "", "b"]);
        assert_eq!(parse_cmdline(b"a\0\0"), ["a", ""]);
    }

    #[test]
    fn cmdline_handles_missing_final_nul_and_empty_input() {
        assert_eq!(parse_cmdline(b"sleep"), ["sleep"]);
        assert!(parse_cmdline(b"").is_empty());
    }
}
