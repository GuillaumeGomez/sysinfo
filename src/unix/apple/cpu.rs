// Take a look at the license at the top of the repository in the LICENSE file.

use crate::{Cpu, CpuRefreshKind};

use crate::sys::ffi::mach_task_self;
use libc::{c_char, host_processor_info};
use std::ops::Deref;
use std::sync::Arc;
use std::time::Instant;

#[cfg(all(
    target_os = "macos",
    target_arch = "aarch64",
    not(feature = "apple-sandbox")
))]
use crate::sys::inner::cpu::apple_silicon::*;

pub(crate) struct CpusWrapper {
    pub(crate) global_cpu: CpuUsage,
    pub(crate) cpus: Vec<Cpu>,
    /// This field is needed to prevent updating when not enough time passed since last update.
    last_update: Option<Instant>,
    #[cfg(all(
        target_os = "macos",
        target_arch = "aarch64",
        not(feature = "apple-sandbox")
    ))]
    freq_reader: Option<CpuFreqReader>,
}

impl CpusWrapper {
    pub(crate) fn new() -> Self {
        Self {
            global_cpu: CpuUsage::new(),
            cpus: Vec::new(),
            last_update: None,
            #[cfg(all(
                target_os = "macos",
                target_arch = "aarch64",
                not(feature = "apple-sandbox")
            ))]
            freq_reader: None,
        }
    }

    pub(crate) fn refresh(&mut self, refresh_kind: CpuRefreshKind, port: libc::mach_port_t) {
        let need_cpu_usage_update = self
            .last_update
            .is_some_and(|last_update| last_update.elapsed() >= crate::MINIMUM_CPU_UPDATE_INTERVAL);

        let cpus = &mut self.cpus;
        if cpus.is_empty() {
            init_cpus(port, cpus, &mut self.global_cpu, refresh_kind);
            self.last_update = Some(Instant::now());
            #[cfg(all(
                target_os = "macos",
                target_arch = "aarch64",
                not(feature = "apple-sandbox")
            ))]
            {
                self.freq_reader = CpuFreqReader::new(cpus.first().map_or("", |c| c.brand()));
            }
        }
        if refresh_kind.frequency() {
            #[cfg(not(all(
                target_os = "macos",
                target_arch = "aarch64",
                not(feature = "apple-sandbox")
            )))]
            {
                let frequency =
                    unsafe { get_cpu_frequency(cpus.first().map_or("", |c| c.brand())) };
                for cpu in cpus.iter_mut() {
                    cpu.inner.frequency = frequency;
                }
            }
            #[cfg(all(
                target_os = "macos",
                target_arch = "aarch64",
                not(feature = "apple-sandbox")
            ))]
            {
                if let Some(reader) = &mut self.freq_reader {
                    cpus.sort_by_key(|c| {
                        c.inner
                            .name
                            .strip_prefix("cpu")
                            .and_then(|n| n.parse::<u32>().ok())
                    });

                    let mut frequencies = reader.read().unwrap_or_default();

                    frequencies.sort_by_key(|(name, _)| {
                        name.split_once("CPU")
                            .map(|(prefix, n)| (prefix.to_string(), n.parse::<u32>().ok()))
                    });

                    // If there are MCPU channels, MCPU is Performance and PCPU is Super.
                    let has_mcpu = frequencies.iter().any(|(name, _)| name.contains("MCPU"));
                    let iter = |kind: &str| {
                        frequencies
                            .iter()
                            .filter(|(name, _)| name.contains(kind))
                            .map(|&(_, mhz)| mhz)
                            .collect::<Vec<_>>()
                            .into_iter()
                    };

                    let mut efficiency = iter("ECPU");
                    let mut performance = iter(if has_mcpu { "MCPU" } else { "PCPU" });
                    let mut super_ = iter("PCPU");

                    for cpu in &mut *cpus {
                        let mhz = match cpu.inner.core_type {
                            AppleSiliconCoreType::Efficiency => efficiency.next(),
                            AppleSiliconCoreType::Performance => performance.next(),
                            AppleSiliconCoreType::Super => super_.next(),
                        };

                        if let Some(mhz) = mhz {
                            cpu.inner.frequency = mhz;
                        }
                    }
                }
            }
        }
        if refresh_kind.usage() && need_cpu_usage_update {
            self.last_update = Some(Instant::now());
            update_cpu_usage(port, &mut self.global_cpu, |proc_data, cpu_info| {
                let mut percentage = 0f32;
                let mut offset = 0;
                for proc_ in cpus.iter_mut() {
                    let cpu_usage = compute_usage_of_cpu(proc_, cpu_info, offset);
                    proc_.inner.update(cpu_usage, Arc::clone(&proc_data));
                    percentage += proc_.inner.cpu_usage();

                    offset += libc::CPU_STATE_MAX as isize;
                }
                (percentage, cpus.len())
            });
        }
    }
}

