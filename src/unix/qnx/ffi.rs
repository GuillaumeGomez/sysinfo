// Take a look at the license at the top of the repository in the LICENSE file.

#![allow(non_camel_case_types, dead_code)]

use core::mem::size_of;
use core::ptr::NonNull;
use libc::{c_char, c_int, c_void, gid_t, pid_t, sigset_t, size_t, uid_t};

// <devctl.h>
pub(crate) const POSIX_DEVDIR_FROM: u32 = 0x4000_0000;
pub(crate) const POSIX_DEVDIR_TOFROM: u32 = 0xC000_0000;
pub(crate) const DCMD_PROC_CLASS: u32 = 0x08; // _DCMD_PROC

pub(crate) const fn diof(class: u32, cmd: u32, size: usize) -> c_int {
    assert!(size < (1 << 14));
    (((size as u32) << 16) + (class << 8) + cmd + POSIX_DEVDIR_FROM) as c_int
}

pub(crate) const fn diotf(class: u32, cmd: u32, size: usize) -> c_int {
    assert!(size < (1 << 14));
    (((size as u32) << 16) + (class << 8) + cmd + POSIX_DEVDIR_TOFROM) as c_int
}

// <sys/procfs.h>; the architecture-specific values are measured by probe/probe.c
// on the QNX target. The current values are the documented 64-bit QNX layout:
// procfs_info is 272 bytes and debug_thread64_t is 272 bytes when __siginfo32_t
// occupies 40 bytes. The on-target layout test is the authoritative gate.
pub(crate) const PROC_SUBCMD_PROCFS: u32 = probe::PROC_SUBCMD_PROCFS;
pub(crate) const DCMD_PROC_INFO: c_int = diof(
    DCMD_PROC_CLASS,
    PROC_SUBCMD_PROCFS + 1,
    size_of::<ProcfsInfo>(),
);
pub(crate) const DCMD_PROC_TIDSTATUS: c_int = diotf(
    DCMD_PROC_CLASS,
    PROC_SUBCMD_PROCFS + 7,
    probe::PROCFS_STATUS_SIZE,
);

// procfs_info == debug_process_t. QNX 8.0 uses a 64-bit sigset_t. If the
// target probe reports 264 bytes, `child` and `sibling` were removed and this
// structure must be adjusted before the backend is used.
#[repr(C)]
pub(crate) struct ProcfsInfo {
    pub pid: pid_t,
    pub parent: pid_t,
    pub flags: u32,
    pub umask: u32,
    pub child: pid_t,
    pub sibling: pid_t,
    pub pgrp: pid_t,
    pub sid: pid_t,
    pub base_address: u64,
    pub initial_stack: u64,
    pub uid: uid_t,
    pub gid: gid_t,
    pub euid: uid_t,
    pub egid: gid_t,
    pub suid: uid_t,
    pub sgid: gid_t,
    pub sig_ignore: sigset_t,
    pub sig_queue: sigset_t,
    pub sig_pending: sigset_t,
    pub num_chancons: u32,
    pub num_fdcons: u32,
    pub num_threads: u32,
    pub num_timers: u32,
    pub start_time: u64,
    pub utime: u64,
    pub stime: u64,
    pub cutime: u64,
    pub cstime: u64,
    pub priority: u8,
    pub reserved2: [u8; 7],
    pub extsched: [u8; 8],
    pub pls: u64,
    pub sigstub: u64,
    pub canstub: u64,
    pub private_mem: u64,
    pub appid: u32,
    pub type_id: u32,
    pub reserved: [u64; 8],
}

// procfs_status == debug_thread64_t. It is kept opaque because the trailing
// siginfo union has layouts which are only fixed by the target probe.
#[repr(C, align(8))]
pub(crate) struct ProcfsStatus {
    pub raw: [u8; probe::PROCFS_STATUS_SIZE],
}

