// Take a look at the license at the top of the repository in the LICENSE file.

use crate::{
    Cpu, CpuRefreshKind, Error, LoadAvg, MemoryRefreshKind, Pid, Process, ProcessRefreshKind,
    ProcessesToUpdate,
};

use std::collections::HashMap;
use std::time::Duration;

declare_signals! {
    libc::c_int,
    Signal::Hangup => libc::SIGHUP,
    Signal::Interrupt => libc::SIGINT,
    Signal::Quit => libc::SIGQUIT,
    Signal::Illegal => libc::SIGILL,
    Signal::Trap => libc::SIGTRAP,
    Signal::Abort => libc::SIGABRT,
    Signal::IOT => libc::SIGIOT,
    Signal::Bus => libc::SIGBUS,
    Signal::FloatingPointException => libc::SIGFPE,
    Signal::Kill => libc::SIGKILL,
    Signal::User1 => libc::SIGUSR1,
    Signal::Segv => libc::SIGSEGV,
    Signal::User2 => libc::SIGUSR2,
    Signal::Pipe => libc::SIGPIPE,
    Signal::Alarm => libc::SIGALRM,
    Signal::Term => libc::SIGTERM,
    Signal::Child => libc::SIGCHLD,
    Signal::Continue => libc::SIGCONT,
    Signal::Stop => libc::SIGSTOP,
    Signal::TSTP => libc::SIGTSTP,
    Signal::TTIN => libc::SIGTTIN,
    Signal::TTOU => libc::SIGTTOU,
    Signal::Urgent => libc::SIGURG,
    Signal::XCPU => libc::SIGXCPU,
    Signal::XFSZ => libc::SIGXFSZ,
    Signal::VirtualAlarm => libc::SIGVTALRM,
    Signal::Profiling => libc::SIGPROF,
    Signal::Winch => libc::SIGWINCH,
    Signal::IO => libc::SIGIO,
    Signal::Sys => libc::SIGSYS,
    _ => None,
}

#[doc = include_str!("../../../md_doc/supported_signals.md")]
pub const SUPPORTED_SIGNALS: &[crate::Signal] = supported_signals();
#[doc = include_str!("../../../md_doc/minimum_cpu_update_interval.md")]
pub const MINIMUM_CPU_UPDATE_INTERVAL: Duration = Duration::from_millis(200);

// This is the Day 2 compiling backend shell. Lane B replaces the memory,
// CPU and OS-information defaults with the syspage-backed implementation.
pub(crate) struct SystemInner {
    process_list: HashMap<Pid, Process>,
    cpus: Vec<Cpu>,
}

