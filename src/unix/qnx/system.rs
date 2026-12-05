// Take a look at the license at the top of the repository in the LICENSE file.

use crate::{
    Cpu, CpuRefreshKind, Error, LoadAvg, MemoryRefreshKind, Pid, Process, ProcessRefreshKind,
    ProcessesToUpdate,
};

use std::collections::HashMap;
use std::ffi::CStr;
use std::mem::MaybeUninit;
use std::time::Duration;

use crate::sys::cpu::CpusWrapper;

use super::ffi;

use libc::c_char;

declare_signals! {
    libc::c_int,
    Signal::Hangup => libc::SIGHUP,
    Signal::Interrupt => libc::SIGINT,
    Signal::Quit => libc::SIGQUIT,
    Signal::Illegal => libc::SIGILL,
    Signal::Trap => libc::SIGTRAP,
    Signal::Abort => libc::SIGABRT,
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
    Signal::Poll => libc::SIGPOLL,
    Signal::Power => libc::SIGPWR,
    Signal::Sys => libc::SIGSYS,
    _ => None,
}

#[doc = include_str!("../../../md_doc/supported_signals.md")]
pub const SUPPORTED_SIGNALS: &[crate::Signal] = supported_signals();
#[doc = include_str!("../../../md_doc/minimum_cpu_update_interval.md")]
pub const MINIMUM_CPU_UPDATE_INTERVAL: Duration = Duration::from_millis(200);

pub(crate) struct SystemInner {
    process_list: HashMap<Pid, Process>,
    mem_total: u64,
    mem_free: u64,
    mem_available: u64,
    mem_used: u64,
    swap_total: u64,
    swap_used: u64,
    cpus: CpusWrapper,
}

impl SystemInner {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self {
            process_list: HashMap::with_capacity(128),
            mem_total: 0,
            mem_free: 0,
            mem_available: 0,
            mem_used: 0,
            swap_total: 0,
            swap_used: 0,
            cpus: CpusWrapper::new(),
        })
    }

    pub(crate) fn refresh_memory_specifics(&mut self, refresh_kind: MemoryRefreshKind) {
        if refresh_kind.ram() {
            if self.mem_total == 0 {
                self.mem_total = unsafe { total_memory_from_syspage() }
                    .unwrap_or_else(total_memory_from_sysconf);
            }
            self.mem_free = free_memory_from_proc().unwrap_or(0);
            self.mem_available = self.mem_free;
            self.mem_used = self.mem_total.saturating_sub(self.mem_available);
        }
        if refresh_kind.swap() {
            // QNX does not expose a swap device through procnto.
            self.swap_total = 0;
            self.swap_used = 0;
        }
    }

    pub(crate) fn cgroup_limits(&self) -> Option<crate::CGroupLimits> {
        None
    }

    pub(crate) fn refresh_cpu_specifics(&mut self, refresh_kind: CpuRefreshKind) {
        self.cpus.refresh(refresh_kind)
    }

    pub(crate) fn refresh_cpu_list(&mut self, refresh_kind: CpuRefreshKind) {
        self.cpus = CpusWrapper::new();
        self.cpus.refresh(refresh_kind);
    }

    pub(crate) fn refresh_processes_specifics(
        &mut self,
        processes_to_update: ProcessesToUpdate<'_>,
        refresh_kind: ProcessRefreshKind,
    ) -> usize {
        super::process::refresh_processes(&mut self.process_list, processes_to_update, refresh_kind)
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
        self.cpus.global_cpu_usage
    }

    pub(crate) fn cpus(&self) -> &[Cpu] {
        &self.cpus.cpus
    }

    pub(crate) fn total_memory(&self) -> u64 {
        self.mem_total
    }

    pub(crate) fn free_memory(&self) -> u64 {
        self.mem_free
    }

    pub(crate) fn available_memory(&self) -> u64 {
        self.mem_available
    }

    pub(crate) fn used_memory(&self) -> u64 {
        self.mem_used
    }

    pub(crate) fn total_swap(&self) -> u64 {
        self.swap_total
    }

    pub(crate) fn free_swap(&self) -> u64 {
        self.swap_total - self.swap_used
    }

    pub(crate) fn used_swap(&self) -> u64 {
        self.swap_used
    }

    pub(crate) fn uptime() -> Result<u64, Error> {
        unsafe {
            let mut time = MaybeUninit::<libc::timespec>::uninit();
            if libc::clock_gettime(libc::CLOCK_MONOTONIC, time.as_mut_ptr()) != 0 {
                return Err(Error::Other("failed to retrieve monotonic time".into()));
            }
            let time = time.assume_init();
            (time.tv_sec >= 0)
                .then_some(time.tv_sec as u64)
                .ok_or_else(|| Error::Other("monotonic time is negative".into()))
        }
    }

    pub(crate) fn boot_time() -> Result<u64, Error> {
        unsafe {
            let Some(syspage) = ffi::syspage() else {
                return Err(Error::Other("QNX system page is unavailable".into()));
            };
            let qtime_off = usize::from(syspage.as_ref().qtime.entry_off);
            if qtime_off == 0 {
                return Err(Error::Other(
                    "QNX qtime system-page section is missing".into(),
                ));
            }
            let qtime = ffi::syspage_ptr_at(syspage, qtime_off).cast::<libc::qtime_entry>();
            Ok(u64::from((*qtime).boot_time))
        }
    }

    pub(crate) fn load_average() -> Result<LoadAvg, Error> {
        // QNX does not provide a Unix-style load average.
        Ok(LoadAvg {
            one: 0.,
            five: 0.,
            fifteen: 0.,
        })
    }

    pub(crate) fn name() -> Result<String, Error> {
        uname_field(|utsname| &utsname.sysname).ok_or_else(|| Error::from("uname failed"))
    }

    pub(crate) fn os_version() -> Result<String, Error> {
        uname_field(|utsname| &utsname.release)
            .ok_or_else(|| Error::Other("failed to retrieve OS version".into()))
    }

    pub(crate) fn long_os_version() -> Result<String, Error> {
        let release = Self::os_version()?;
        match uname_field(|utsname| &utsname.version) {
            Some(version) if !version.is_empty() => Ok(format!("{release} {version}")),
            _ => Ok(release),
        }
    }

    pub(crate) fn host_name() -> Result<String, Error> {
        uname_field(|utsname| &utsname.nodename)
            .ok_or_else(|| Error::Other("failed to retrieve host name".into()))
    }

    pub(crate) fn kernel_version() -> Result<String, Error> {
        uname_field(|utsname| &utsname.release)
            .ok_or_else(|| Error::Other("failed to retrieve kernel version".into()))
    }

    pub(crate) fn distribution_id() -> String {
        std::env::consts::OS.to_owned()
    }

    pub(crate) fn distribution_id_like() -> Vec<String> {
        Vec::new()
    }

    pub(crate) fn kernel_name() -> Option<&'static str> {
        Some("QNX")
    }

    pub(crate) fn cpu_arch() -> Option<String> {
        uname_field(|utsname| &utsname.machine)
    }

    pub(crate) fn physical_core_count() -> Result<usize, Error> {
        unsafe {
            if let Some(syspage) = ffi::syspage() {
                if let Some(cpuinfo) = ffi::cpuinfo_array(syspage) {
                    let mut core_ids = std::collections::HashSet::new();
                    for index in 0..cpuinfo.len() {
                        if let Some(entry) = cpuinfo.entry(index) {
                            core_ids
                                .insert(ffi::read_u32_at(entry, ffi::CpuinfoOffsets::SMP_HWCOREID));
                        }
                    }
                    if !core_ids.is_empty() {
                        return Ok(core_ids.len());
                    }
                }
            }
        }
        Err(Error::Other(
            "QNX cpuinfo hardware core IDs are unavailable".into(),
        ))
    }

    pub(crate) fn open_files_limit() -> Result<usize, Error> {
        unsafe {
            let mut limits = MaybeUninit::<libc::rlimit>::uninit();
            if libc::getrlimit(libc::RLIMIT_NOFILE, limits.as_mut_ptr()) == 0 {
                let limit = (*limits.as_ptr()).rlim_cur;
                Ok(usize::try_from(limit).unwrap_or(usize::MAX))
            } else {
                Err(Error::Other("failed to retrieve open files limit".into()))
            }
        }
    }
}