pub(crate) struct UnsafePtr<T>(*mut T);

unsafe impl<T> Send for UnsafePtr<T> {}
unsafe impl<T> Sync for UnsafePtr<T> {}

impl<T> Deref for UnsafePtr<T> {
    type Target = *mut T;

    fn deref(&self) -> &*mut T {
        &self.0
    }
}

pub(crate) struct CpuData {
    pub cpu_info: UnsafePtr<i32>,
    pub num_cpu_info: u32,
}

impl CpuData {
    pub fn new(cpu_info: *mut i32, num_cpu_info: u32) -> CpuData {
        CpuData {
            cpu_info: UnsafePtr(cpu_info),
            num_cpu_info,
        }
    }
}

impl Drop for CpuData {
    fn drop(&mut self) {
        if !self.cpu_info.0.is_null() {
            let prev_cpu_info_size = std::mem::size_of::<i32>() as u32 * self.num_cpu_info;
            unsafe {
                libc::vm_deallocate(
                    mach_task_self(),
                    self.cpu_info.0 as _,
                    prev_cpu_info_size as _,
                );
            }
            self.cpu_info.0 = std::ptr::null_mut();
        }
    }
}

pub(crate) struct CpuUsage {
    percent: f32,
    pub(crate) data: Arc<CpuData>,
}

impl CpuUsage {
    pub(crate) fn new() -> Self {
        Self {
            percent: 0.,
            data: Arc::new(CpuData::new(std::ptr::null_mut(), 0)),
        }
    }

    pub(crate) fn percent(&self) -> f32 {
        self.percent
    }

    pub(crate) fn set_cpu_usage(&mut self, value: f32) {
        self.percent = value;
    }
}

pub(crate) struct CpuInner {
    name: String,
    vendor_id: String,
    brand: String,
    pub(crate) usage: CpuUsage,
    pub(crate) frequency: u64,
    #[cfg(all(
        target_os = "macos",
        target_arch = "aarch64",
        not(feature = "apple-sandbox")
    ))]
    core_type: AppleSiliconCoreType,
}

impl CpuInner {
    pub(crate) fn new(
        name: String,
        cpu_data: Arc<CpuData>,
        frequency: u64,
        vendor_id: String,
        brand: String,
        #[cfg(all(
            target_os = "macos",
            target_arch = "aarch64",
            not(feature = "apple-sandbox")
        ))]
        core_type: AppleSiliconCoreType,
    ) -> Self {
        Self {
            name,
            usage: CpuUsage {
                percent: 0.,
                data: cpu_data,
            },
            frequency,
            vendor_id,
            brand,
            #[cfg(all(
                target_os = "macos",
                target_arch = "aarch64",
                not(feature = "apple-sandbox")
            ))]
            core_type,
        }
    }

    pub(crate) fn set_cpu_usage(&mut self, cpu_usage: f32) {
        self.usage.set_cpu_usage(cpu_usage);
    }

    pub(crate) fn update(&mut self, cpu_usage: f32, cpu_data: Arc<CpuData>) {
        self.usage.percent = cpu_usage;
        self.usage.data = cpu_data;
    }

    pub(crate) fn data(&self) -> Arc<CpuData> {
        Arc::clone(&self.usage.data)
    }

    pub(crate) fn cpu_usage(&self) -> f32 {
        self.usage.percent()
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn frequency(&self) -> u64 {
        self.frequency
    }

    pub(crate) fn vendor_id(&self) -> &str {
        &self.vendor_id
    }

    pub(crate) fn brand(&self) -> &str {
        &self.brand
    }
}

