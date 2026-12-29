// Take a look at the license at the top of the repository in the LICENSE file.

use crate::{GpuInner, GpusInner};

use std::cmp::Ordering;
use std::fmt;

/// Type containing GPU information.
///
/// It is returned by [`Gpus`][crate::Gpus].
///
/// It is currently supported on Linux, Windows, macOS and illumos.
///
/// ```no_run
/// use sysinfo::Gpus;
///
/// if let Ok(gpus) = Gpus::new_with_refreshed_list() {
///     for gpu in &gpus {
///         println!("{gpu:?}");
///     }
/// }
/// ```
pub struct Gpus {
    pub(crate) inner: GpusInner,
}

impl Gpus {
    /// Creates a new empty [`Gpus`][crate::Gpus] type.
    ///
    /// If you want it to be filled directly, take a look at [`Gpus::new_with_refreshed_list`].
    ///
    /// ```no_run
    /// use sysinfo::Gpus;
    ///
    /// if let Ok(mut gpus) = Gpus::new() {
    ///     gpus.refresh(true);
    ///     for gpu in &gpus {
    ///         println!("{gpu:?}");
    ///     }
    /// }
    /// ```
    pub fn new() -> Result<Self, crate::Error> {
        Ok(Self {
            inner: GpusInner::new()?,
        })
    }

    /// Creates a new [`Gpus`][crate::Gpus] type with the GPU list loaded.
    ///
    /// ```no_run
    /// use sysinfo::Gpus;
    ///
    /// if let Ok(gpus) = Gpus::new_with_refreshed_list() {
    ///     for gpu in &gpus {
    ///         println!("{gpu:?}");
    ///     }
    /// }
    /// ```
    pub fn new_with_refreshed_list() -> Result<Self, crate::Error> {
        let mut gpus = Self::new()?;
        gpus.refresh(false);
        Ok(gpus)
    }

    /// Refreshes the list of GPUs.
    ///
    /// ```no_run
    /// use sysinfo::Gpus;
    ///
    /// if let Ok(mut gpus) = Gpus::new_with_refreshed_list() {
    ///     // Wait some time...? Then refresh the data of each GPU.
    ///     gpus.refresh(true);
    /// }
    /// ```
    pub fn refresh(&mut self, remove_not_listed_gpus: bool) {
        self.inner.refresh();
        if remove_not_listed_gpus {
            self.inner.gpus.retain_mut(|c| {
                if !c.inner.updated {
                    return false;
                }
                c.inner.updated = false;
                true
            });
        } else {
            for gpu in &mut self.inner.gpus {
                gpu.inner.updated = false;
            }
        }
    }
}

impl std::ops::Deref for Gpus {
    type Target = [Gpu];

    fn deref(&self) -> &Self::Target {
        &self.inner.gpus
    }
}

impl<'a> IntoIterator for &'a Gpus {
    type Item = &'a Gpu;
    type IntoIter = std::slice::Iter<'a, Gpu>;

    fn into_iter(self) -> Self::IntoIter {
        self.inner.gpus.iter()
    }
}

impl From<Gpus> for Vec<Gpu> {
    fn from(mut gpus: Gpus) -> Self {
        // Needed because on Windows, `Gpus` implements the `Drop` trait.
        std::mem::take(&mut gpus.inner.gpus)
    }
}

/// A PCI (Peripheral Component Interconnect) is an architecture used to identify and manage
/// hardware devices.
///
/// It is returned by [`Gpu::pci`][crate::Gpu::pci].
///
/// If you want to understand in details what a PCI is, I recommend:
/// <https://en.wikipedia.org/wiki/Peripheral_Component_Interconnect>.
#[derive(Debug, Clone, Hash, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Deserialize, serde::Serialize))]
pub struct PCI {
    /// A PCI domain, also called "segment".
    pub domain: u32,
    /// A PCI bus.
    pub bus: u32,
    /// A PCI device.
    pub device: u32,
    /// A PCI function.
    pub function: u32,
}

impl fmt::Display for PCI {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let Self {
            domain,
            bus,
            device,
            function,
        } = self;
        write!(f, "{domain:04x}:{bus:02x}:{device:02x}.{function}")
    }
}

