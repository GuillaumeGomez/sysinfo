// Take a look at the license at the top of the repository in the LICENSE file.

// Note: IOKit is only available on macOS up until very recent iOS versions: https://developer.apple.com/documentation/iokit

cfg_select! {
    // TODO(madsmtm): Expose this in `objc2-io-kit`.
    feature = "disk" => {
        #[allow(non_upper_case_globals)]
        pub const kIOPropertyDeviceCharacteristicsKey: &str = "Device Characteristics";
        #[allow(non_upper_case_globals)]
        pub const kIOPropertyMediumTypeKey: &str = "Medium Type";
        #[allow(non_upper_case_globals)]
        pub const kIOPropertyMediumTypeSolidStateKey: &str = "Solid State";
        #[allow(non_upper_case_globals)]
        pub const kIOPropertyMediumTypeRotationalKey: &str = "Rotational";
        #[allow(non_upper_case_globals)]
        pub const kIOBlockStorageDriverStatisticsKey: &str = "Statistics";
        #[allow(non_upper_case_globals)]
        pub const kIOBlockStorageDriverStatisticsBytesReadKey: &str = "Bytes (Read)";
        #[allow(non_upper_case_globals)]
        pub const kIOBlockStorageDriverStatisticsBytesWrittenKey: &str = "Bytes (Write)";
        #[allow(non_upper_case_globals)]
        pub const kIOPropertyProtocolCharacteristicsKey: &str = "Protocol Characteristics";
        #[allow(non_upper_case_globals)]
        pub const kIOPropertyPhysicalInterconnectTypeKey: &str = "Physical Interconnect";
        #[allow(non_upper_case_globals)]
        pub const kIOPropertyPhysicalInterconnectTypeVirtual: &str = "Virtual Interface";
        #[allow(non_upper_case_globals)]
        pub const kIOPropertyPhysicalInterconnectLocationKey: &str = "Physical Interconnect Location";
        #[allow(non_upper_case_globals)]
        pub const kIOPropertyInterconnectFileKey: &str = "File";
        #[allow(non_upper_case_globals)]
        pub const kIOPropertyExternalKey: &str = "External";
    }
    _ => {}
}

#[cfg(all(
    not(feature = "apple-sandbox"),
    all(
        feature = "component",
        any(target_arch = "x86", target_arch = "x86_64")
    ),
))]
mod keydata {
    #[cfg_attr(feature = "debug", derive(Eq, Hash, PartialEq))]
    #[derive(Clone)]
    #[repr(C)]
    pub struct Val_t {
        pub key: [i8; 5],
        pub data_size: u32,
        pub data_type: [i8; 5], // UInt32Char_t
        pub bytes: [i8; 32],    // SMCBytes_t
    }

    #[cfg_attr(feature = "debug", derive(Debug, Eq, Hash, PartialEq))]
    #[repr(C)]
    pub struct KeyData_vers_t {
        pub major: u8,
        pub minor: u8,
        pub build: u8,
        pub reserved: [u8; 1],
        pub release: u16,
    }

    #[cfg_attr(feature = "debug", derive(Debug, Eq, Hash, PartialEq))]
    #[repr(C)]
    pub struct KeyData_pLimitData_t {
        pub version: u16,
        pub length: u16,
        pub cpu_plimit: u32,
        pub gpu_plimit: u32,
        pub mem_plimit: u32,
    }

    #[cfg_attr(feature = "debug", derive(Debug, Eq, Hash, PartialEq))]
    #[repr(C)]
    pub struct KeyData_keyInfo_t {
        pub data_size: u32,
        pub data_type: u32,
        pub data_attributes: u8,
    }

    #[cfg_attr(feature = "debug", derive(Debug, Eq, Hash, PartialEq))]
    #[repr(C)]
    pub struct KeyData_t {
        pub key: u32,
        pub vers: KeyData_vers_t,
        pub p_limit_data: KeyData_pLimitData_t,
        pub key_info: KeyData_keyInfo_t,
        pub result: u8,
        pub status: u8,
        pub data8: u8,
        pub data32: u32,
        pub bytes: [i8; 32], // SMCBytes_t
    }

    #[allow(dead_code)]
    pub const KERNEL_INDEX_SMC: i32 = 2;

    #[allow(dead_code)]
    pub const SMC_CMD_READ_KEYINFO: u8 = 9;