pub(crate) fn cpu_count() -> usize {
    unsafe {
        if let Some(syspage) = ffi::syspage() {
            let count = usize::from(syspage.as_ref().num_cpu);
            if count != 0 {
                return count;
            }
        }
        let count = libc::sysconf(libc::_SC_NPROCESSORS_ONLN);
        if count > 0 { count as usize } else { 1 }
    }
}

pub(crate) unsafe fn syspage_string(
    syspage: std::ptr::NonNull<ffi::SyspageHeader>,
    offset: u16,
) -> Option<String> {
    unsafe {
        CStr::from_ptr(ffi::syspage_strings(syspage).add(usize::from(offset)))
            .to_str()
            .ok()
            .map(str::to_owned)
    }
}

unsafe fn total_memory_from_syspage() -> Option<u64> {
    unsafe {
        let syspage = ffi::syspage()?;
        let asinfo = ffi::asinfo_array(syspage)?;
        let mut total = 0_u64;
        for index in 0..asinfo.len() {
            let Some(entry) = asinfo.entry(index) else {
                continue;
            };
            let name_offset = ffi::read_u16_at(entry, ffi::AsinfoOffsets::NAME);
            let Some(name) = syspage_string(syspage, name_offset) else {
                continue;
            };
            if name.rsplit('/').next() != Some("ram") {
                continue;
            }
            let start = ffi::read_u64_at(entry, ffi::AsinfoOffsets::START);
            let end = ffi::read_u64_at(entry, ffi::AsinfoOffsets::END);
            if end >= start {
                total = total.saturating_add(end - start + 1);
            }
        }
        (total != 0).then_some(total)
    }
}

fn total_memory_from_sysconf() -> u64 {
    unsafe {
        let pages = libc::sysconf(libc::_SC_PHYS_PAGES);
        let page_size = libc::sysconf(libc::_SC_PAGESIZE);
        if pages > 0 && page_size > 0 {
            (pages as u64).saturating_mul(page_size as u64)
        } else {
            0
        }
    }
}

fn free_memory_from_proc() -> Option<u64> {
    unsafe {
        let mut stat = MaybeUninit::<libc::stat>::uninit();
        if libc::stat(c"/proc".as_ptr(), stat.as_mut_ptr()) == 0 {
            let stat = stat.assume_init();
            (stat.st_size > 0).then_some(stat.st_size as u64)
        } else {
            None
        }
    }
}

fn uname_field(field: impl FnOnce(&libc::utsname) -> &[c_char]) -> Option<String> {
    unsafe {
        let mut raw = MaybeUninit::<libc::utsname>::zeroed();
        if libc::uname(raw.as_mut_ptr()) != 0 {
            return None;
        }
        let utsname = raw.assume_init();
        let value = field(&utsname);
        let bytes = std::slice::from_raw_parts(value.as_ptr().cast::<u8>(), value.len());
        CStr::from_bytes_until_nul(bytes)
            .ok()?
            .to_str()
            .ok()
            .map(str::to_owned)
    }
}
