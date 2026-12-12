// Take a look at the license at the top of the repository in the LICENSE file.

#[cfg(all(
    target_os = "macos",
    target_arch = "aarch64",
    not(feature = "apple-sandbox")
))]
pub(crate) mod apple_silicon {
    use crate::unix::apple::CpuInner;
    use crate::unix::apple::cpu::{CpuUsage, compute_usage_of_cpu, update_cpu_usage};
    use crate::unix::apple::utils::MAIN_PORT;
    use crate::unix::sys::cpu::{CpuData, get_vendor_id_and_brand};
    use crate::unix::sys::utils::IOReleaser;
    use crate::{Cpu, CpuRefreshKind};
    use objc2_core_foundation::{CFData, CFDictionary, CFRetained, CFString, kCFAllocatorDefault};
    use objc2_io_kit::{
        IOIteratorNext, IORegistryEntryCreateCFProperty, IORegistryEntryGetName,
        IOServiceGetMatchingServices, IOServiceMatching, io_iterator_t, io_registry_entry_t,
    };
    use std::sync::Arc;

    pub(crate) enum AppleSiliconCoreType {
        Efficiency,
        Performance,
        Super,
    }

    pub(crate) fn init_cpus(
        port: libc::mach_port_t,
        cpus: &mut Vec<Cpu>,
        global_cpu: &mut CpuUsage,
        refresh_kind: CpuRefreshKind,
    ) {
        unsafe {
            let Some(matching) = IOServiceMatching(c"IOPlatformDevice".as_ptr()) else {
                sysinfo_debug!("IOServiceMatching failed. `IOPlatformDevice` not found");
                return;
            };
            let matching = CFRetained::<CFDictionary>::from(&matching);

            let mut iterator: io_iterator_t = 0;
            let ret = IOServiceGetMatchingServices(*MAIN_PORT, Some(matching), &mut iterator);
            if ret != 0 {
                sysinfo_debug!("IOServiceGetMatchingServices failed: {ret}");
                return;
            }

            let Some(iterator) = IOReleaser::new(iterator) else {
                sysinfo_debug!(
                    "IOServiceGetMatchingServices succeeded but returned invalid descriptor"
                );
                return;
            };

            while let Some(cpu) = IOReleaser::new(IOIteratorNext(iterator.inner())) {
                let entry: io_registry_entry_t = cpu.inner();

                if read_ioreg_property_string(entry, "device_type").as_deref() != Some("cpu\0") {
                    continue;
                }

                let mut buf = [0u8; 128];
                let ret = IORegistryEntryGetName(entry, &mut buf as *mut _ as _);
                if ret != 0 {
                    sysinfo_debug!("IORegistryEntryGetName failed");
                    continue;
                }
                let name = String::from_utf8_lossy(&buf)
                    .trim()
                    .trim_end_matches("\0")
                    .to_string();

                let (vendor_id, brand) = get_vendor_id_and_brand();

                let core_type = match read_ioreg_property_string(entry, "cluster-type").as_deref() {
                    Some("E\0") => AppleSiliconCoreType::Efficiency,
                    Some("P\0") => AppleSiliconCoreType::Performance,
                    Some("S\0") => AppleSiliconCoreType::Super,
                    _ => {
                        continue;
                    }
                };

                let frequency = if refresh_kind.frequency() {
                    global_cpu.frequency //TODO
                } else {
                    global_cpu.frequency
                };

                cpus.push(Cpu {
                    inner: CpuInner::new(
                        name,
                        Arc::new(CpuData::new(std::ptr::null_mut(), 0)), // mock data, overwritten in `update_cpu_usage`
                        frequency,
                        vendor_id.clone(),
                        brand.clone(),
                        core_type,
                    ),
                });
            }

            update_cpu_usage(port, global_cpu, |proc_data, cpu_info| {
                let ncpu = cpus.len();

                let mut percentage = 0f32;
                let mut offset = 0;

                for cpu in cpus {
                    cpu.inner.usage.data = proc_data.clone();
                    if refresh_kind.usage() {
                        let cpu_usage = compute_usage_of_cpu(&cpu, cpu_info, offset);
                        cpu.inner.set_cpu_usage(cpu_usage);
                        percentage += cpu.usage();
                    }

                    offset += libc::CPU_STATE_MAX as isize;
                }
                (percentage, ncpu)
            });
        }
    }

    fn read_ioreg_property_string(entry: io_registry_entry_t, key: &str) -> Option<String> {
        unsafe {
            let key = CFString::from_str(key);
            let property =
                IORegistryEntryCreateCFProperty(entry, Some(&key), kCFAllocatorDefault, 0)?;

            let data = property.downcast::<CFData>().ok()?;

            Some(String::from_utf8_lossy(data.as_bytes_unchecked()).into_owned())
        }
    }
}
#[cfg(all(
    target_os = "macos",
    target_arch = "aarch64",
    not(feature = "apple-sandbox")
))]
pub(crate) use apple_silicon::*;