    #[allow(dead_code)]
    pub const SMC_CMD_READ_BYTES: u8 = 5;
}

#[cfg(all(
    not(feature = "apple-sandbox"),
    all(
        feature = "component",
        any(target_arch = "x86", target_arch = "x86_64")
    ),
))]
pub use keydata::*;

/// Private Apple APIs.
#[cfg(all(
    feature = "component",
    not(feature = "apple-sandbox"),
    target_arch = "aarch64"
))]
mod private {
    use std::ptr::NonNull;

    use objc2_core_foundation::{CFAllocator, CFDictionary};
    use objc2_io_kit::{IOHIDEventSystemClient, IOHIDServiceClient};

    #[repr(C)]
    pub struct IOHIDEvent(libc::c_void);

    objc2_core_foundation::cf_type!(
        unsafe impl IOHIDEvent {}
    );

    #[allow(non_upper_case_globals)]
    pub const kIOHIDEventTypeTemperature: i64 = 15;

    #[inline]
    #[allow(non_snake_case)]
    pub fn IOHIDEventFieldBase(event_type: i64) -> i64 {
        event_type << 16
    }

    #[cfg(not(feature = "apple-sandbox"))]
    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        pub fn IOHIDEventSystemClientCreate(
            allocator: Option<&CFAllocator>,
        ) -> Option<NonNull<IOHIDEventSystemClient>>;

        pub fn IOHIDEventSystemClientSetMatching(
            client: &IOHIDEventSystemClient,
            matches: &CFDictionary,
        ) -> i32;

        pub fn IOHIDServiceClientCopyEvent(
            service: &IOHIDServiceClient,
            v0: i64,
            v1: i32,
            v2: i64,
        ) -> Option<NonNull<IOHIDEvent>>;

        pub fn IOHIDEventGetFloatValue(event: &IOHIDEvent, field: i64) -> f64;
    }

    pub(crate) const HID_DEVICE_PROPERTY_PRODUCT: &str = "Product";

    #[allow(non_upper_case_globals)]
    pub(crate) const kIOHIDSerialNumberKey: &str = "SerialNumber";

    pub(crate) const HID_DEVICE_PROPERTY_PRIMARY_USAGE: &str = "PrimaryUsage";
    pub(crate) const HID_DEVICE_PROPERTY_PRIMARY_USAGE_PAGE: &str = "PrimaryUsagePage";

    #[allow(non_upper_case_globals)]
    pub(crate) const kHIDPage_AppleVendor: i32 = 0xff00;

    #[allow(non_upper_case_globals)]
    pub(crate) const kHIDUsage_AppleVendor_TemperatureSensor: i32 = 0x0005;
}

#[cfg(all(
    feature = "component",
    not(feature = "apple-sandbox"),
    target_arch = "aarch64"
))]
pub use private::*;

#[allow(non_camel_case_types)]
#[cfg(all(feature = "system", not(feature = "apple-sandbox")))]
mod process {
    use libc::{c_char, c_int, c_short, c_uchar, c_uint, c_ushort, c_void};

    // FFI for sysctl
    //
    // sysctl.h: kinfo_proc, eproc, _pcred, _ucred
    // https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/sys/sysctl.h
    // proc.h: extern_proc
    // https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/sys/proc.h
    // vm.h: vmspace (line 145; "just to make kinfo_proc happy" version)
    // https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/sys/vm.h
    #[repr(C)]
    #[derive(Copy, Clone)]
    pub(crate) struct extern_proc_p_st1 {
        pub(crate) __p_forw: *mut c_void, // struct proc *
        pub(crate) __p_back: *mut c_void, // struct proc *
    }

    #[repr(C)]
    pub(crate) union extern_proc_p_un {
        pub(crate) p_st1: extern_proc_p_st1,
        pub(crate) __p_starttime: libc::timeval,
    }

