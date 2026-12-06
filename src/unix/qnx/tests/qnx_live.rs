// Take a look at the license at the top of the repository in the LICENSE file.

use std::fs::{File, metadata};
use std::io;
use std::os::unix::io::AsRawFd;
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::sys::ffi::{DCMD_PROC_INFO, DCMD_PROC_TIDSTATUS, ProcfsInfo, ProcfsStatus, devctl};

fn open_ctl(pid: libc::pid_t) -> io::Result<File> {
    File::open(format!("/proc/{pid}/ctl"))
}

#[test]
fn proc_info_for_self_is_live() {
    let ctl = open_ctl(unsafe { libc::getpid() }).expect("open /proc/self/ctl");
    let mut info: ProcfsInfo = unsafe { std::mem::zeroed() };
    let rc = unsafe {
        devctl(
            ctl.as_raw_fd(),
            DCMD_PROC_INFO,
            (&mut info as *mut ProcfsInfo).cast(),
            size_of::<ProcfsInfo>(),
            std::ptr::null_mut(),
        )
    };
    assert_eq!(rc, 0, "DCMD_PROC_INFO failed with errno {rc}");
    assert_eq!(info.pid, unsafe { libc::getpid() });
    assert_eq!(info.parent, unsafe { libc::getppid() });
    assert!(info.num_threads >= 1);

    let first = info.utime.saturating_add(info.stime);
    let deadline = Instant::now() + Duration::from_millis(50);
    while Instant::now() < deadline {
        std::hint::spin_loop();
    }
    let mut after: ProcfsInfo = unsafe { std::mem::zeroed() };
    let rc = unsafe {
        devctl(
            ctl.as_raw_fd(),
            DCMD_PROC_INFO,
            (&mut after as *mut ProcfsInfo).cast(),
            size_of::<ProcfsInfo>(),
            std::ptr::null_mut(),
        )
    };
    assert_eq!(rc, 0);
    assert!(after.utime.saturating_add(after.stime) > first);
}

#[test]
fn proc_self_address_space_is_readable() {
    static MAGIC: u64 = 0x5151_4e58_5359_5349;

    let as_file = File::open("/proc/self/as").expect("open /proc/self/as");
    let mut value = 0u64;
    let rc = unsafe {
        libc::pread(
            as_file.as_raw_fd(),
            (&mut value as *mut u64).cast(),
            size_of::<u64>(),
            (&MAGIC as *const u64 as usize) as libc::off_t,
        )
    };
    assert_eq!(rc, size_of::<u64>() as libc::ssize_t);
    assert_eq!(value, MAGIC);
}

#[test]
fn idle_thread_time_is_live() {
    let ctl = open_ctl(1).expect("open /proc/1/ctl");
    let mut first = ProcfsStatus::new(1);
    let rc = unsafe {
        devctl(
            ctl.as_raw_fd(),
            DCMD_PROC_TIDSTATUS,
            (&mut first as *mut ProcfsStatus).cast(),
            size_of::<ProcfsStatus>(),
            std::ptr::null_mut(),
        )
    };
    assert_eq!(rc, 0, "DCMD_PROC_TIDSTATUS failed with errno {rc}");
    assert_eq!(first.tid(), 1);
    sleep(Duration::from_millis(200));
    let mut second = ProcfsStatus::new(1);
    let rc = unsafe {
        devctl(
            ctl.as_raw_fd(),
            DCMD_PROC_TIDSTATUS,
            (&mut second as *mut ProcfsStatus).cast(),
            size_of::<ProcfsStatus>(),
            std::ptr::null_mut(),
        )
    };
    assert_eq!(rc, 0);
    assert!(second.sutime() >= first.sutime());
}

#[test]
fn statvfs_root_is_live() {
    let root = b"/\0";
    let mut vfs: libc::statvfs = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { libc::statvfs(root.as_ptr().cast(), &mut vfs) }, 0);
    assert!(vfs.f_blocks > 0);
}

#[test]
fn getifaddrs_lists_loopback() {
    let mut ifaddrs = std::ptr::null_mut();
    assert_eq!(unsafe { libc::getifaddrs(&mut ifaddrs) }, 0);
    assert!(!ifaddrs.is_null());
    let mut found_loopback = false;
    let mut current = ifaddrs;
    while !current.is_null() {
        let entry = unsafe { &*current };
        if !entry.ifa_name.is_null() {
            let name = unsafe { std::ffi::CStr::from_ptr(entry.ifa_name) };
            if name.to_bytes() == b"lo0" {
                found_loopback = true;
                break;
            }
        }
        current = entry.ifa_next;
    }
    unsafe { libc::freeifaddrs(ifaddrs) };
    assert!(found_loopback, "lo0 missing from getifaddrs");
    assert!(metadata("/proc").is_ok());
}
