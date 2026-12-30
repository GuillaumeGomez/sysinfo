// Take a look at the license at the top of the repository in the LICENSE file.

use std::ffi::{OsStr, OsString};
use std::mem::{self, MaybeUninit};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::time::Instant;

use libc::{c_int, c_void, kill};

use crate::{
    DiskUsage, Gid, MINIMUM_CPU_UPDATE_INTERVAL, Pid, Process, ProcessRefreshKind, ProcessStatus,
    Signal, Uid,
};

use crate::sys::inner::ffi;
use crate::sys::process::ThreadStatus;
use crate::sys::system::Wrap;
use crate::unix::libc_errno;
use crate::unix::utils::cstr_to_rust_with_size;

struct ProcessCpuSample {
    total_ticks: u64,
    sampled_at: Instant,
}

#[derive(Default)]
struct ProcessCpuUsage {
    baseline: Option<ProcessCpuSample>,
    percentage: f32,
    accumulated_cpu_time: u64,
}

impl ProcessCpuUsage {
    fn update(&mut self, sample: Option<ProcessCpuSample>, timebase_to_ms: f64) {
        let Some(sample) = sample else {
            self.percentage = 0.;
            return;
        };

        self.accumulated_cpu_time = (sample.total_ticks as f64 * timebase_to_ms) as u64;
        if let Some(previous) = &self.baseline {
            let elapsed = sample.sampled_at.duration_since(previous.sampled_at);
            if elapsed < MINIMUM_CPU_UPDATE_INTERVAL {
                return;
            }

            let cpu_time_ms =
                sample.total_ticks.saturating_sub(previous.total_ticks) as f64 * timebase_to_ms;
            let elapsed_ms = elapsed.as_secs_f64() * 1_000.;
            self.percentage = (cpu_time_ms / elapsed_ms * 100.) as f32;
        }
        self.baseline = Some(sample);
    }
}

pub(crate) struct ProcessInner {
    pub(crate) name: OsString,
    pub(crate) cmd: Vec<OsString>,
    pub(crate) exe: Option<PathBuf>,
    pid: Pid,
    parent: Option<Pid>,
    pub(crate) environ: Vec<OsString>,
    cwd: Option<PathBuf>,
    pub(crate) root: Option<PathBuf>,
    pub(crate) memory: u64,
    pub(crate) virtual_memory: u64,
    cpu_usage: ProcessCpuUsage,
    start_time: u64,
    run_time: u64,
    pub(crate) updated: bool,
    user_id: Option<Uid>,
    effective_user_id: Option<Uid>,
    group_id: Option<Gid>,
    effective_group_id: Option<Gid>,
    pub(crate) process_status: ProcessStatus,
    /// Status of process (running, stopped, waiting, etc). `None` means `sysinfo` doesn't have
    /// enough rights to get this information.
    ///
    /// This is very likely this one that you want instead of `process_status`.
    pub(crate) status: Option<ThreadStatus>,
    pub(crate) old_read_bytes: u64,
    pub(crate) old_written_bytes: u64,
    pub(crate) read_bytes: u64,
    pub(crate) written_bytes: u64,
    exists: bool,
    #[cfg(feature = "gpu")]
    pub(crate) gpu_usage: Option<f32>,
    #[cfg(feature = "gpu")]
    pub(crate) gpu_time: u64,
    #[cfg(feature = "gpu")]
    pub(crate) gpu_instant: Option<std::time::Instant>,
}

impl ProcessInner {
    pub(crate) fn cgroup_limits(&self) -> Option<crate::CGroupLimits> {
        None
    }

    pub(crate) fn new_empty(pid: Pid) -> Self {
        Self {
            name: OsString::new(),
            pid,
            parent: None,
            cmd: Vec::new(),
            environ: Vec::new(),
            exe: None,
            cwd: None,
            root: None,
            memory: 0,
            virtual_memory: 0,
            cpu_usage: ProcessCpuUsage::default(),
            updated: true,
            start_time: 0,
            run_time: 0,
            user_id: None,
            effective_user_id: None,
            group_id: None,
            effective_group_id: None,
            process_status: ProcessStatus::Unknown(0),
            status: None,
            old_read_bytes: 0,
            old_written_bytes: 0,
            read_bytes: 0,
            written_bytes: 0,
            exists: true,
            #[cfg(feature = "gpu")]
            gpu_usage: None,
            #[cfg(feature = "gpu")]
            gpu_time: 0,
            #[cfg(feature = "gpu")]
            gpu_instant: None,
        }
    }

