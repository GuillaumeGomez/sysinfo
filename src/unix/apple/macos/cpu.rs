// Take a look at the license at the top of the repository in the LICENSE file.

#[cfg(all(
    target_os = "macos",
    target_arch = "aarch64",
    not(feature = "apple-sandbox")
))]
pub(crate) mod apple_silicon {
    use crate::sys::cpu::{
        CpuData, CpuUsage, compute_usage_of_cpu, get_vendor_id_and_brand, update_cpu_usage,
    };
    use crate::sys::inner::ffi::{
        IOReportChannelGetChannelName, IOReportChannelGetGroup, IOReportCopyChannelsInGroup,
        IOReportCreateSamples, IOReportCreateSamplesDelta, IOReportCreateSubscription,
        IOReportMergeChannels, IOReportStateGetCount, IOReportStateGetNameForIndex,
        IOReportStateGetResidency,
    };
    use crate::sys::utils::{IOReleaser, MAIN_PORT};
    use crate::{Cpu, CpuInner, CpuRefreshKind};

    use objc2_core_foundation::{
        CFArray, CFData, CFDictionary, CFMutableDictionary, CFRetained, CFString, CFType,
        kCFAllocatorDefault,
    };
    use objc2_io_kit::{
        IOIteratorNext, IORegistryEntryCreateCFProperty, IORegistryEntryGetName,
        IOServiceGetMatchingServices, IOServiceMatching, IOServiceNameMatching, io_iterator_t,
        io_registry_entry_t,
    };
    use std::ptr::NonNull;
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

