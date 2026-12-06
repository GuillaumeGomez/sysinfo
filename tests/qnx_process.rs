// Take a look at the license at the top of the repository in the LICENSE file.

#![cfg(all(feature = "system", target_os = "nto"))]

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

#[path = "../src/unix/qnx/ffi.rs"]
mod ffi;

use std::fs::File;
use std::mem::MaybeUninit;
use std::os::fd::AsRawFd;

fn process_info_accessible(proc_path: &std::path::Path) -> bool {
    let Ok(ctl) = File::open(proc_path.join("ctl")) else {
        return false;
    };
    loop {
        let mut info = MaybeUninit::<ffi::ProcfsInfo>::uninit();
        let ret = unsafe {
            ffi::devctl(
                ctl.as_raw_fd(),
                ffi::DCMD_PROC_INFO,
                info.as_mut_ptr().cast(),
                std::mem::size_of::<ffi::ProcfsInfo>(),
                std::ptr::null_mut(),
            )
        };
        if ret == 0 {
            return true;
        }
        if ret != libc::EINTR {
            return false;
        }
    }
}

fn accessible_numeric_proc_entries() -> usize {
    std::fs::read_dir("/proc")
        .expect("failed to read /proc")
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.bytes().all(|byte| byte.is_ascii_digit()))
        })
        .filter(|entry| process_info_accessible(&entry.path()))
        .count()
}

#[test]
fn process_list_matches_accessible_numeric_proc_entries() {
    let mut system = System::new().expect("failed to create System");
    let mut last_counts = (0, 0);

    for _ in 0..20 {
        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::everything(),
        );
        let sysinfo_count = system.processes().len();
        let proc_count = accessible_numeric_proc_entries();
        last_counts = (sysinfo_count, proc_count);

        if sysinfo_count == proc_count {
            // Process turnover can make independently collected snapshots disagree. Require
            // equality to survive a short stable interval before accepting it.
            std::thread::sleep(std::time::Duration::from_millis(10));
            if accessible_numeric_proc_entries() == proc_count {
                return;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }

    panic!(
        "process count did not converge: sysinfo={}, accessible numeric /proc entries={}",
        last_counts.0, last_counts.1
    );
}

#[test]
fn current_process_has_qnx_process_information() {
    let pid = Pid::from_u32(std::process::id());
    let mut system = System::new().expect("failed to create System");
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::everything()
            .with_cmd(UpdateKind::Always)
            .with_exe(UpdateKind::Always),
    );

    let process = system.process(pid).expect("current process not found");
    assert_eq!(process.pid(), pid);
    assert!(!process.name().is_empty());
    assert!(process.parent().is_some());
    assert!(process.exe().is_some());
    assert!(!process.cmd().is_empty());
    assert!(process.user_id().is_some());
    assert!(process.group_id().is_some());
    assert!(process.memory() > 0);
    assert!(process.virtual_memory() >= process.memory());
    assert!(process.start_time() > 0);
    assert!(process.tasks().is_some_and(|tasks| !tasks.is_empty()));
    assert!(!matches!(
        process.status(),
        sysinfo::ProcessStatus::Unknown(0)
    ));
}

#[test]
fn kill_terminates_process() {
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .expect("failed to spawn sleep");
    let pid = Pid::from_u32(child.id());
    std::thread::sleep(std::time::Duration::from_millis(200));

    let mut system = System::new().expect("failed to create System");
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing(),
    );
    let process = system.process(pid).expect("sleep process not found");
    assert!(process.kill());

    let _ = child.wait();
    std::thread::sleep(std::time::Duration::from_millis(200));
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing(),
    );
    assert!(system.process(pid).is_none());
}

#[test]
fn busy_thread_reports_cpu_usage() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = Arc::clone(&stop);
    let worker = std::thread::spawn(move || {
        while !worker_stop.load(Ordering::Relaxed) {
            std::hint::spin_loop();
        }
    });

    let pid = Pid::from_u32(std::process::id());
    let refresh_kind = ProcessRefreshKind::nothing().with_cpu();
    let mut system = System::new().expect("failed to create System");
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, refresh_kind);
    std::thread::sleep(std::time::Duration::from_millis(300));
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, refresh_kind);

    stop.store(true, Ordering::Relaxed);
    worker.join().expect("busy worker panicked");

    let cpu_usage = system
        .process(pid)
        .expect("current process not found")
        .cpu_usage();
    assert!(
        cpu_usage > 50.0,
        "busy one-thread process CPU usage was only {cpu_usage}%"
    );
}