    pub(crate) fn new(pid: Pid, parent: Option<Pid>, start_time: u64, run_time: u64) -> Self {
        Self {
            name: OsString::new(),
            pid,
            parent,
            cmd: Vec::new(),
            environ: Vec::new(),
            exe: None,
            cwd: None,
            root: None,
            memory: 0,
            virtual_memory: 0,
            cpu_usage: ProcessCpuUsage::default(),
            updated: true,
            start_time,
            run_time,
            user_id: None,
            effective_user_id: None,
            group_id: None,
            effective_group_id: None,
            process_status: ProcessStatus::Unknown(0),
            status: None,
            old_read_bytes: 0,
            old_written_bytes: 0,
            read_bytes: 0,
            written_bytes: 0,
            exists: true,
            #[cfg(feature = "gpu")]
            gpu_usage: None,
            #[cfg(feature = "gpu")]
            gpu_time: 0,
            #[cfg(feature = "gpu")]
            gpu_instant: None,
        }
    }

    pub(crate) fn kill_with(&self, signal: Signal) -> Option<bool> {
        let c_signal = crate::sys::system::convert_signal(signal)?;
        unsafe { Some(kill(self.pid.0, c_signal) == 0) }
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
        // If the status is `Run`, then it's very likely wrong so we instead
        // return a `ProcessStatus` converted from the `ThreadStatus`.
        if self.process_status == ProcessStatus::Run
            && let Some(thread_status) = self.status
        {
            return ProcessStatus::from(thread_status);
        }
        self.process_status
    }

    pub(crate) fn start_time(&self) -> u64 {
        self.start_time
    }

    pub(crate) fn run_time(&self) -> u64 {
        self.run_time
    }

    pub(crate) fn cpu_usage(&self) -> f32 {
        self.cpu_usage.percentage
    }

    pub(crate) fn accumulated_cpu_time(&self) -> u64 {
        self.cpu_usage.accumulated_cpu_time
    }

    fn refresh_task_info(&mut self, refresh_kind: ProcessRefreshKind, timebase_to_ms: f64) {
        if !refresh_kind.cpu() && !refresh_kind.memory() {
            return;
        }

        let task_info = get_task_info(self.pid);
        if refresh_kind.cpu() {
            let sample = task_info.as_ref().map(|info| ProcessCpuSample {
                total_ticks: info.pti_total_user.saturating_add(info.pti_total_system),
                sampled_at: Instant::now(),
            });
            self.cpu_usage.update(sample, timebase_to_ms);
        }
        if refresh_kind.memory() {
            self.memory = task_info.as_ref().map_or(0, |info| info.pti_resident_size);
            self.virtual_memory = task_info.as_ref().map_or(0, |info| info.pti_virtual_size);
        }
    }

    pub(crate) fn disk_usage(&self) -> DiskUsage {
        DiskUsage {
            read_bytes: self.read_bytes.saturating_sub(self.old_read_bytes),
            total_read_bytes: self.read_bytes,
            written_bytes: self.written_bytes.saturating_sub(self.old_written_bytes),
            total_written_bytes: self.written_bytes,
        }
    }

    pub(crate) fn user_id(&self) -> Option<&Uid> {
        self.user_id.as_ref()
    }

    pub(crate) fn effective_user_id(&self) -> Option<&Uid> {
        self.effective_user_id.as_ref()
    }

    pub(crate) fn group_id(&self) -> Option<Gid> {
        self.group_id
    }

    pub(crate) fn effective_group_id(&self) -> Option<Gid> {
        self.effective_group_id
    }

