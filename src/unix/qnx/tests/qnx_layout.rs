// Take a look at the license at the top of the repository in the LICENSE file.

use core::mem::{offset_of, size_of};

use crate::sys::ffi::{
    self, AsinfoOffsets, CpuinfoOffsets, DCMD_PROC_INFO, DCMD_PROC_TIDSTATUS, IfDataOffsets,
    ProcfsInfo, ProcfsStatus,
};

#[test]
fn procfs_info_layout_matches_probe() {
    assert_eq!(size_of::<ProcfsInfo>(), 272);
    assert_eq!(offset_of!(ProcfsInfo, pid), 0);
    assert_eq!(offset_of!(ProcfsInfo, parent), 4);
    assert_eq!(offset_of!(ProcfsInfo, uid), 48);
    assert_eq!(offset_of!(ProcfsInfo, num_threads), 104);
    assert_eq!(offset_of!(ProcfsInfo, start_time), 112);
    assert_eq!(offset_of!(ProcfsInfo, utime), 120);
    assert_eq!(offset_of!(ProcfsInfo, stime), 128);
    assert_eq!(offset_of!(ProcfsInfo, priority), 152);
}

#[test]
fn procfs_status_layout_matches_probe() {
    assert_eq!(size_of::<ProcfsStatus>(), ffi::probe::PROCFS_STATUS_SIZE);
    assert_eq!(ffi::probe::OFF_STATUS_START_TIME, 160);
    assert_eq!(ffi::probe::OFF_STATUS_SUTIME, 168);
    let status = ProcfsStatus::new(7);
    assert_eq!(status.tid(), 7);
}

#[test]
fn devctl_commands_match_probe() {
    assert_eq!(DCMD_PROC_INFO, 0x4110_0801u32 as libc::c_int);
    assert_eq!(DCMD_PROC_TIDSTATUS, 0xC110_0807u32 as libc::c_int);
}

#[test]
fn libc_layouts_match_qnx_probe_expectations() {
    assert_eq!(size_of::<libc::statvfs>(), 192);
    assert_eq!(size_of::<libc::ifaddrs>(), 56);
    assert_eq!(size_of::<libc::sigset_t>(), 8);
}

#[test]
fn data_offsets_match_probe() {
    assert_eq!(IfDataOffsets::IBYTES, 64);
    assert_eq!(IfDataOffsets::OBYTES, 72);
    assert_eq!(IfDataOffsets::IPACKETS, 24);
    assert_eq!(IfDataOffsets::OPACKETS, 40);
    assert_eq!(IfDataOffsets::IERRORS, 32);
    assert_eq!(IfDataOffsets::OERRORS, 48);
    assert_eq!(AsinfoOffsets::START, 0);
    assert_eq!(AsinfoOffsets::END, 8);
    assert_eq!(AsinfoOffsets::NAME, 18);
    assert_eq!(CpuinfoOffsets::SPEED, 4);
    assert_eq!(CpuinfoOffsets::NAME, 28);
}
