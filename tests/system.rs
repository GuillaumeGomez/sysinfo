// Take a look at the license at the top of the repository in the LICENSE file.

#![cfg(feature = "system")]
#![allow(clippy::assertions_on_constants)]

use sysinfo::{ProcessesToUpdate, System};

#[cfg(target_os = "illumos")]
#[test]
fn check_smbios_apis_are_supported() {
    use sysinfo::{Error, Motherboard, Product};

    assert!(!matches!(Product::name(), Err(Error::Unsupported)));
    assert!(!matches!(Motherboard::new(), Err(Error::Unsupported)));
}

#[test]
fn test_refresh_system() {
    let Ok(mut sys) = System::new() else { return };
    sys.refresh_memory();
    sys.refresh_cpu_usage();
    assert!(sys.total_memory() != 0);
    assert!(sys.free_memory() != 0);
    assert!(sys.total_memory() >= sys.free_memory());
    assert!(sys.total_swap() >= sys.free_swap());
}

#[test]
fn test_refresh_process() {
    let Ok(mut sys) = System::new() else { return };
    assert!(sys.processes().is_empty(), "no process should be listed!");
    // We don't want to test on unsupported systems.

    if cfg!(not(feature = "apple-sandbox")) {
        assert_eq!(
            sys.refresh_processes(
                ProcessesToUpdate::Some(&[
                    sysinfo::get_current_pid().expect("failed to get current pid")
                ]),
                false
            ),
            1,
            "process not listed",
        );
        // Ensure that the process was really added to the list!
        assert!(
            sys.process(sysinfo::get_current_pid().expect("failed to get current pid"))
                .is_some()
        );
    }
}

#[test]
fn test_get_process() {
    let Ok(mut sys) = System::new() else { return };
    sys.refresh_processes(ProcessesToUpdate::All, false);
    let current_pid = match sysinfo::get_current_pid() {
        Ok(pid) => pid,
        _ => panic!("get_current_pid should work!"),
    };
    if let Some(p) = sys.process(current_pid) {
        assert!(p.memory() > 0);
    }
}

#[test]
fn check_if_send_and_sync() {
    trait Foo {
        fn foo(&self) {}
    }
    impl<T> Foo for T where T: Send {}

    trait Bar {
        fn bar(&self) {}
    }

    impl<T> Bar for T where T: Sync {}

    let Ok(mut sys) = System::new() else { return };
    sys.refresh_processes(ProcessesToUpdate::All, false);
    let current_pid = match sysinfo::get_current_pid() {
        Ok(pid) => pid,
        _ => {
            panic!("get_current_pid should work!");
        }
    };
    if let Some(p) = sys.process(current_pid) {
        p.foo(); // If this doesn't compile, it'll simply mean that the Process type
        // doesn't implement the Send trait.
        p.bar(); // If this doesn't compile, it'll simply mean that the Process type
    }
}

#[test]
fn check_hostname_has_no_nuls() {
    if let Ok(hostname) = System::host_name() {
        assert!(!hostname.contains('\u{0}'))
    }
}

#[test]
fn check_uptime() {
    if System::new().is_ok() {
        let uptime = System::uptime();
        std::thread::sleep(std::time::Duration::from_millis(1000));
        let new_uptime = System::uptime().unwrap();
        assert!(uptime.unwrap() < new_uptime);
    }
}

#[test]
fn check_boot_time() {
    if System::new().is_ok() {
        assert_ne!(System::boot_time().unwrap(), 0);
    }
}