    pub(crate) fn wait(&self) -> Option<ExitStatus> {
        crate::unix::utils::wait_process(self.pid)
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
        let buffer_size_bytes = unsafe {
            libc::proc_pidinfo(
                self.pid.0,
                libc::PROC_PIDLISTFDS,
                0,
                std::ptr::null_mut(),
                0,
            )
        };

        if buffer_size_bytes < 0 {
            sysinfo_debug!("proc_pidinfo failed");
            return None;
        }

        let mut buffer = vec![0u8; buffer_size_bytes as usize];

        let buffer_filled_bytes = unsafe {
            libc::proc_pidinfo(
                self.pid.0,
                libc::PROC_PIDLISTFDS,
                0,
                buffer.as_mut_ptr() as *mut std::ffi::c_void,
                buffer_size_bytes,
            )
        };

        if buffer_filled_bytes < 0 {
            sysinfo_debug!("proc_pidinfo failed");
            return None;
        }

        Some(buffer_filled_bytes as usize / size_of::<libc::proc_fdinfo>())
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn gpu_usage(&self) -> Option<f32> {
        self.gpu_usage
    }

    #[cfg(feature = "gpu")]
    pub fn gpu_memory(&self) -> Option<u64> {
        // Not supported on macOS.
        None
    }
}

#[cfg(feature = "gpu")]
impl ProcessInner {
    pub(crate) fn compute_gpu_usage(&mut self, new_gpu_time: u64, new_instant: std::time::Instant) {
        let old_gpu_time = std::mem::replace(&mut self.gpu_time, new_gpu_time);
        if let Some(instant) = self.gpu_instant {
            let diff = self.gpu_time.saturating_sub(old_gpu_time) as f64;
            let time_diff = new_instant.duration_since(instant).as_nanos();
            if time_diff != 0 {
                self.gpu_usage = Some((diff as f64 / time_diff as f64) as f32 * 100.);
            } else {
                self.gpu_usage = Some(0.);
            }
        }
        self.gpu_instant = Some(new_instant);
    }
}

fn get_task_info(pid: Pid) -> Option<libc::proc_taskinfo> {
    let mut task_info = MaybeUninit::<libc::proc_taskinfo>::uninit();
    let size = mem::size_of::<libc::proc_taskinfo>() as c_int;
    unsafe {
        let read = libc::proc_pidinfo(
            pid.0,
            libc::PROC_PIDTASKINFO,
            0,
            task_info.as_mut_ptr().cast(),
            size,
        );
        if read == size {
            Some(task_info.assume_init())
        } else {
            None
        }
    }
}

#[inline]
fn check_if_pid_is_alive(pid: Pid, check_if_alive: bool) -> bool {
    // In case we are iterating all pids we got from `proc_listallpids`, then
    // there is no point checking if the process is alive since it was returned
    // from this function.
    if !check_if_alive {
        return true;
    }
    unsafe {
        if kill(pid.0, 0) == 0 {
            return true;
        }
        // `kill` failed but it might not be because the process is dead.
        let errno = crate::unix::libc_errno();
        // If errno is equal to ESCHR, it means the process is dead.
        !errno.is_null() && *errno != libc::ESRCH
    }
}

fn get_kinfo_proc(pid: Pid) -> Option<ffi::kinfo_proc> {
    unsafe {
        let mut mib = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_PID, pid.0];
        let mut info = MaybeUninit::<ffi::kinfo_proc>::uninit();
        let mut size = size_of::<ffi::kinfo_proc>();

        let ret = libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as _,
            info.as_mut_ptr() as _,
            &mut size,
            std::ptr::null_mut(),
            0,
        );

        if ret == 0 && size == size_of::<ffi::kinfo_proc>() {
            Some(info.assume_init())
        } else {
            None
        }
    }
}

fn get_parent(info: &ffi::kinfo_proc) -> Option<Pid> {
    match info.kp_eproc.e_ppid {
        0 => None,
        p => Some(Pid(p)),
    }
}

unsafe fn create_new_process(
    pid: Pid,
    now: u64,
    refresh_kind: ProcessRefreshKind,
    info: Option<ffi::kinfo_proc>,
    timebase_to_ms: f64,
) -> Result<Option<Process>, ()> {
    let info = match info {
        Some(info) => info,
        None => {
            let mut p = ProcessInner::new_empty(pid);
            unsafe {
                if get_exe_and_name_backup(&mut p, refresh_kind, false) {
                    get_cwd_root(&mut p, refresh_kind);
                    return Ok(Some(Process { inner: p }));
                }
                // If we can't even have the name, no point in keeping it.
                return Err(());
            }
        }
    };

    let parent = get_parent(&info);

    let start_time = unsafe { info.kp_proc.p_un.__p_starttime.tv_sec as u64 };
    let run_time = now.saturating_sub(start_time);

    let mut p = ProcessInner::new(pid, parent, start_time, run_time);
    unsafe {
        if !get_process_infos(&mut p, refresh_kind)
            && !get_exe_and_name_backup(&mut p, refresh_kind, false)
        {
            // If we can't even have the name, no point in keeping it.
            return Err(());
        }
        get_cwd_root(&mut p, refresh_kind);

        p.refresh_task_info(refresh_kind, timebase_to_ms);

        p.parent = get_parent(&info);
        p.user_id = Some(Uid(info.kp_eproc.e_pcred.p_ruid));
        p.effective_user_id = Some(Uid(info.kp_eproc.e_ucred.cr_uid));
        p.group_id = Some(Gid(info.kp_eproc.e_pcred.p_rgid));
        p.effective_group_id = Some(Gid(info.kp_eproc.e_ucred.cr_groups[0]));
        p.process_status = ProcessStatus::from(info.kp_proc.p_stat as u32);

        p.status = get_thread_status(pid);

        if refresh_kind.disk_usage() {
            update_proc_disk_activity(&mut p);
        }
        Ok(Some(Process { inner: p }))
    }
}

/// Less efficient way to retrieve `exe` and `name`.
unsafe fn get_exe_and_name_backup(
    process: &mut ProcessInner,
    refresh_kind: ProcessRefreshKind,
    force_check: bool,
) -> bool {
    let exe_needs_update = refresh_kind.exe().needs_update(|| process.exe.is_none());
    if !process.name.is_empty() && !exe_needs_update && !force_check {
        return true;
    }
    let mut buffer: Vec<u8> = Vec::with_capacity(libc::PROC_PIDPATHINFO_MAXSIZE as _);
    unsafe {
        match libc::proc_pidpath(
            process.pid.0,
            buffer.as_mut_ptr() as *mut _,
            libc::PROC_PIDPATHINFO_MAXSIZE as _,
        ) {
            x if x > 0 => {
                buffer.set_len(x as _);
                let tmp = OsString::from_vec(buffer);
                let exe = PathBuf::from(tmp);
                if process.name.is_empty() {
                    exe.file_name()
                        .unwrap_or_default()
                        .clone_into(&mut process.name);
                }
                if exe_needs_update {
                    process.exe = Some(exe);
                }
                true
            }
            _ => false,
        }
    }
}