impl core::str::FromStr for PCI {
    type Err = &'static str;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        fn get_next_u32<'a>(
            iter: &mut impl Iterator<Item = &'a str>,
            radix: u32,
            missing_msg: &'static str,
            invalid_msg: &'static str,
        ) -> Result<u32, &'static str> {
            let Some(value) = iter.next() else {
                return Err(missing_msg);
            };
            u32::from_str_radix(value, radix).map_err(|_| invalid_msg)
        }

        let mut iter = s.split(':');
        let domain = get_next_u32(&mut iter, 16, "missing domain", "invalid domain")?;
        let bus = get_next_u32(&mut iter, 16, "missing bus", "invalid bus")?;
        let Some(last) = iter.next() else {
            return Err("missing device");
        };
        if iter.next().is_some() {
            return Err("unexpected `:` after bus");
        };
        let mut iter = last.split('.');
        let device = get_next_u32(&mut iter, 16, "missing device", "invalid device")?;
        // Unlike the other components, the function is written in decimal
        // (see the `Display` implementation), e.g. `ffffffff:ff:ff.255`.
        let function = get_next_u32(&mut iter, 10, "missing function", "invalid function")?;
        if iter.next().is_some() {
            return Err("unexpected `.` after function");
        };

        //  if not the fake address used for M series GPUs
        if s != "ffffffff:ff:ff.255" {
            if bus > 0xff {
                return Err("invalid bus");
            }
            if device > 0x1f {
                return Err("invalid device");
            }
            if function > 0x07 {
                return Err("invalid function");
            }
        }

        Ok(Self {
            domain,
            bus,
            device,
            function,
        })
    }
}

/// Type containing GPU information.
///
/// It is returned by [`Gpus`][crate::Gpus].
///
/// ```no_run
/// use sysinfo::Gpus;
///
/// if let Ok(gpus) = Gpus::new_with_refreshed_list() {
///     for gpu in &gpus {
///         println!("{gpu:?}");
///     }
/// }
/// ```
pub struct Gpu {
    pub(crate) inner: GpuInner,
}

impl PartialEq for Gpu {
    fn eq(&self, other: &Self) -> bool {
        self.pci() == other.pci()
    }
}

impl Eq for Gpu {}

impl PartialOrd for Gpu {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Gpu {
    fn cmp(&self, other: &Self) -> Ordering {
        self.pci().cmp(other.pci())
    }
}

impl Gpu {
    /// Returns the PCI of this GPU. Can be used as ID as it's unique to this GPU.
    ///
    /// Returns an invalid PCI Address, `ffffffff:ff:ff.255`, for Apple M Series GPUs.
    pub fn pci(&self) -> &PCI {
        self.inner.pci()
    }

    /// Returns the name of the vendor of this GPU. Returns `None` if the information cannot be
    /// retrieved.
    pub fn vendor(&self) -> Option<&str> {
        self.inner.vendor()
    }

    /// Returns the model of this GPU. Returns `None` if the information cannot be retrieved.
    pub fn model(&self) -> Option<&str> {
        self.inner.model()
    }

    /// Returns the % usage of this GPU.
    ///
    /// On Linux, it's generally very tricky to get this information, as such, only some GPUs
    /// like NVIDIA's or AMD's provide this information.
    ///
    /// On macOS, the information should always be available.
    ///
    /// On Windows, the first time you query this information, it'll return `None` as it is
    /// time-diff based.
    pub fn usage(&self) -> Option<f32> {
        self.inner.usage()
    }

    /// Returns the total VRAM of this GPU in bytes.
    ///
    /// ⚠️ It does not take into account the GPU memory that is shared with the system's RAM.
    ///
    /// On macOS, GPUs share memory with the system, it always returns `None`.
    ///
    /// Returns `None` if the information cannot be retrieved.
    pub fn total_memory(&self) -> Option<u64> {
        self.inner.total_memory()
    }

    /// Returns the used VRAM of this GPU in bytes.
    ///
    /// ⚠️ It does not take into account the GPU memory that is shared with the system's RAM.
    ///
    /// On macOS, GPUs share memory with the system, it always returns `None`.
    ///
    /// Returns `None` if the information cannot be retrieved.
    pub fn used_memory(&self) -> Option<u64> {
        self.inner.used_memory()
    }
}

#[cfg(test)]
mod tests {
    use super::PCI;
    use std::str::FromStr;

    #[test]
    fn pci_display_from_str_round_trip() {
        for pci in [
            PCI {
                domain: 0,
                bus: 0,
                device: 0x1f,
                function: 3,
            },
            PCI {
                domain: 0x1234,
                bus: 0xab,
                device: 0x1f,
                function: 7,
            },
            // The fake address used for Apple M series GPUs.
            PCI {
                domain: 0xffffffff,
                bus: 0xff,
                device: 0xff,
                function: 0xff,
            },
        ] {
            assert_eq!(PCI::from_str(&pci.to_string()), Ok(pci));
        }
        assert_eq!(
            PCI::from_str("ffffffff:ff:ff.255"),
            Ok(PCI {
                domain: 0xffffffff,
                bus: 0xff,
                device: 0xff,
                function: 255,
            })
        );
        assert!(PCI::from_str("0000:00:1f.8").is_err());
    }
}
