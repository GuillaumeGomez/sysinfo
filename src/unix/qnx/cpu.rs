// Take a look at the license at the top of the repository in the LICENSE file.

use crate::{Cpu, CpuRefreshKind};

use std::mem::size_of;
use std::ptr;

use super::ffi;
use super::system::{cpu_count, syspage_string};

use libc::{O_CLOEXEC, O_RDONLY, c_void, close, open, timespec};

pub(crate) struct CpusWrapper {
    pub(crate) global_cpu_usage: f32,
    pub(crate) cpus: Vec<Cpu>,
    got_cpu_frequency: bool,
    nb_cpus: usize,
    procnto_fd: libc::c_int,
    idle_samples: Vec<CpuSample>,
}

#[derive(Clone, Copy, Default)]
struct CpuSample {
    idle_time_ns: u64,
    wall_time_ns: u64,
    initialized: bool,
}

impl CpusWrapper {
    pub(crate) fn new() -> Self {
        let nb_cpus = cpu_count();
        Self {
            global_cpu_usage: 0.,
            cpus: Vec::with_capacity(nb_cpus),
            got_cpu_frequency: false,
            nb_cpus,
            procnto_fd: -1,
            idle_samples: vec![CpuSample::default(); nb_cpus],
        }
    }

    pub(crate) fn refresh(&mut self, refresh_kind: CpuRefreshKind) {
        if self.cpus.is_empty() {
            for position in 0..self.nb_cpus {
                let frequency = if refresh_kind.frequency() {
                    unsafe { cpu_frequency(position) }
                } else {
                    0
                };
                let brand = unsafe { cpu_brand(position) }.unwrap_or_default();
                self.cpus.push(Cpu {
                    inner: CpuInner::new(
                        format!("cpu {position}"),
                        cpu_vendor_id(),
                        brand,
                        frequency,
                    ),
                });
            }
            self.got_cpu_frequency = refresh_kind.frequency();
        } else if refresh_kind.frequency() && !self.got_cpu_frequency {
            for (position, cpu) in self.cpus.iter_mut().enumerate() {
                unsafe {
                    cpu.inner.frequency = cpu_frequency(position);
                }
            }
            self.got_cpu_frequency = true;
        }
        if refresh_kind.usage() {
            self.refresh_cpu_usage();
        }
    }

    fn refresh_cpu_usage(&mut self) {
        if self.procnto_fd < 0 {
            self.procnto_fd = unsafe { open(c"/proc/1/ctl".as_ptr(), O_RDONLY | O_CLOEXEC) };
            if self.procnto_fd < 0 {
                return;
            }
        }
        let Some(now) = monotonic_time_ns() else {
            return;
        };

        let idle_times = (0..self.cpus.len())
            .map(|position| self.read_idle_time(position))
            .collect::<Vec<_>>();
        if idle_times.iter().any(Option::is_none) {
            return;
        }

        let mut total_usage = 0_f32;
        let mut measured_cpus = 0_usize;
        for (position, cpu) in self.cpus.iter_mut().enumerate() {
            let Some(idle_time) = idle_times[position] else {
                continue;
            };
            let sample = &mut self.idle_samples[position];
            if sample.initialized {
                let idle_delta = idle_time.saturating_sub(sample.idle_time_ns);
                let wall_delta = now.saturating_sub(sample.wall_time_ns);
                if wall_delta != 0 {
                    let idle_percent = idle_delta as f32 / wall_delta as f32 * 100.;
                    let usage = (100. - idle_percent).clamp(0., 100.);
                    cpu.inner.cpu_usage = usage;
                    total_usage += usage;
                    measured_cpus += 1;
                }
            }
            sample.idle_time_ns = idle_time;
            sample.wall_time_ns = now;
            sample.initialized = true;
        }
        if measured_cpus != 0 {
            self.global_cpu_usage = total_usage / measured_cpus as f32;
        }
    }

    fn read_idle_time(&self, cpu: usize) -> Option<u64> {
        // procnto's per-CPU idle threads are pid 1, tids cpu + 1.
        let mut status = ffi::ProcfsStatus::new(cpu as i32 + 1);
        let result = unsafe {
            ffi::devctl(
                self.procnto_fd,
                ffi::DCMD_PROC_TIDSTATUS,
                (&mut status as *mut ffi::ProcfsStatus).cast::<c_void>(),
                size_of::<ffi::ProcfsStatus>(),
                ptr::null_mut(),
            )
        };
        (result == 0 && status.tid() == cpu as i32 + 1).then(|| status.sutime())
    }
}

impl Drop for CpusWrapper {
    fn drop(&mut self) {
        if self.procnto_fd >= 0 {
            unsafe {
                close(self.procnto_fd);
            }
        }
    }
}

pub(crate) struct CpuInner {
    pub(crate) cpu_usage: f32,
    name: String,
    pub(crate) vendor_id: String,
    pub(crate) brand: String,
    pub(crate) frequency: u64,
}

impl CpuInner {
    pub(crate) fn new(name: String, vendor_id: String, brand: String, frequency: u64) -> Self {
        Self {
            cpu_usage: 0.,
            name,
            vendor_id,
            brand,
            frequency,
        }
    }

    pub(crate) fn cpu_usage(&self) -> f32 {
        self.cpu_usage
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

fn cpu_vendor_id() -> String {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        let result = core::arch::x86_64::__cpuid(0);
        let mut bytes = Vec::with_capacity(12);
        bytes.extend_from_slice(&result.ebx.to_ne_bytes());
        bytes.extend_from_slice(&result.edx.to_ne_bytes());
        bytes.extend_from_slice(&result.ecx.to_ne_bytes());
        return String::from_utf8_lossy(&bytes)
            .trim_end_matches('\0')
            .to_owned();
    }
    #[cfg(not(target_arch = "x86_64"))]
    String::new()
}

unsafe fn cpu_frequency(cpu: usize) -> u64 {
    unsafe {
        let Some(syspage) = ffi::syspage() else {
            return 0;
        };
        let Some(cpuinfo) = ffi::cpuinfo_array(syspage) else {
            return 0;
        };
        let Some(entry) = cpuinfo.entry(cpu) else {
            return 0;
        };
        u64::from(ffi::read_u32_at(entry, ffi::CpuinfoOffsets::SPEED))
    }
}

unsafe fn cpu_brand(cpu: usize) -> Option<String> {
    unsafe {
        let syspage = ffi::syspage()?;
        let cpuinfo = ffi::cpuinfo_array(syspage)?;
        let entry = cpuinfo.entry(cpu)?;
        let name_offset = ffi::read_u16_at(entry, ffi::CpuinfoOffsets::NAME);
        syspage_string(syspage, name_offset)
    }
}

fn monotonic_time_ns() -> Option<u64> {
    unsafe {
        let mut time = timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        if libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) != 0 {
            return None;
        }
        Some((time.tv_sec as u64).saturating_mul(1_000_000_000) + time.tv_nsec as u64)
    }
}