unsafe fn convert_node_path_info(node: &libc::vnode_info_path) -> Option<PathBuf> {
    if node.vip_vi.vi_stat.vst_dev == 0 {
        return None;
    }
    cstr_to_rust_with_size(
        node.vip_path.as_ptr() as _,
        Some(mem::size_of_val(&node.vip_path)),
    )
    .map(PathBuf::from)
}

unsafe fn get_cwd_root(process: &mut ProcessInner, refresh_kind: ProcessRefreshKind) {
    let cwd_needs_update = refresh_kind.cwd().needs_update(|| process.cwd.is_none());
    let root_needs_update = refresh_kind.root().needs_update(|| process.root.is_none());
    if !cwd_needs_update && !root_needs_update {
        return;
    }
    unsafe {
        let mut vnodepathinfo = mem::zeroed::<libc::proc_vnodepathinfo>();
        let result = libc::proc_pidinfo(
            process.pid.0,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            &mut vnodepathinfo as *mut _ as *mut _,
            mem::size_of::<libc::proc_vnodepathinfo>() as _,
        );
        if result < 1 {
            sysinfo_debug!("Failed to retrieve cwd and root for {}", process.pid.0);
            return;
        }
        if cwd_needs_update {
            process.cwd = convert_node_path_info(&vnodepathinfo.pvi_cdir);
        }
        if root_needs_update {
            process.root = convert_node_path_info(&vnodepathinfo.pvi_rdir);
        }
    }
}

unsafe fn get_process_infos(process: &mut ProcessInner, refresh_kind: ProcessRefreshKind) -> bool {
    /*
     * /---------------\ 0x00000000
     * | ::::::::::::: |
     * |---------------| <-- Beginning of data returned by sysctl() is here.
     * | argc          |
     * |---------------|
     * | exec_path     |
     * |---------------|
     * | 0 (padding)   | <-- Padding to 8-byte alignment
     * |               |     padding.len() = (8 - (exec_path.len() % 8)) % 8
     * |---------------|
     * | arg[0]        |
     * |---------------|
     * | 0             |
     * |---------------|
     * | arg[n]        |
     * |---------------|
     * | 0             |
     * |---------------| <-- No extra padding
     * | env[0]        |
     * |---------------|
     * | 0             |
     * |---------------|
     * | env[n]        |
     * |---------------|
     * | 0 (padding)   | <-- Padding to 8-byte alignment
     * |               |     padding.len() = (8 - ((argv_bytes.len() + env_bytes.len()) % 8)) % 8
     * |               |     (argv_bytes and env_bytes include terminating NULL)
     * |---------------|
     * | apple_str[0]  | <-- Apple string (https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/kern/kern_exec.c#L6376)
     * |---------------|
     * | ::::::::::::: |
     * |---------------| <-- Top of stack.
     * :               :
     * :               :
     * \---------------/ 0xffffffff
     */
    let mut mib: [libc::c_int; 3] = [libc::CTL_KERN, libc::KERN_PROCARGS2, process.pid.0 as _];
    let mut arg_max = 0;
    unsafe {
        // First we retrieve the size we will need for our data (in `arg_max`).
        if libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as _,
            std::ptr::null_mut(),
            &mut arg_max,
            std::ptr::null_mut(),
            0,
        ) == -1
        {
            sysinfo_debug!(
                "couldn't get arguments and environment size for PID {}",
                process.pid.0
            );
            return false; // not enough rights I assume?
        }

        let mut proc_args: Vec<u8> = Vec::with_capacity(arg_max as _);
        if libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as _,
            proc_args.as_mut_slice().as_mut_ptr() as *mut _,
            &mut arg_max,
            std::ptr::null_mut(),
            0,
        ) == -1
        {
            sysinfo_debug!(
                "couldn't get arguments and environment for PID {}",
                process.pid.0
            );
            return false; // What changed since the previous call? Dark magic!
        }

        proc_args.set_len(arg_max);

        if proc_args.is_empty() {
            return false;
        }

        parse_process_info(process, refresh_kind, &proc_args)
    }
}