// This test is used to ensure that the CPU usage computation isn't completely going off
// when refreshing it too frequently (ie, multiple times in a row in a very small interval).
#[test]
fn test_consecutive_cpu_usage_update() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;
    use sysinfo::{Pid, ProcessRefreshKind};

    if std::env::var("NETBSD_CI").is_ok() {
        // FIXME
        return;
    }

    let Ok(mut sys) = System::new_all() else {
        return;
    };
    assert!(!sys.cpus().is_empty());
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_cpu(),
    );

    let stop = Arc::new(AtomicBool::new(false));
    // Spawning a few threads to ensure that it will actually have an impact on the CPU usage.
    for it in 0..sys.cpus().len() / 2 + 1 {
        let stop_c = Arc::clone(&stop);
        std::thread::spawn(move || {
            while !stop_c.load(Ordering::Relaxed) {
                if it != 0 {
                    // The first thread runs at 100% to be sure it'll be noticeable.
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        });
    }

    let mut pids = sys.processes().keys().copied().take(2).collect::<Vec<_>>();
    let pid = std::process::id();
    pids.push(Pid::from_u32(pid));
    assert_eq!(pids.len(), 3);

    for it in 0..3 {
        std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL + Duration::from_millis(1));
        for pid in &pids {
            sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&[*pid]),
                true,
                ProcessRefreshKind::nothing().with_cpu(),
            );
        }
        // To ensure that Linux doesn't give too high numbers.
        assert!(
            sys.process(pids[2]).unwrap().cpu_usage() < sys.cpus().len() as f32 * 100.,
            "using ALL CPU: failed at iteration {it}",
        );
        // To ensure it's not 0 either.
        assert!(
            sys.process(pids[2]).unwrap().cpu_usage() > 0.,
            "using NO CPU: failed at iteration {it}",
        );
    }
    stop.store(true, Ordering::Relaxed);
}

#[test]
fn test_refresh_memory() {
    // CI might not have swap, to prevent this test to fail, we disable some checks in
    // this case.
    fn has_swap() -> bool {
        if cfg!(target_os = "macos") {
            // SWAP can be 0 on macOS.
            return false;
        } else if !cfg!(any(target_os = "linux", target_os = "android")) {
            return true;
        }
        std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with("SwapTotal:"))
                    .and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
            })
            .is_some_and(|bytes| bytes != 0)
    }

    // On linux, since it's the same file, memory information are always retrieved.
    let is_linux = cfg!(any(target_os = "linux", target_os = "android"));
    let has_swap = has_swap();
    let Ok(mut s) = System::new() else { return };
    assert_eq!(s.total_memory(), 0);
    assert_eq!(s.free_memory(), 0);

    s.refresh_memory_specifics(sysinfo::MemoryRefreshKind::nothing().with_ram());
    assert_ne!(s.total_memory(), 0);
    assert_ne!(s.free_memory(), 0);

    if is_linux && has_swap {
        assert_ne!(s.total_swap(), 0);
        assert_ne!(s.free_swap(), 0);
    } else {
        assert_eq!(s.total_swap(), 0);
        assert_eq!(s.free_swap(), 0);
    }

    let mut s = System::new().unwrap();
    assert_eq!(s.total_swap(), 0);
    assert_eq!(s.free_swap(), 0);

    if std::env::var("APPLE_CI").is_ok() {
        // Apparently there is no swap for macOS in CIs so can't run further than this point.
        return;
    }

    s.refresh_memory_specifics(sysinfo::MemoryRefreshKind::nothing().with_swap());

    if has_swap {
        assert_ne!(s.total_swap(), 0);
        assert_ne!(s.free_swap(), 0);
    }

    if is_linux {
        assert_ne!(s.total_memory(), 0);
        assert_ne!(s.free_memory(), 0);
    } else {
        assert_eq!(s.total_memory(), 0);
        assert_eq!(s.free_memory(), 0);
    }

    let mut s = System::new().unwrap();
    s.refresh_memory();
    if has_swap {
        assert_ne!(s.total_swap(), 0);
        assert_ne!(s.free_swap(), 0);
    }
    assert_ne!(s.total_memory(), 0);
    assert_ne!(s.free_memory(), 0);
}

#[test]
#[cfg(feature = "multithread")]
fn same_pid_multithreaded_refresh() {
    use sysinfo::{ProcessRefreshKind, System, UpdateKind};

    let Ok(mut system) = System::new() else {
        return;
    };
    let pid = sysinfo::get_current_pid().expect("failed to get current pid");
    let kind = ProcessRefreshKind::nothing()
        .with_cmd(UpdateKind::Always)
        .with_environ(UpdateKind::Always);
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), false, kind);
    let pids = vec![pid; 20000];
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), false, kind);
}