                cpus.push(Cpu {
                    inner: CpuInner::new(
                        name,
                        Arc::new(CpuData::new(std::ptr::null_mut(), 0)), // mock data, overwritten in `update_cpu_usage`
                        0,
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
                        let cpu_usage = compute_usage_of_cpu(cpu, cpu_info, offset);
                        cpu.inner.set_cpu_usage(cpu_usage);
                        percentage += cpu.usage();
                    }

                    offset += libc::CPU_STATE_MAX as isize;
                }
                (percentage, ncpu)
            });
        }
    }

    // TODO: figure out whether it is safe to impl Send + Sync
    pub(crate) struct CpuFreqReader {
        subscription: NonNull<std::ffi::c_void>,
        channels: CFRetained<CFMutableDictionary>,
        previous: Option<CFRetained<CFDictionary>>,
        generation: u32,
    }

    impl Drop for CpuFreqReader {
        fn drop(&mut self) {
            unsafe {
                // `objc2` does not expose `CFRelease`, so we use `CFRetained` to release it.
                CFRetained::<CFType>::from_raw(self.subscription.cast());
            }
        }
    }

    impl CpuFreqReader {
        // Based on https://github.com/exelban/stats/blob/fc3033afe6ea9e746048c7d903c325db78772136/Modules/CPU/readers.swift
        pub(crate) fn new(brand: &str) -> Option<Self> {
            unsafe {
                let generation: u32 = brand
                    .split_whitespace()
                    .find_map(|word| word.strip_prefix('M')?.parse().ok())
                    .unwrap_or(0);

                // getChannels()
                let mut channels = Vec::new();
                for sname in [
                    "CPU Complex Performance States",
                    "CPU Core Performance States",
                ] {
                    let channel = IOReportCopyChannelsInGroup(
                        Some(&CFString::from_str("CPU Stats")),
                        Some(&CFString::from_str(sname)),
                        0,
                        0,
                        0,
                    )?;
                    channels.push(channel);
                }

                let chan = channels.first()?;
                for channel in channels.iter().skip(1) {
                    IOReportMergeChannels(chan, channel, None);
                }

                let size = chan.count();
                let channels =
                    CFMutableDictionary::new_copy(kCFAllocatorDefault, size, Some(chan))?;
                if !channels
                    .cast_unchecked::<CFString, CFType>()
                    .contains_key(&CFString::from_str("IOReportChannels"))
                {
                    return None;
                }

                // setup()
                let mut dict: Option<NonNull<CFMutableDictionary>> = None;
                let subscription =
                    IOReportCreateSubscription(std::ptr::null_mut(), &channels, &mut dict, 0, None);
                std::mem::drop(dict.map(|v| CFRetained::from_raw(v)));

                Some(Self {
                    subscription: NonNull::new(subscription.cast_mut())?,
                    channels,
                    previous: None,
                    generation,
                })
            }
        }

        // Based on https://github.com/exelban/stats/blob/fc3033afe6ea9e746048c7d903c325db78772136/Modules/CPU/readers.swift
        pub(crate) fn read(&mut self) -> Option<Vec<(String, u64)>> {
            unsafe {
                let tables = frequency_tables(self.generation);

                // getSamples()
                let current =
                    IOReportCreateSamples(self.subscription.as_ptr(), &self.channels, None)?;
                let Some(previous) = self.previous.as_ref() else {
                    self.previous = Some(current);
                    return None;
                };
                let delta = IOReportCreateSamplesDelta(previous, &current, None)?;

                // collectIOSamples()
                let items = delta
                    .cast_unchecked::<CFString, CFType>()
                    .get(&CFString::from_str("IOReportChannels"))?
                    .downcast::<CFArray>()
                    .ok()?;

                let mut cores = Vec::new();

                for item in items.cast_unchecked().iter() {
                    // read()
                    let Some(group) = IOReportChannelGetGroup(&item) else {
                        continue;
                    };
                    if group.to_string() != "CPU Stats" {
                        continue;
                    }

                    let Some(channel) = IOReportChannelGetChannelName(&item) else {
                        continue;
                    };
                    let channel = channel.to_string();

                    let table_index = if channel.contains("ECPU") {
                        0
                    } else if channel.contains("MCPU")
                        || (self.generation < 5 && channel.contains("PCPU"))
                    {
                        1
                    } else if channel.contains("PCPU") {
                        2
                    } else {
                        continue;
                    };

                    // skip cluster values
                    if channel
                        .split_once("CPU")
                        .and_then(|(_, num)| num.parse::<u32>().ok())
                        .is_none()
                    {
                        continue;
                    }

                    let freqs = &tables[table_index];
                    let count = IOReportStateGetCount(&item);

                    // calculateFrequencies()

                    // skip idle time
                    let Some(offset) = (0..count).find(|&i| {
                        IOReportStateGetNameForIndex(&item, i).is_some_and(|s| {
                            !matches!(s.to_string().as_str(), "IDLE" | "DOWN" | "OFF")
                        })
                    }) else {
                        continue;
                    };
                    if (count - offset) as usize != freqs.len() {
                        continue;
                    }

                    let mut total = 0.0;
                    let mut weighted = 0.0;
                    for (i, &freq) in (offset..count).zip(freqs) {
                        let residency = IOReportStateGetResidency(&item, i) as f64;
                        total += residency;
                        weighted += residency * freq as f64;
                    }

                    let mhz = if total > 0.0 {
                        (weighted / total).round() as u64
                    } else {
                        freqs.iter().copied().min().unwrap_or(0) // fully idle, return min frequency
                    };
                    cores.push((channel, mhz));
                }

                Some(cores)
            }
        }
    }

    // Based on https://github.com/exelban/stats/blob/fc3033afe6ea9e746048c7d903c325db78772136/Kit/plugins/SystemKit.swift#L524
    // getFrequencies()
    fn frequency_tables(generation: u32) -> [Vec<u64>; 3] {
        unsafe {
            let keys = if generation < 5 {
                ["voltage-states1-sram", "voltage-states5-sram", ""]
            } else {
                [
                    "voltage-states1-sram",
                    "voltage-states22-sram",
                    "voltage-states5-sram",
                ]
            };
            let mut tables: [Vec<u64>; 3] = Default::default();

            for name in [c"pmgr", c"pmgr-child"] {
                let Some(matching) = IOServiceNameMatching(name.as_ptr()) else {
                    continue;
                };
                let matching = CFRetained::<CFDictionary>::from(&matching);

                let mut iterator = 0;
                let ret = IOServiceGetMatchingServices(*MAIN_PORT, Some(matching), &mut iterator);
                if ret != 0 {
                    continue;
                }

                let Some(iterator) = IOReleaser::new(iterator) else {
                    sysinfo_debug!(
                        "IOServiceGetMatchingServices succeeded but returned invalid descriptor"
                    );
                    continue;
                };

                while let Some(entry) = IOReleaser::new(IOIteratorNext(iterator.inner())) {
                    for (table, key) in tables.iter_mut().zip(keys) {
                        let key = CFString::from_static_str(key);
                        let data =
                            IORegistryEntryCreateCFProperty(entry.inner(), Some(&key), None, 0)
                                .and_then(|value| value.downcast::<CFData>().ok());

                        if let Some(data) = data {
                            *table = data
                                .to_vec()
                                .as_chunks::<8>()
                                .0
                                .iter()
                                .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]) as u64)
                                .map(|f| {
                                    // M1-M3 use Hz, later models use kHz
                                    if generation < 4 {
                                        f / 1_000_000
                                    } else {
                                        f / 1_000
                                    }
                                })
                                .collect();
                        }
                    }
                }
            }

            if tables[1].is_empty() {
                sysinfo_debug!(
                    "`voltage-states22-sram` table not found, falling back to voltage-states5-sram"
                );
                tables[1] = tables[2].clone();
            }
            tables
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