fn parse_process_info(
    process: &mut ProcessInner,
    refresh_kind: ProcessRefreshKind,
    proc_args: &[u8],
) -> bool {
    // We copy the number of arguments (`argc`) to `n_args`.
    let mut n_args: c_int = 0;

    assert!(proc_args.len() >= mem::size_of::<c_int>());
    unsafe {
        libc::memcpy(
            &mut n_args as *mut _ as *mut _,
            proc_args.as_ptr() as *const _,
            mem::size_of::<c_int>(),
        );
    }

    // We skip `argc`.
    let proc_args = &proc_args[mem::size_of::<c_int>()..];

    let (exe, proc_args) = get_exe(proc_args);
    if process.name.is_empty() {
        exe.file_name()
            .unwrap_or_default()
            .clone_into(&mut process.name);
    }

    if refresh_kind.exe().needs_update(|| process.exe.is_none()) {
        process.exe = Some(exe.to_owned());
    }

    let environ_needs_update = refresh_kind
        .environ()
        .needs_update(|| process.environ.is_empty());
    let cmd_needs_update = refresh_kind.cmd().needs_update(|| process.cmd.is_empty());
    if !environ_needs_update && !cmd_needs_update {
        // Nothing else to be done!
        return true;
    }
    let proc_args = get_arguments(&mut process.cmd, proc_args, n_args, cmd_needs_update);
    if environ_needs_update {
        get_environ(&mut process.environ, proc_args);
    }
    true
}

fn get_exe(data: &[u8]) -> (&Path, &[u8]) {
    let pos = data.iter().position(|c| *c == 0).unwrap_or(data.len());
    let (exe, proc_args) = data.split_at(pos);
    (Path::new(OsStr::from_bytes(exe)), proc_args)
}

fn get_arguments<'a>(
    cmd: &mut Vec<OsString>,
    mut data: &'a [u8],
    mut n_args: c_int,
    refresh_cmd: bool,
) -> &'a [u8] {
    if refresh_cmd {
        cmd.clear();
    }

    if n_args < 1 {
        return data;
    }
    while data.first() == Some(&0) {
        data = &data[1..];
    }

    while n_args > 0 && !data.is_empty() {
        let pos = data.iter().position(|c| *c == 0).unwrap_or(data.len());
        if refresh_cmd {
            cmd.push(OsStr::from_bytes(&data[..pos]).to_os_string());
        }
        data = &data[pos..];

        // Each argument ends with exactly one '\0'
        if data.first() == Some(&0) {
            data = &data[1..];
        }
        n_args -= 1;
    }
    data
}

fn get_environ(environ: &mut Vec<OsString>, mut data: &[u8]) {
    environ.clear();

    // An empty string as an environment variable is technically possible even if it's very rare
    // (because `exec` doesn't check). If we return instead of skipping, we may lose other
    // environment variables.
    while data.first() == Some(&0) {
        data = &data[1..];
    }

    while !data.is_empty() {
        let pos = data.iter().position(|c| *c == 0).unwrap_or(data.len());
        let env = &data[..pos];

        if is_apple_string(env) {
            return;
        }

        environ.push(OsStr::from_bytes(env).to_os_string());
        data = &data[pos..];

        // Don't return when there are consecutive '\0' because empty string as an environment
        // variable is possible.
        while data.first() == Some(&0) {
            data = &data[1..];
        }
    }
}

// https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/kern/kern_exec.c#L6376
fn is_apple_string(data: &[u8]) -> bool {
    let key = data.split(|&c| c == b'=').next().unwrap_or(data);

    matches!(
        key,
        b"pfz"
            | b"stack_guard"
            | b"malloc_entropy"
            | b"ptr_munge"
            | b"main_stack"
            | b"executable_file"
            | b"dyld_file"
            | b"executable_cdhash"
            | b"executable_boothash"
            | b"dyld_flags"
            | b"subsystem_root_path"
            | b"ptrauth_disabled"
            | b"arm64e_abi"
            | b"th_port"
            | b"vm_force_4k_pages"
            | b"security_config"
            | b"HardenedRuntime"
    )
}

pub(crate) fn update_process(
    wrap: &Wrap,
    pid: Pid,
    now: u64,
    refresh_kind: ProcessRefreshKind,
    check_if_alive: bool,
    timebase_to_ms: f64,
) -> Result<Option<Process>, ()> {
    unsafe {
        if let Some(ref mut p) = (*wrap.0.get()).get_mut(&pid) {
            let p: &mut ProcessInner = &mut p.inner;

            let mut extra_checked = false;

            if let Some(info) = get_kinfo_proc(pid) {
                if info.kp_proc.p_un.__p_starttime.tv_sec as u64 != p.start_time {
                    // We don't want it to be removed, just replaced.
                    p.updated = true;
                    // To ensure the name and exe path will be updated.
                    p.name.clear();
                    p.exe = None;
                    // The owner of this PID changed.
                    return create_new_process(pid, now, refresh_kind, Some(info), timebase_to_ms);
                }

                p.parent = get_parent(&info);
                p.user_id = Some(Uid(info.kp_eproc.e_pcred.p_ruid));
                p.effective_user_id = Some(Uid(info.kp_eproc.e_ucred.cr_uid));
                p.group_id = Some(Gid(info.kp_eproc.e_pcred.p_rgid));
                p.effective_group_id = Some(Gid(info.kp_eproc.e_ucred.cr_groups[0]));
                p.process_status = ProcessStatus::from(info.kp_proc.p_stat as u32);
            } else {
                // Weird that we can't get this information. Sometimes, mac can list PIDs that do
                // not exist anymore. So let's ensure that the process is actually still alive.
                if !get_exe_and_name_backup(p, refresh_kind, true) {
                    // So it's not actually alive, then let's un-update it so it will be removed.
                    p.updated = false;
                    return Ok(None);
                }
                extra_checked = true;
            }

            if !get_process_infos(p, refresh_kind) && !extra_checked {
                get_exe_and_name_backup(p, refresh_kind, false);
            }
            get_cwd_root(p, refresh_kind);

            if refresh_kind.disk_usage() {
                update_proc_disk_activity(p);
            }

            let thread_status = get_thread_status(pid);
            if thread_status.is_none() && !check_if_pid_is_alive(pid, check_if_alive) {
                // The process is probably dead.
                return Err(());
            }

            p.status = thread_status;
            p.run_time = now.saturating_sub(p.start_time);

            p.refresh_task_info(refresh_kind, timebase_to_ms);
            p.updated = true;
            Ok(None)
        } else {
            create_new_process(pid, now, refresh_kind, get_kinfo_proc(pid), timebase_to_ms)
        }
    }
}