#[cfg(not(all(
    target_os = "macos",
    target_arch = "aarch64",
    not(feature = "apple-sandbox")
)))]
pub(crate) unsafe fn get_cpu_frequency(#[allow(unused_variables)] brand: &str) -> u64 {
    let mut speed: u64 = 0;
    let mut len = std::mem::size_of::<u64>();
    if unsafe {
        libc::sysctlbyname(
            "hw.cpufrequency".as_ptr() as *const _,
            &mut speed as *mut _ as _,
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } == 0
    {
        return speed / 1_000_000;
    }

    0
}

#[inline]
fn get_in_use(cpu_info: *mut i32, offset: isize) -> i64 {
    unsafe {
        let user = *cpu_info.offset(offset + libc::CPU_STATE_USER as isize) as i64;
        let system = *cpu_info.offset(offset + libc::CPU_STATE_SYSTEM as isize) as i64;
        let nice = *cpu_info.offset(offset + libc::CPU_STATE_NICE as isize) as i64;

        user.saturating_add(system).saturating_add(nice)
    }
}

#[inline]
fn get_idle(cpu_info: *mut i32, offset: isize) -> i32 {
    unsafe { *cpu_info.offset(offset + libc::CPU_STATE_IDLE as isize) }
}

pub(crate) fn compute_usage_of_cpu(proc_: &Cpu, cpu_info: *mut i32, offset: isize) -> f32 {
    let old_cpu_info = proc_.inner.data().cpu_info.0;

    // In case we are initializing cpus, there is no "old value" yet.
    let (in_use, idle) = if std::ptr::eq(old_cpu_info, cpu_info) {
        (get_in_use(cpu_info, offset), get_idle(cpu_info, offset))
    } else {
        let new_in_use = get_in_use(cpu_info, offset);
        let old_in_use = get_in_use(old_cpu_info, offset);

        let new_idle = get_idle(cpu_info, offset);
        let old_idle = get_idle(old_cpu_info, offset);

        (
            new_in_use.saturating_sub(old_in_use),
            new_idle.saturating_sub(old_idle) as _,
        )
    };
    let total = in_use.saturating_add(idle as _);
    let usage = (in_use as f32 / total as f32) * 100.;
    if usage.is_nan() {
        // If divided by zero, avoid returning a NaN
        0.
    } else {
        usage
    }
}

pub(crate) fn update_cpu_usage<F: FnOnce(Arc<CpuData>, *mut i32) -> (f32, usize)>(
    port: libc::mach_port_t,
    global_cpu: &mut CpuUsage,
    f: F,
) {
    let mut num_cpu_u = 0u32;
    let mut cpu_info: *mut i32 = std::ptr::null_mut();
    let mut num_cpu_info = 0u32;

    let mut total_cpu_usage = 0f32;

    unsafe {
        if host_processor_info(
            port,
            libc::PROCESSOR_CPU_LOAD_INFO,
            &mut num_cpu_u as *mut u32,
            &mut cpu_info as *mut *mut i32,
            &mut num_cpu_info as *mut u32,
        ) == libc::KERN_SUCCESS
        {
            let (total_percentage, len) =
                f(Arc::new(CpuData::new(cpu_info, num_cpu_info)), cpu_info);
            total_cpu_usage = total_percentage / len as f32;
        }
        global_cpu.set_cpu_usage(total_cpu_usage);
    }
}

#[cfg(not(all(
    target_os = "macos",
    target_arch = "aarch64",
    not(feature = "apple-sandbox")
)))]
pub(crate) fn init_cpus(
    port: libc::mach_port_t,
    cpus: &mut Vec<Cpu>,
    global_cpu: &mut CpuUsage,
    refresh_kind: CpuRefreshKind,
) {
    let mut num_cpu = 0;
    let mut mib = [libc::CTL_HW as _, libc::HW_NCPU as _];

    let (vendor_id, brand) = get_vendor_id_and_brand();

    unsafe {
        if !crate::sys::utils::get_sys_value(
            std::mem::size_of::<u32>(),
            &mut num_cpu as *mut _ as *mut _,
            &mut mib,
        ) {
            num_cpu = 1;
        }
    }
    update_cpu_usage(port, global_cpu, |proc_data, cpu_info| {
        let mut percentage = 0f32;
        let mut offset = 0;
        for i in 0..num_cpu {
            let mut cpu = Cpu {
                inner: CpuInner::new(
                    format!("{}", i + 1),
                    Arc::clone(&proc_data),
                    0,
                    vendor_id.clone(),
                    brand.clone(),
                ),
            };
            if refresh_kind.usage() {
                let cpu_usage = compute_usage_of_cpu(&cpu, cpu_info, offset);
                cpu.inner.set_cpu_usage(cpu_usage);
                percentage += cpu.usage();
            }
            cpus.push(cpu);

            offset += libc::CPU_STATE_MAX as isize;
        }
        (percentage, cpus.len())
    });
}

