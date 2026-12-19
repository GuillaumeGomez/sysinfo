// Take a look at the license at the top of the repository in the LICENSE file.

#![cfg(feature = "system")]

// This test is used to ensure that the CPUs are not loaded by default.
#[test]
fn test_cpu() {
    let Ok(mut s) = sysinfo::System::new() else {
        return;
    };
    assert!(s.cpus().is_empty());

    s.refresh_cpu_all();
    assert!(!s.cpus().is_empty());

    let s = sysinfo::System::new_all().unwrap();
    assert!(!s.cpus().is_empty());

    assert!(!s.cpus()[0].brand().chars().any(|c| c == '\0'));

    if !cfg!(target_os = "freebsd") {
        // This information is currently not retrieved on freebsd...
        assert!(s.cpus().iter().any(|c| !c.brand().is_empty()));
    }
    assert!(s.cpus().iter().any(|c| !c.vendor_id().is_empty()));
}

#[test]
fn test_physical_core_numbers() {
    if sysinfo::System::new().is_ok() {
        let count = sysinfo::System::physical_core_count();
        assert!(count.is_ok());
        assert!(count.unwrap() > 0);
    }
}

#[test]
fn test_too_rapid_cpu_refresh() {
    let Ok(mut s) = sysinfo::System::new() else {
        return;
    };
    assert!(s.cpus().is_empty());

    s.refresh_cpu_all();
    s.refresh_cpu_all();

    assert!(s.cpus().iter().any(|c| !c.usage().is_nan()));
}

#[test]
fn test_cpu_max_frequency() {
    let Ok(mut s) = sysinfo::System::new() else {
        return;
    };
    s.refresh_cpu_specifics(sysinfo::CpuRefreshKind::nothing());
    for cpu in s.cpus() {
        assert_eq!(cpu.frequency(), 0);
        assert_eq!(cpu.max_frequency(), 0);
    }

    s.refresh_cpu_specifics(sysinfo::CpuRefreshKind::nothing().with_frequency());
    assert!(!s.cpus().is_empty());
    #[cfg(target_os = "linux")]
    for (index, cpu) in s.cpus().iter().enumerate() {
        let path = format!("/sys/devices/system/cpu/cpu{index}/cpufreq/cpuinfo_max_freq");
        let expected = std::fs::read_to_string(&path)
            .ok()
            .and_then(|data| data.trim().parse::<u64>().ok())
            .map(|freq| freq / 1000)
            .unwrap_or(0);
        assert_eq!(cpu.max_frequency(), expected, "mismatch for {path}");
    }
}