impl ProcfsStatus {
    pub fn new(tid: i32) -> Self {
        let mut status = Self {
            raw: [0; probe::PROCFS_STATUS_SIZE],
        };
        status.put_i32(4, tid);
        status
    }

    pub fn tid(&self) -> i32 {
        self.i32_at(4)
    }

    pub fn priority(&self) -> u8 {
        self.raw[56]
    }

    pub fn policy(&self) -> u8 {
        self.raw[58]
    }

    pub fn state(&self) -> u8 {
        self.raw[59]
    }

    pub fn last_cpu(&self) -> u16 {
        self.u16_at(62)
    }

    pub fn start_time(&self) -> u64 {
        self.u64_at(probe::OFF_STATUS_START_TIME)
    }

    pub fn sutime(&self) -> u64 {
        self.u64_at(probe::OFF_STATUS_SUTIME)
    }

    fn i32_at(&self, offset: usize) -> i32 {
        i32::from_ne_bytes(self.raw[offset..offset + 4].try_into().unwrap())
    }

    fn u16_at(&self, offset: usize) -> u16 {
        u16::from_ne_bytes(self.raw[offset..offset + 2].try_into().unwrap())
    }

    fn u64_at(&self, offset: usize) -> u64 {
        u64::from_ne_bytes(self.raw[offset..offset + 8].try_into().unwrap())
    }

    fn put_i32(&mut self, offset: usize, value: i32) {
        self.raw[offset..offset + 4].copy_from_slice(&value.to_ne_bytes());
    }
}

// io-sock's FreeBSD-derived struct if_data, read through ifaddrs.ifa_data on
// AF_LINK entries. These offsets are for the 64-bit FreeBSD-compatible layout
// and are replaced by probe measurements if the target disagrees.
pub(crate) struct IfDataOffsets;

impl IfDataOffsets {
    pub const MTU: usize = probe::OFF_IFI_MTU;
    pub const LINK_STATE: usize = probe::OFF_IFI_LINK_STATE;
    pub const IBYTES: usize = probe::OFF_IFI_IBYTES;
    pub const OBYTES: usize = probe::OFF_IFI_OBYTES;
    pub const IPACKETS: usize = probe::OFF_IFI_IPACKETS;
    pub const OPACKETS: usize = probe::OFF_IFI_OPACKETS;
    pub const IERRORS: usize = probe::OFF_IFI_IERRORS;
    pub const OERRORS: usize = probe::OFF_IFI_OERRORS;
    pub const BAUDRATE: usize = probe::OFF_IFI_BAUDRATE;
}