pub(crate) fn get_sysctl_str(s: &[u8]) -> Option<String> {
    let mut len = 0;

    unsafe {
        libc::sysctlbyname(
            s.as_ptr() as *const c_char,
            std::ptr::null_mut(),
            &mut len,
            std::ptr::null_mut(),
            0,
        );
        if len > 0 {
            let mut buf = Vec::with_capacity(len);
            libc::sysctlbyname(
                s.as_ptr() as *const c_char,
                buf.as_mut_ptr() as _,
                &mut len,
                std::ptr::null_mut(),
                0,
            );
            if len > 0 {
                buf.set_len(len);
                while buf.last() == Some(&b'\0') {
                    buf.pop();
                }
                return String::from_utf8(buf).ok();
            }
        }
        None
    }
}

pub(crate) fn get_vendor_id_and_brand() -> (String, String) {
    // On apple M1, `sysctl machdep.cpu.vendor` returns "", so fallback to "Apple" if the result
    // is empty.
    let vendor = get_sysctl_str(b"machdep.cpu.vendor\0").unwrap_or_else(|| "Apple".to_owned());

    if let Some(brand) = get_sysctl_str(b"machdep.cpu.brand_string\0") {
        return (vendor, brand);
    }
    let full_brand = get_sysctl_str(b"hw.machine\0").unwrap_or_default();
    // This is a fallback when the `sysctl` to get the CPU brand returns an empty string.
    let mut iter = full_brand.split(',');
    let brand = match (iter.next().unwrap_or(""), iter.next()) {
        ("iPhone1", Some("1" | "2")) => "S5L8900",
        ("iPhone2", Some("1")) => "S5L8920",
        ("iPhone3", Some("1" | "2" | "3")) => "A4",
        ("iPhone4", Some("1" | "2")) => "A5",
        ("iPhone5", Some("1" | "2")) => "A6",
        ("iPhone5", Some("3" | "4")) => "A6",
        ("iPhone6", Some("1" | "2")) => "A7",
        ("iPhone7", Some("1" | "2")) => "A8",
        ("iPhone8", Some("1" | "2" | "4")) => "A9",
        ("iPhone9", Some("1" | "2" | "3" | "4")) => "A10 Fusion",
        ("iPhone10", Some("1" | "2" | "3" | "4" | "5" | "6")) => "A11 Bionic",
        ("iPhone11", Some("1" | "2" | "4" | "6" | "8")) => "A12 Bionic",
        ("iPhone12", Some("1" | "3" | "5" | "8")) => "A13 Bionic",
        ("iPhone13", Some("1" | "2" | "3" | "4")) => "A14 Bionic",
        ("iPhone14", Some("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8")) => "A15 Bionic",
        ("iPhone15", Some("2" | "3" | "4" | "5")) => "A16 Bionic",
        ("iPhone16", Some("1" | "2")) => "A17 Pro",
        ("iPhone17", Some("1" | "2")) => "A18 Pro",
        ("iPhone17", Some("3" | "4")) => "A18",
        ("iPad1", Some("1" | "2")) => "A4",
        ("iPad2", Some("1" | "2" | "3" | "4" | "5" | "6" | "7")) => "A5",
        ("iPad3", Some("1" | "2" | "3")) => "A5X",
        ("iPad3", Some("4" | "5" | "6")) => "A6X",
        ("iPad4", Some("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")) => "A7",
        ("iPad5", Some("1" | "2")) => "A8",
        ("iPad5", Some("3" | "4")) => "A8X",
        ("iPad6", Some("3" | "4" | "7" | "8")) => "A9X",
        ("iPad6", Some("11" | "12")) => "A9",
        ("iPad7", Some("1" | "2" | "3" | "4")) => "A10X Fusion",
        ("iPad7", Some("5" | "6" | "11" | "12")) => "A10 Fusion",
        ("iPad8", Some("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8")) => "A12X Bionic",
        ("iPad8", Some("9" | "10" | "11" | "12")) => "A12Z Bionic",
        ("iPad11", Some("1" | "2" | "3" | "4" | "6" | "7")) => "A12 Bionic",
        ("iPad12", Some("1" | "2")) => "A13 Bionic",
        ("iPad13", Some("1" | "2" | "18" | "19")) => "A14 Bionic",
        ("iPad13", Some("4" | "5" | "6" | "7" | "8" | "9" | "10" | "11" | "16" | "17")) => "M1",
        ("iPad14", Some("1" | "2")) => "A15 Bionic",
        ("iPad14", Some("3" | "4" | "5" | "6" | "10" | "11")) => "M2",
        ("iPad14", Some("8" | "9")) => "M1",
        ("iPad16", Some("3" | "4" | "5" | "6")) => "M3",
        _ => "unknown",
    };
    (vendor, brand.to_string())
}

#[cfg(test)]
mod test {
    use crate::*;
    use std::process::Command;

    #[test]
    fn check_vendor_and_brand() {
        let child = Command::new("sysctl")
            .arg("-a")
            .output()
            .expect("Failed to start command...");

        assert!(child.status.success());
        let stdout = String::from_utf8(child.stdout).expect("Not valid UTF8");

        let sys = System::new_with_specifics(
            crate::RefreshKind::nothing().with_cpu(CpuRefreshKind::nothing().with_usage()),
        )
        .unwrap();
        let cpus = sys.cpus();
        assert!(!cpus.is_empty(), "no CPU found");
        if let Some(line) = stdout.lines().find(|l| l.contains("machdep.cpu.vendor")) {
            let sysctl_value = line.split(':').nth(1).unwrap();
            assert_eq!(cpus[0].vendor_id(), sysctl_value.trim());
        }
        if let Some(line) = stdout
            .lines()
            .find(|l| l.contains("machdep.cpu.brand_string"))
        {
            let sysctl_value = line.split(':').nth(1).unwrap();
            assert_eq!(cpus[0].brand(), sysctl_value.trim());
        }
    }
}