impl SystemInner {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self {
            process_list: HashMap::new(),
            cpus: Vec::new(),
        })
    }

    pub(crate) fn refresh_memory_specifics(&mut self, _refresh_kind: MemoryRefreshKind) {}

    pub(crate) fn cgroup_limits(&self) -> Option<crate::CGroupLimits> {
        None
    }

    pub(crate) fn refresh_cpu_specifics(&mut self, _refresh_kind: CpuRefreshKind) {}

    pub(crate) fn refresh_cpu_list(&mut self, _refresh_kind: CpuRefreshKind) {}

    pub(crate) fn refresh_processes_specifics(
        &mut self,
        processes_to_update: ProcessesToUpdate<'_>,
        _refresh_kind: ProcessRefreshKind,
    ) -> usize {
        match processes_to_update {
            ProcessesToUpdate::Some(&[]) => 0,
            _ => self.process_list.len(),
        }
    }

    pub(crate) fn processes(&self) -> &HashMap<Pid, Process> {
        &self.process_list
    }

    pub(crate) fn processes_mut(&mut self) -> &mut HashMap<Pid, Process> {
        &mut self.process_list
    }

    pub(crate) fn process(&self, pid: Pid) -> Option<&Process> {
        self.process_list.get(&pid)
    }

    pub(crate) fn global_cpu_usage(&self) -> f32 {
        0.0
    }

    pub(crate) fn cpus(&self) -> &[Cpu] {
        &self.cpus
    }

    pub(crate) fn total_memory(&self) -> u64 {
        0
    }

    pub(crate) fn free_memory(&self) -> u64 {
        0
    }

    pub(crate) fn available_memory(&self) -> u64 {
        0
    }

    pub(crate) fn used_memory(&self) -> u64 {
        0
    }

    pub(crate) fn total_swap(&self) -> u64 {
        0
    }

    pub(crate) fn free_swap(&self) -> u64 {
        0
    }

    pub(crate) fn used_swap(&self) -> u64 {
        0
    }

    pub(crate) fn uptime() -> Result<u64, Error> {
        let mut tp = std::mem::MaybeUninit::<libc::timespec>::uninit();
        if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, tp.as_mut_ptr()) } != 0 {
            return Err(Error::Other("clock_gettime(CLOCK_MONOTONIC) failed".into()));
        }
        let tp = unsafe { tp.assume_init() };
        u64::try_from(tp.tv_sec).map_err(|_| Error::Other("negative QNX uptime".into()))
    }

    pub(crate) fn boot_time() -> Result<u64, Error> {
        unsafe {
            let Some(sp) = super::ffi::syspage() else {
                return Err(Error::Other("QNX system page is unavailable".into()));
            };
            let qtime_off = usize::from(sp.as_ref().qtime.entry_off);
            if qtime_off == 0 {
                return Err(Error::Other(
                    "QNX qtime system-page section is missing".into(),
                ));
            }
            let qtime = super::ffi::syspage_ptr_at(sp, qtime_off).cast::<libc::qtime_entry>();
            Ok(u64::from((*qtime).boot_time))
        }
    }

    pub(crate) fn load_average() -> Result<LoadAvg, Error> {
        Ok(LoadAvg {
            one: 0.0,
            five: 0.0,
            fifteen: 0.0,
        })
    }

    pub(crate) fn name() -> Result<String, Error> {
        uname_field(|uts| uts.sysname.as_ptr()).ok_or_else(|| Error::Other("uname failed".into()))
    }

    pub(crate) fn long_os_version() -> Result<String, Error> {
        uname_field(|uts| uts.version.as_ptr()).ok_or_else(|| Error::Other("uname failed".into()))
    }

    pub(crate) fn kernel_version() -> Result<String, Error> {
        uname_field(|uts| uts.release.as_ptr()).ok_or_else(|| Error::Other("uname failed".into()))
    }

    pub(crate) fn os_version() -> Result<String, Error> {
        Self::kernel_version()
    }

    pub(crate) fn distribution_id() -> String {
        std::env::consts::OS.to_owned()
    }

    pub(crate) fn distribution_id_like() -> Vec<String> {
        Vec::new()
    }

    pub(crate) fn kernel_name() -> Option<&'static str> {
        Some("QNX Neutrino")
    }

    pub(crate) fn host_name() -> Result<String, Error> {
        uname_field(|uts| uts.nodename.as_ptr()).ok_or_else(|| Error::Other("uname failed".into()))
    }

    pub(crate) fn cpu_arch() -> Option<String> {
        uname_field(|uts| uts.machine.as_ptr())
    }

    pub(crate) fn physical_core_count() -> Result<usize, Error> {
        unsafe {
            if let Some(sp) = super::ffi::syspage()
                && let Some(cpuinfo) = super::ffi::cpuinfo_array(sp)
            {
                let mut core_ids = std::collections::HashSet::new();
                for index in 0..cpuinfo.len() {
                    if let Some(entry) = cpuinfo.entry(index) {
                        core_ids.insert(super::ffi::read_u32_at(
                            entry,
                            super::ffi::CpuinfoOffsets::SMP_HWCOREID,
                        ));
                    }
                }
                if !core_ids.is_empty() {
                    return Ok(core_ids.len());
                }
            }
        }
        Err(Error::Other(
            "QNX cpuinfo hardware core IDs are unavailable".into(),
        ))
    }

    pub(crate) fn open_files_limit() -> Result<usize, Error> {
        let mut limit = std::mem::MaybeUninit::<libc::rlimit>::uninit();
        if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, limit.as_mut_ptr()) } == 0 {
            let limit = unsafe { limit.assume_init() }.rlim_cur;
            Ok(usize::try_from(limit).unwrap_or(usize::MAX))
        } else {
            Err(Error::Other("failed to retrieve open files limit".into()))
        }
    }
}

fn uname_field(field: impl FnOnce(&libc::utsname) -> *const libc::c_char) -> Option<String> {
    let mut uts = std::mem::MaybeUninit::<libc::utsname>::uninit();
    if unsafe { libc::uname(uts.as_mut_ptr()) } != 0 {
        return None;
    }
    let uts = unsafe { uts.assume_init() };
    let ptr = field(&uts);
    if ptr.is_null() {
        return None;
    }
    unsafe { std::ffi::CStr::from_ptr(ptr) }
        .to_str()
        .ok()
        .map(str::to_owned)
}