    #[repr(C)]
    pub(crate) struct extern_proc {
        pub(crate) p_un: extern_proc_p_un,
        pub(crate) p_vmspace: *mut c_void, // struct vmspace *
        pub(crate) p_sigacts: *mut c_void, // struct sigacts *
        pub(crate) p_flag: c_int,
        pub(crate) p_stat: c_char,
        pub(crate) p_pid: libc::pid_t,
        pub(crate) p_oppid: libc::pid_t,
        pub(crate) p_dupfd: c_int,
        pub(crate) user_stack: *mut c_char, // caddr_t
        pub(crate) exit_thread: *mut c_void,
        pub(crate) p_debugger: c_int,
        pub(crate) sigwait: bool,
        pub(crate) p_estcpu: c_uint,
        pub(crate) p_cpticks: c_int,
        pub(crate) p_pctcpu: u32, // fixpt_t
        pub(crate) p_wchan: *mut c_void,
        pub(crate) p_wmesg: *mut c_char,
        pub(crate) p_swtime: c_uint,
        pub(crate) p_slptime: c_uint,
        pub(crate) p_realtimer: libc::itimerval,
        pub(crate) p_rtime: libc::timeval,
        pub(crate) p_uticks: u64, // u_quad_t
        pub(crate) p_sticks: u64,
        pub(crate) p_iticks: u64,
        pub(crate) p_traceflag: c_int,
        pub(crate) p_tracep: *mut c_void, // struct vnode *
        pub(crate) p_siglist: c_int,
        pub(crate) p_textvp: *mut c_void, // struct vnode *
        pub(crate) p_holdcnt: c_int,
        pub(crate) p_sigmask: libc::sigset_t,
        pub(crate) p_sigignore: libc::sigset_t,
        pub(crate) p_sigcatch: libc::sigset_t,
        pub(crate) p_priority: c_uchar,
        pub(crate) p_usrpri: c_uchar,
        pub(crate) p_nice: c_char,
        pub(crate) p_comm: [c_char; 17],
        pub(crate) p_pgrp: *mut c_void, // struct pgrp *
        pub(crate) p_addr: *mut c_void, // struct user *
        pub(crate) p_xstat: c_ushort,
        pub(crate) p_acflag: c_ushort,
        pub(crate) p_ru: *mut c_void, // struct rusage *
    }

    #[repr(C)]
    pub(crate) struct _pcred {
        pub(crate) pc_lock: [c_char; 72],
        pub(crate) pc_ucred: *mut c_void, // struct ucred *
        pub(crate) p_ruid: libc::uid_t,
        pub(crate) p_svuid: libc::uid_t,
        pub(crate) p_rgid: libc::gid_t,
        pub(crate) p_svgid: libc::gid_t,
        pub(crate) p_refcnt: c_int,
    }

    #[repr(C)]
    pub(crate) struct _ucred {
        pub(crate) cr_ref: i32,
        pub(crate) cr_uid: libc::uid_t,
        pub(crate) cr_ngroups: c_short,
        pub(crate) cr_groups: [libc::gid_t; 16],
    }

    #[repr(C)]
    pub(crate) struct vmspace {
        pub(crate) dummy: i32,
        pub(crate) dummy2: *mut c_char, // caddr_t
        pub(crate) dummy3: [i32; 5],
        pub(crate) dummy4: [*mut c_char; 3], // caddr_t[3]
    }

    #[repr(C)]
    pub(crate) struct eproc {
        pub(crate) e_paddr: *mut c_void, // struct proc *
        pub(crate) e_sess: *mut c_void,  // struct session *
        pub(crate) e_pcred: _pcred,
        pub(crate) e_ucred: _ucred,
        pub(crate) e_vm: vmspace,
        pub(crate) e_ppid: libc::pid_t,
        pub(crate) e_pgid: libc::pid_t,
        pub(crate) e_jobc: c_short,
        pub(crate) e_tdev: libc::dev_t,
        pub(crate) e_tpgid: libc::pid_t,
        pub(crate) e_tsess: *mut c_void, // struct session *
        pub(crate) e_wmesg: [c_char; 8],
        pub(crate) e_xsize: i32,
        pub(crate) e_xrssize: c_short,
        pub(crate) e_xccount: c_short,
        pub(crate) e_xswrss: c_short,
        pub(crate) e_flag: i32,
        pub(crate) e_login: [c_char; 12],
        pub(crate) e_spare: [i32; 4],
    }

    #[repr(C)]
    pub(crate) struct kinfo_proc {
        pub(crate) kp_proc: extern_proc,
        pub(crate) kp_eproc: eproc,
    }

    // FFI for proc_pidinfo
    // https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/sys/proc_info.h
    pub(crate) const PROC_PIDLISTTHREADS: c_int = 6;
}

#[cfg(all(feature = "system", not(feature = "apple-sandbox")))]
pub(crate) use process::*;
