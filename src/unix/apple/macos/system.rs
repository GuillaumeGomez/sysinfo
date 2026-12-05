// Take a look at the license at the top of the repository in the LICENSE file.

#[allow(deprecated)]
pub(crate) fn timebase_to_ms() -> f64 {
    let mut info = libc::mach_timebase_info_data_t { numer: 0, denom: 0 };
    if unsafe { libc::mach_timebase_info(&mut info) } != libc::KERN_SUCCESS {
        sysinfo_debug!("mach_timebase_info failed, using default value of 1");
        info.numer = 1;
        info.denom = 1;
    }

    f64::from(info.numer) / f64::from(info.denom) / 1_000_000.
}

// Get a property value from the IOPlatformExpertDevice.
#[cfg(not(feature = "apple-sandbox"))]
pub(crate) fn get_io_platform_property(key: &str) -> Option<String> {
    use crate::sys::utils::{IOReleaser, MAIN_PORT};
    use objc2_core_foundation::{CFData, CFGetTypeID, CFString, ConcreteType, kCFAllocatorDefault};
    use objc2_io_kit::{
        IORegistryEntryCreateCFProperty, IOServiceGetMatchingService, IOServiceMatching,
    };
    use std::ffi::CStr;

    let matching = match unsafe { IOServiceMatching(c"IOPlatformExpertDevice".as_ptr().cast()) } {
        Some(matching) => matching,
        None => {
            sysinfo_debug!("IOServiceMatching call failed, `IOPlatformExpertDevice` not found");
            return None;
        }
    };

    let result =
        unsafe { IOServiceGetMatchingService(*MAIN_PORT, Some(matching.as_opaque().into())) };
    if result == 0 {
        sysinfo_debug!("IOServiceGetMatchingService failed");
        return None;
    }

    let _r = IOReleaser::new(result);
    let key_cfstring = CFString::from_str(key);
    let properties = unsafe {
        IORegistryEntryCreateCFProperty(result, Some(&key_cfstring), kCFAllocatorDefault, 0)
    }?;

    if CFGetTypeID(Some(&*properties)) == CFString::type_id() {
        properties
            .downcast::<CFString>()
            .ok()
            .map(|s| s.to_string())
    } else {
        properties.downcast::<CFData>().ok().and_then(|s| {
            CStr::from_bytes_with_nul(&s.to_vec())
                .ok()
                .and_then(|cstr| cstr.to_str().ok())
                .map(str::to_owned)
        })
    }
}