fn get_thread_status(pid: Pid) -> Option<ThreadStatus> {
    unsafe {
        let mut handles = vec![0u64; 64]; // It seems that PROC_PIDLISTTHREADS doesn't have zero-size query.
        loop {
            retry_eintr!(@reset_errno);
            let nbytes = libc::proc_pidinfo(
                pid.0,
                ffi::PROC_PIDLISTTHREADS,
                0,
                handles.as_mut_ptr() as *mut c_void,
                (handles.len() * size_of::<u64>()) as c_int,
            );
            if nbytes <= 0 {
                if *libc_errno() == libc::ENOMEM {
                    handles.resize(handles.len() * 2, 0);
                    continue;
                } else {
                    sysinfo_debug!("Failed to list threads of process {pid}");
                    return None;
                }
            }

            if nbytes as usize / size_of::<u64>() == handles.len() {
                // Might be truncated.
                handles.resize(handles.len() * 2, 0);
                continue;
            }

            handles.truncate(nbytes as usize / size_of::<u64>());

            let mut status = None;

            for handle in handles {
                let mut info = MaybeUninit::<libc::proc_threadinfo>::uninit();
                let ret = libc::proc_pidinfo(
                    pid.0,
                    libc::PROC_PIDTHREADINFO,
                    handle,
                    info.as_mut_ptr() as _,
                    size_of::<libc::proc_threadinfo>() as c_int,
                );
                if ret != size_of::<libc::proc_threadinfo>() as c_int {
                    // The thread probably exited
                    continue;
                }

                let info = info.assume_init();

                let curr = ThreadStatus::from(info.pth_run_state);
                if status.is_none_or(|s| thread_state_order(curr) < thread_state_order(s)) {
                    if curr == ThreadStatus::Running {
                        return Some(ThreadStatus::Running);
                    }

                    status = Some(curr);
                }
            }

            return status;
        }
    }
}

// Based on https://github.com/apple-oss-distributions/top/blob/1e3b6cace1cbca04536cf325da9adc7389a27e8f/libtop.c#L686
fn thread_state_order(state: ThreadStatus) -> Option<u8> {
    match state {
        ThreadStatus::Running => Some(1),
        ThreadStatus::Uninterruptible => Some(2),
        ThreadStatus::Waiting => {
            // Idle in ps/top means sleeping for longer than 20 seconds. This is different from
            // `SIDL`, which `ProcessStatus::Idle` maps to. Therefore, we don't distinguish idle (I)
            // and sleep (S) here.
            Some(3)
        }
        ThreadStatus::Stopped => Some(5),
        ThreadStatus::Halted => Some(6),
        ThreadStatus::Unknown(_) => None,
    }
}

fn update_proc_disk_activity(p: &mut ProcessInner) {
    p.old_read_bytes = p.read_bytes;
    p.old_written_bytes = p.written_bytes;

    let mut pidrusage = MaybeUninit::<libc::rusage_info_v2>::uninit();

    unsafe {
        let retval = libc::proc_pid_rusage(
            p.pid().0 as _,
            libc::RUSAGE_INFO_V2,
            pidrusage.as_mut_ptr() as _,
        );

        if retval < 0 {
            sysinfo_debug!("proc_pid_rusage failed: {:?}", retval);
        } else {
            let pidrusage = pidrusage.assume_init();
            p.read_bytes = pidrusage.ri_diskio_bytesread;
            p.written_bytes = pidrusage.ri_diskio_byteswritten;
        }
    }
}