// libc 0.2.191 exposes syspage_entry, but syspage_array_info's fields are
// private. This mirror covers only the architecture-independent QNX 8 header
// prefix needed to reach the asinfo/cpuinfo arrays.
#[repr(C, align(8))]
pub(crate) struct SyspageHeader {
    pub size: u16,
    pub total_size: u16,
    pub type_: u16,
    pub num_cpu: u16,
    pub system_private: SyspageEntryInfo,
    pub version: [u16; 2],
    pub hwinfo: SyspageEntryInfo,
    pub qtime: SyspageEntryInfo,
    pub callout: SyspageEntryInfo,
    pub typed_strings: SyspageEntryInfo,
    pub strings: SyspageEntryInfo,
    pub smp: SyspageEntryInfo,
    pub reserved: [u64; 20],
    pub asinfo: SyspageArrayInfo,
    pub cpuinfo: SyspageArrayInfo,
    pub cacheattr: SyspageArrayInfo,
    pub intrinfo: SyspageArrayInfo,
    pub hypinfo: SyspageEntryInfo,
    pub cluster: SyspageArrayInfo,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct SyspageEntryInfo {
    pub entry_off: u16,
    pub entry_size: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct SyspageArrayInfo {
    pub entry_off: u16,
    pub entry_size: u16,
    pub element_size: u16,
}

impl SyspageArrayInfo {
    pub(crate) fn len(&self) -> usize {
        if self.element_size == 0 {
            0
        } else {
            usize::from(self.entry_size) / usize::from(self.element_size)
        }
    }
}

#[repr(C)]
pub(crate) struct AsinfoEntry {
    pub start: u64,
    pub end: u64,
    pub owner: u16,
    pub name: u16,
    pub attr: u16,
    pub priority: u16,
}

#[repr(C)]
pub(crate) struct CpuinfoEntry {
    pub cpu: u32,
    pub speed: u32,
    pub flags: u32,
    pub smp_hwcoreid: u32,
    pub idle_history: u32,
    pub spare1: u32,
    pub spare2: u32,
    pub name: u16,
    pub ins_cache: u8,
    pub data_cache: u8,
}

pub(crate) struct AsinfoOffsets;
impl AsinfoOffsets {
    pub const START: usize = probe::OFF_ASINFO_START;
    pub const END: usize = probe::OFF_ASINFO_END;
    pub const NAME: usize = probe::OFF_ASINFO_NAME;
}

pub(crate) struct CpuinfoOffsets;
impl CpuinfoOffsets {
    pub const SPEED: usize = probe::OFF_CPUINFO_SPEED;
    pub const SMP_HWCOREID: usize = probe::OFF_CPUINFO_SMP_HWCOREID;
    pub const NAME: usize = probe::OFF_CPUINFO_NAME;
}

pub(crate) unsafe fn syspage() -> Option<NonNull<SyspageHeader>> {
    unsafe { NonNull::new(libc::_syspage_ptr.cast::<SyspageHeader>()) }
}

/// Returns a pointer inside the system page at `offset` bytes from its start.
///
/// # Safety
/// The caller must ensure the offset belongs to a live system-page section and
/// must not use the pointer after the process-wide system page mapping changes.
pub(crate) unsafe fn syspage_ptr_at(base: NonNull<SyspageHeader>, offset: usize) -> *const u8 {
    unsafe { base.as_ptr().cast::<u8>().add(offset) }
}

#[derive(Clone, Copy)]
pub(crate) struct SyspageArray {
    base: *const u8,
    element_size: usize,
    len: usize,
}

impl SyspageArray {
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(crate) fn entry(&self, index: usize) -> Option<*const u8> {
        if index >= self.len {
            return None;
        }
        // Use the target-provided element stride rather than size_of of a Rust
        // prefix type. This is what makes the helper safe against trailing or
        // architecture-specific fields in the real QNX system-page entries.
        Some(unsafe { self.base.add(index.saturating_mul(self.element_size)) })
    }
}

pub(crate) unsafe fn syspage_array(
    base: NonNull<SyspageHeader>,
    info: SyspageArrayInfo,
) -> Option<SyspageArray> {
    if info.entry_off == 0 || info.element_size == 0 {
        return None;
    }
    let base = unsafe { syspage_ptr_at(base, usize::from(info.entry_off)) };
    Some(SyspageArray {
        base,
        element_size: usize::from(info.element_size),
        len: info.len(),
    })
}

pub(crate) unsafe fn asinfo_array(base: NonNull<SyspageHeader>) -> Option<SyspageArray> {
    let info = unsafe { base.as_ref().asinfo };
    unsafe { syspage_array(base, info) }
}

pub(crate) unsafe fn cpuinfo_array(base: NonNull<SyspageHeader>) -> Option<SyspageArray> {
    let info = unsafe { base.as_ref().cpuinfo };
    unsafe { syspage_array(base, info) }
}

pub(crate) unsafe fn syspage_strings(base: NonNull<SyspageHeader>) -> *const c_char {
    let offset = unsafe { usize::from(base.as_ref().strings.entry_off) };
    unsafe { syspage_ptr_at(base, offset) }.cast::<c_char>()
}

pub(crate) unsafe fn read_u16_at(ptr: *const u8, offset: usize) -> u16 {
    unsafe { ptr.add(offset).cast::<u16>().read_unaligned() }
}

pub(crate) unsafe fn read_u32_at(ptr: *const u8, offset: usize) -> u32 {
    unsafe { ptr.add(offset).cast::<u32>().read_unaligned() }
}

pub(crate) unsafe fn read_u64_at(ptr: *const u8, offset: usize) -> u64 {
    unsafe { ptr.add(offset).cast::<u64>().read_unaligned() }
}

unsafe extern "C" {
    pub(crate) fn devctl(
        fd: c_int,
        dcmd: c_int,
        dev_data_ptr: *mut c_void,
        nbytes: size_t,
        dev_info_ptr: *mut c_int,
    ) -> c_int; // EOK (0) or an errno value on QNX
}

// Values shared by x86_64 and aarch64 unless the target probe proves otherwise.
// The probe results are intentionally duplicated per architecture because the
// upstream crate must not depend on generated files or a build script.
#[cfg(target_arch = "x86_64")]
pub(crate) mod probe {
    pub(crate) const PROC_SUBCMD_PROCFS: u32 = 0;
    pub(crate) const PROCFS_STATUS_SIZE: usize = 272;
    pub(crate) const OFF_STATUS_START_TIME: usize = 160;
    pub(crate) const OFF_STATUS_SUTIME: usize = 168;
    pub(crate) const OFF_IFI_MTU: usize = 8;
    pub(crate) const OFF_IFI_LINK_STATE: usize = 4;
    pub(crate) const OFF_IFI_IBYTES: usize = 64;
    pub(crate) const OFF_IFI_OBYTES: usize = 72;
    pub(crate) const OFF_IFI_IPACKETS: usize = 24;
    pub(crate) const OFF_IFI_OPACKETS: usize = 40;
    pub(crate) const OFF_IFI_IERRORS: usize = 32;
    pub(crate) const OFF_IFI_OERRORS: usize = 48;
    pub(crate) const OFF_IFI_BAUDRATE: usize = 16;
    pub(crate) const OFF_ASINFO_START: usize = 0;
    pub(crate) const OFF_ASINFO_END: usize = 8;
    pub(crate) const OFF_ASINFO_NAME: usize = 18;
    pub(crate) const OFF_CPUINFO_SPEED: usize = 4;
    pub(crate) const OFF_CPUINFO_SMP_HWCOREID: usize = 12;
    pub(crate) const OFF_CPUINFO_NAME: usize = 28;
}

#[cfg(target_arch = "aarch64")]
pub(crate) mod probe {
    pub(crate) const PROC_SUBCMD_PROCFS: u32 = 0;
    pub(crate) const PROCFS_STATUS_SIZE: usize = 272;
    pub(crate) const OFF_STATUS_START_TIME: usize = 160;
    pub(crate) const OFF_STATUS_SUTIME: usize = 168;
    pub(crate) const OFF_IFI_MTU: usize = 8;
    pub(crate) const OFF_IFI_LINK_STATE: usize = 4;
    pub(crate) const OFF_IFI_IBYTES: usize = 64;
    pub(crate) const OFF_IFI_OBYTES: usize = 72;
    pub(crate) const OFF_IFI_IPACKETS: usize = 24;
    pub(crate) const OFF_IFI_OPACKETS: usize = 40;
    pub(crate) const OFF_IFI_IERRORS: usize = 32;
    pub(crate) const OFF_IFI_OERRORS: usize = 48;
    pub(crate) const OFF_IFI_BAUDRATE: usize = 16;
    pub(crate) const OFF_ASINFO_START: usize = 0;
    pub(crate) const OFF_ASINFO_END: usize = 8;
    pub(crate) const OFF_ASINFO_NAME: usize = 18;
    pub(crate) const OFF_CPUINFO_SPEED: usize = 4;
    pub(crate) const OFF_CPUINFO_SMP_HWCOREID: usize = 12;
    pub(crate) const OFF_CPUINFO_NAME: usize = 28;
}