#[allow(clippy::uninit_vec)]
pub(crate) fn get_proc_list() -> Option<Vec<Pid>> {
    unsafe {
        let count = libc::proc_listallpids(::std::ptr::null_mut(), 0);
        if count < 1 {
            return None;
        }
        let mut pids: Vec<Pid> = Vec::with_capacity(count as usize);
        pids.set_len(count as usize);
        let count = count * mem::size_of::<Pid>() as i32;
        let x = libc::proc_listallpids(pids.as_mut_ptr() as *mut c_void, count);

        if x < 1 || x as usize >= pids.len() {
            None
        } else {
            pids.set_len(x as usize);
            Some(pids)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use crate::sys::macos::process::{
        ProcessCpuSample, ProcessCpuUsage, ProcessInner, parse_process_info,
    };
    use crate::{Pid, ProcessRefreshKind, UpdateKind};

    #[test]
    fn test_parse_process_info_cmd() {
        let mut proc = ProcessInner::new_empty(Pid::from_u32(12345));
        // Real world example: Won't get environment variables or Apple strings for SIP binaries.
        // They also don't have padding between env and Apple string.
        let proc_args = "\u{2}\0\0\0/bin/bash\0\0\0\0\0\0\0/bin/bash\0sleep 30\0";

        assert!(parse_process_info(
            &mut proc,
            ProcessRefreshKind::nothing()
                .with_exe(UpdateKind::OnlyIfNotSet)
                .with_environ(UpdateKind::OnlyIfNotSet)
                .with_cmd(UpdateKind::OnlyIfNotSet),
            proc_args.as_bytes(),
        ));

        assert_eq!(proc.exe, Some("/bin/bash".into()));
        assert_eq!(proc.cmd, vec!["/bin/bash", "sleep 30"]);
        assert!(proc.environ.is_empty());
    }

    #[test]
    fn test_parse_process_info_cmd_apple_str() {
        let mut proc = ProcessInner::new_empty(Pid::from_u32(12345));
        let proc_args = "\u{4}\0\0\0/path/binary\0\0\0\0/path/binary\0\0--opt\0value\0\0\0\0\0\0\0pfz=0x012345678\0stack_guard=0x9abcdef012345678\0\0";

        assert!(parse_process_info(
            &mut proc,
            ProcessRefreshKind::nothing()
                .with_exe(UpdateKind::OnlyIfNotSet)
                .with_environ(UpdateKind::OnlyIfNotSet)
                .with_cmd(UpdateKind::OnlyIfNotSet),
            proc_args.as_bytes(),
        ));

        assert_eq!(proc.exe, Some("/path/binary".into()));
        assert_eq!(proc.cmd, vec!["/path/binary", "", "--opt", "value"]);
        assert!(proc.environ.is_empty());
    }

    // not sure if this case can occur
    #[test]
    fn test_parse_process_info_cmd_env() {
        let mut proc = ProcessInner::new_empty(Pid::from_u32(12345));
        let proc_args = "\u{4}\0\0\0/path/binary\0\0\0\0/path/binary\0\0--opt\0value\0ENV1=env1\0ENV2=\0\0\0\0\0\0\0";

        assert!(parse_process_info(
            &mut proc,
            ProcessRefreshKind::nothing()
                .with_exe(UpdateKind::OnlyIfNotSet)
                .with_environ(UpdateKind::OnlyIfNotSet)
                .with_cmd(UpdateKind::OnlyIfNotSet),
            proc_args.as_bytes(),
        ));

        assert_eq!(proc.exe, Some("/path/binary".into()));
        assert_eq!(proc.cmd, vec!["/path/binary", "", "--opt", "value"]);
        assert_eq!(proc.environ, vec!["ENV1=env1", "ENV2="]);
    }

    #[test]
    fn test_parse_process_info_cmd_env_apple_str() {
        // Normal
        let mut proc = ProcessInner::new_empty(Pid::from_u32(12345));
        let proc_args = "\u{4}\0\0\0/path/binary\0\0\0\0/path/binary\0\0--opt\0value\0ENV1=env1\0ENV2=\0\0\0\0\0\0\0pfz=0x012345678\0stack_guard=0x9abcdef012345678\0\0";

        assert!(parse_process_info(
            &mut proc,
            ProcessRefreshKind::nothing()
                .with_exe(UpdateKind::OnlyIfNotSet)
                .with_environ(UpdateKind::OnlyIfNotSet)
                .with_cmd(UpdateKind::OnlyIfNotSet),
            proc_args.as_bytes(),
        ));

        assert_eq!(proc.exe, Some("/path/binary".into()));
        assert_eq!(proc.cmd, vec!["/path/binary", "", "--opt", "value"]);
        assert_eq!(proc.environ, vec!["ENV1=env1", "ENV2="]);

        // Only one padding '\0'
        let mut proc = ProcessInner::new_empty(Pid::from_u32(12345));
        let proc_args = "\u{4}\0\0\0/path/binary\0\0\0\0/path/binary\0\0--opt\0onenullbyte\0ENV1=env1\0ENV2=\0pfz=0x012345678\0stack_guard=0x9abcdef012345678\0\0";

        assert!(parse_process_info(
            &mut proc,
            ProcessRefreshKind::nothing()
                .with_exe(UpdateKind::OnlyIfNotSet)
                .with_environ(UpdateKind::OnlyIfNotSet)
                .with_cmd(UpdateKind::OnlyIfNotSet),
            proc_args.as_bytes(),
        ));

        assert_eq!(proc.exe, Some("/path/binary".into()));
        assert_eq!(proc.cmd, vec!["/path/binary", "", "--opt", "onenullbyte"]);
        assert_eq!(proc.environ, vec!["ENV1=env1", "ENV2="]);

        // Real world example: Empty string as an environment variable.
        let mut proc = ProcessInner::new_empty(Pid::from_u32(12345));
        // When certain Apple strings are absent, they leave '\0' as well.
        let proc_args = "\u{2}\0\0\0./test\0\0./test\0child\0A=a\0\0B=b\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0ptr_munge=\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0main_stack=\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0executable_file=0x1a01000010\0\0\0\0\0";

        assert!(parse_process_info(
            &mut proc,
            ProcessRefreshKind::nothing()
                .with_exe(UpdateKind::OnlyIfNotSet)
                .with_environ(UpdateKind::OnlyIfNotSet)
                .with_cmd(UpdateKind::OnlyIfNotSet),
            proc_args.as_bytes(),
        ));

        assert_eq!(proc.exe, Some("./test".into()));
        assert_eq!(proc.cmd, vec!["./test", "child"]);
        assert_eq!(proc.environ, vec!["A=a", "B=b"]);
    }

    fn cpu_usage_after_samples<const N: usize>(
        samples: [(u64, Option<u64>); N],
    ) -> [(u64, f32); N] {
        let start = Instant::now();
        let mut usage = ProcessCpuUsage::default();

        samples.map(|(elapsed_ms, total_ticks)| {
            let sample = total_ticks.map(|total_ticks| ProcessCpuSample {
                total_ticks,
                sampled_at: start + Duration::from_millis(elapsed_ms),
            });
            usage.update(sample, 0.5);
            (usage.accumulated_cpu_time, usage.percentage)
        })
    }

    #[test]
    fn process_cpu_usage_clears_on_idle_sample() {
        assert_eq!(
            cpu_usage_after_samples([(0, Some(0)), (200, Some(100)), (400, Some(100))]),
            [(0, 0.), (50, 25.), (50, 0.)]
        );
    }

    #[test]
    fn process_cpu_usage_reports_zero_on_failed_read() {
        assert_eq!(
            cpu_usage_after_samples([
                (0, Some(100)),
                (200, Some(200)),
                (400, None),
                (600, Some(600))
            ]),
            [(50, 0.), (100, 25.), (100, 0.), (300, 50.)]
        );
    }

    #[test]
    fn process_cpu_usage_preserves_baseline_on_rapid_refreshes() {
        assert_eq!(
            cpu_usage_after_samples([
                (0, Some(100)),
                (200, Some(200)),
                (210, Some(200)),
                (250, Some(250)),
                (399, Some(375)),
                (400, Some(400)),
            ]),
            [
                (50, 0.),
                (100, 25.),
                (100, 25.),
                (125, 25.),
                (187, 25.),
                (200, 50.)
            ]
        );
    }

    #[test]
    fn process_cpu_usage_uses_the_full_elapsed_interval() {
        assert_eq!(
            cpu_usage_after_samples([(0, Some(100)), (1_000, Some(1_600))]),
            [(50, 0.), (800, 75.)]
        );
    }

    #[test]
    #[cfg(all(feature = "system", not(feature = "apple-sandbox")))]
    fn test_kinfo_proc_binding() {
        let pid = crate::get_current_pid().unwrap();
        let mut mib = [
            libc::CTL_KERN,
            libc::KERN_PROC,
            libc::KERN_PROC_PID,
            pid.as_u32() as _,
        ];
        // We make a buffer bigger just in case...
        let mut buf = [0u8; size_of::<ffi::kinfo_proc>() * 3];
        let mut size = buf.len();
        let ret = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                mib.len() as _,
                buf.as_mut_ptr().cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        assert_eq!(ret, 0);
        // If both sizes match, we're mostly done.
        assert_eq!(size, std::mem::size_of::<ffi::kinfo_proc>());

        // Just to confirm (a little) field order and size.
        let info = get_kinfo_proc(pid).expect("kinfo_proc for self");
        unsafe {
            assert_eq!(info.kp_proc.p_pid, pid.0);
            assert_eq!(info.kp_eproc.e_ppid, libc::getppid());
            assert_eq!(info.kp_eproc.e_pcred.p_ruid, libc::getuid());
            assert_eq!(info.kp_eproc.e_ucred.cr_uid, libc::geteuid());
            assert_eq!(info.kp_eproc.e_pcred.p_rgid, libc::getgid());
        }
    }
}
