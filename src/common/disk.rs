// Take a look at the license at the top of the repository in the LICENSE file.

use std::ffi::OsStr;
use std::fmt;
use std::path::Path;

use crate::common::impl_get_set::impl_get_set;
use crate::{DiskUsage, Error};

/// Struct containing a disk information.
///
/// ```no_run
/// use sysinfo::Disks;
///
/// if let Ok(disks) = Disks::new_with_refreshed_list(false) {
///     for disk in &disks {
///         println!("{:?}: {:?}", disk.name(), disk.kind());
///     }
/// }
/// ```
pub struct Disk {
    pub(crate) inner: crate::DiskInner,
}

impl Disk {
    /// Returns the kind of disk.
    ///
    /// ```no_run
    /// use sysinfo::Disks;
    ///
    /// if let Ok(disks) = Disks::new_with_refreshed_list(false) {
    ///     for disk in &disks {
    ///         println!("[{:?}] {:?}", disk.name(), disk.kind());
    ///     }
    /// }
    /// ```
    pub fn kind(&self) -> DiskKind {
        self.inner.kind()
    }

    /// On Unix, returns the Unix device ID.
    ///
    /// On Windows, returns the Volume Serial Number.
    ///
    /// Returns `None` if the device ID or the Volume Serial Number cannot be retrieved.
    ///
    /// ```no_run
    /// use sysinfo::Disks;
    ///
    /// if let Ok(disks) = Disks::new_with_refreshed_list(false) {
    ///     for disk in &disks {
    ///         println!("[{:?}] {:?}", disk.name(), disk.id());
    ///     }
    /// }
    /// ```
    pub fn id(&self) -> Option<u64> {
        self.inner.id()
    }

    /// Returns the disk name.
    ///
    /// ```no_run
    /// use sysinfo::Disks;
    ///
    /// if let Ok(disks) = Disks::new_with_refreshed_list(false) {
    ///     for disk in &disks {
    ///         println!("{:?}", disk.name());
    ///     }
    /// }
    /// ```
    pub fn name(&self) -> &OsStr {
        self.inner.name()
    }

    /// Returns the file system used on this disk (so for example: `EXT4`, `NTFS`, etc...).
    ///
    /// ```no_run
    /// use sysinfo::Disks;
    ///
    /// if let Ok(disks) = Disks::new_with_refreshed_list(false) {
    ///     for disk in &disks {
    ///         println!("[{:?}] {:?}", disk.name(), disk.file_system());
    ///     }
    /// }
    /// ```
    pub fn file_system(&self) -> &OsStr {
        self.inner.file_system()
    }

    /// Returns the mount point of the disk (`/` for example).
    ///
    /// ```no_run
    /// use sysinfo::Disks;
    ///
    /// if let Ok(disks) = Disks::new_with_refreshed_list(false) {
    ///     for disk in &disks {
    ///         println!("[{:?}] {:?}", disk.name(), disk.mount_point());
    ///     }
    /// }
    /// ```
    pub fn mount_point(&self) -> &Path {
        self.inner.mount_point()
    }

    /// Returns the total disk size, in bytes.
    ///
    /// ```no_run
    /// use sysinfo::Disks;
    ///
    /// if let Ok(disks) = Disks::new_with_refreshed_list(false) {
    ///     for disk in &disks {
    ///         println!("[{:?}] {}B", disk.name(), disk.total_space());
    ///     }
    /// }
    /// ```
    pub fn total_space(&self) -> u64 {
        self.inner.total_space()
    }

    /// Returns the available disk size, in bytes.
    ///
    /// ```no_run
    /// use sysinfo::Disks;
    ///
    /// if let Ok(disks) = Disks::new_with_refreshed_list(false) {
    ///     for disk in &disks {
    ///         println!("[{:?}] {}B", disk.name(), disk.available_space());
    ///     }
    /// }
    /// ```
    pub fn available_space(&self) -> u64 {
        self.inner.available_space()
    }

    /// Returns `true` if the disk is removable.
    ///
    /// ```no_run
    /// use sysinfo::Disks;
    ///
    /// if let Ok(disks) = Disks::new_with_refreshed_list(false) {
    ///     for disk in &disks {
    ///         println!("[{:?}] {}", disk.name(), disk.is_removable());
    ///     }
    /// }
    /// ```
    pub fn is_removable(&self) -> bool {
        self.inner.is_removable()
    }

    /// Returns `true` if the disk is read-only.
    ///
    /// ```no_run
    /// use sysinfo::Disks;
    ///
    /// if let Ok(disks) = Disks::new_with_refreshed_list(false) {
    ///     for disk in &disks {
    ///         println!("[{:?}] is read-only: {}", disk.name(), disk.is_read_only());
    ///     }
    /// }
    /// ```
    pub fn is_read_only(&self) -> bool {
        self.inner.is_read_only()
    }

    /// Updates the disk' information with everything loaded.
    ///
    /// Equivalent to <code>[Disk::refresh_specifics]\([DiskRefreshKind::everything]\())</code>.
    ///
    /// ```no_run
    /// use sysinfo::Disks;
    ///
    /// if let Ok(mut disks) = Disks::new_with_refreshed_list(false) {
    ///     for disk in &mut disks {
    ///         disk.refresh();
    ///     }
    /// }
    /// ```
    pub fn refresh(&mut self) -> bool {
        self.refresh_specifics(DiskRefreshKind::everything())
    }

    /// Updates the disk's information corresponding to the given [`DiskRefreshKind`].
    ///
    /// ```no_run
    /// use sysinfo::{Disks, DiskRefreshKind};
    ///
    /// if let Ok(mut disks) = Disks::new_with_refreshed_list(false) {
    ///     for disk in &mut disks {
    ///         disk.refresh_specifics(DiskRefreshKind::nothing());
    ///     }
    /// }
    /// ```
    pub fn refresh_specifics(&mut self, refreshes: DiskRefreshKind) -> bool {
        self.inner.refresh_specifics(refreshes)
    }

    /// Returns number of bytes read and written by the disk
    ///
    /// On illumos, I/O counters are not reported for ZFS datasets, so all fields are zero.
    /// Pool-wide counters are not attributed to individual datasets.
    ///
    /// ```no_run
    /// use sysinfo::Disks;
    ///
    /// if let Ok(disks) = Disks::new_with_refreshed_list(false) {
    ///     for disk in &disks {
    ///         println!("[{:?}] disk usage: {:?}", disk.name(), disk.usage());
    ///     }
    /// }
    /// ```
    pub fn usage(&self) -> DiskUsage {
        self.inner.usage()
    }
}

/// Disks interface.
///
/// ```no_run
/// use sysinfo::Disks;
///
/// if let Ok(disks) = Disks::new_with_refreshed_list(false) {
///     for disk in &disks {
///         println!("{disk:?}");
///     }
/// }
/// ```
///
/// ⚠️ Note that tmpfs mounts are excluded by default under Linux.
/// To display tmpfs mount points, the `linux-tmpfs` feature must be enabled.
pub struct Disks {
    inner: crate::DisksInner,
}

impl<'a> IntoIterator for &'a Disks {
    type Item = &'a Disk;
    type IntoIter = std::slice::Iter<'a, Disk>;

    fn into_iter(self) -> Self::IntoIter {
        self.inner.list().iter()
    }
}

impl<'a> IntoIterator for &'a mut Disks {
    type Item = &'a mut Disk;
    type IntoIter = std::slice::IterMut<'a, Disk>;

    fn into_iter(self) -> Self::IntoIter {
        self.inner.list_mut().iter_mut()
    }
}

/// Contains options about the kind of disks we want to retrieve (unlike [`DiskRefreshKind`] which
/// is about what information about a disk we want to refresh/retrieve) and also whether or not we
/// should keep disk which have been removed from the system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskRefreshInclude {
    /// If set to `true`, will also retrieve network disks.
    ///
    /// To display mount points using the CIFS and NFS protocols, this option must be enabled.
    /// ⚠️ Note, however, that sysinfo may hang under certain circumstances. For example, if a
    /// mounted network share becomes unreachable.
    pub network_disks: bool,
    /// If set to `true`, if a [`Disk`] isn't listed anymore, it will be removed from the list.
    pub remove_not_listed_disks: bool,
}

impl Disks {
    /// Creates a new empty [`Disks`][crate::Disks] type.
    ///
    /// If you want it to be filled directly, take a look at [`Disks::new_with_refreshed_list`].
    ///
    /// ```no_run
    /// use sysinfo::{DiskRefreshInclude, Disks};
    ///
    /// if let Ok(mut disks) = Disks::new() {
    ///     disks.refresh(DiskRefreshInclude {
    ///         network_disks: false,
    ///         remove_not_listed_disks: false,
    ///     });
    ///     for disk in &disks {
    ///         println!("{disk:?}");
    ///     }
    /// }
    /// ```
    pub fn new() -> Result<Self, Error> {
        Ok(Self {
            inner: crate::DisksInner::new()?,
        })
    }

    /// Creates a new [`Disks`][crate::Disks] type with the disk list loaded.
    ///
    /// Equivalent to <code>[Disks::new_with_refreshed_list_specifics]\([DiskRefreshKind::default]\(), network_disks)</code>.
    ///
    /// ⚠️ If `network_disks` is set to `true`, `sysinfo` may hang under certain circumstances.
    ///
    /// ```no_run
    /// use sysinfo::Disks;
    ///
    /// if let Ok(mut disks) = Disks::new_with_refreshed_list(false) {
    ///     for disk in &disks {
    ///         println!("{disk:?}");
    ///     }
    /// }
    /// ```
    pub fn new_with_refreshed_list(network_disks: bool) -> Result<Self, Error> {
        Self::new_with_refreshed_list_specifics(DiskRefreshKind::default(), network_disks)
    }

    /// Creates a new [`Disks`][crate::Disks] type with the disk list loaded
    /// and refreshed according to the given [`DiskRefreshKind`].
    ///
    /// ⚠️ If `network_disks` is set to `true`, `sysinfo` may hang under certain circumstances.
    ///
    /// ```no_run
    /// use sysinfo::{Disks, DiskRefreshKind};
    ///
    /// if let Ok(mut disks) = Disks::new_with_refreshed_list_specifics(DiskRefreshKind::nothing(), false) {
    ///     for disk in &disks {
    ///         println!("{disk:?}");
    ///     }
    /// }
    /// ```
    pub fn new_with_refreshed_list_specifics(
        refreshes: DiskRefreshKind,
        network_disks: bool,
    ) -> Result<Self, Error> {
        let mut disks = Self::new()?;
        disks.refresh_specifics(
            DiskRefreshInclude {
                remove_not_listed_disks: false,
                network_disks,
            },
            refreshes,
        );
        Ok(disks)
    }

    /// Refreshes the listed disks' information.
    ///
    /// Equivalent to <code>[Disks::refresh_specifics]\(refresh_include, [DiskRefreshKind::everything]\())</code>.
    ///
    /// ⚠️ If [`DiskRefreshInclude::network_disks`] is set to `true`, `sysinfo` may hang under
    /// certain circumstances.
    pub fn refresh(&mut self, refresh_include: DiskRefreshInclude) {
        self.inner
            .refresh_specifics(refresh_include, DiskRefreshKind::everything());
    }

    /// Refreshes the disks' information according to the given [`DiskRefreshKind`].
    ///
    /// ```no_run
    /// use sysinfo::{DiskRefreshInclude, DiskRefreshKind, Disks};
    ///
    /// if let Ok(mut disks) = Disks::new_with_refreshed_list(false) {
    ///     // We wait some time...?
    ///     disks.refresh_specifics(
    ///         DiskRefreshInclude {
    ///             network_disks: false,
    ///             remove_not_listed_disks: true,
    ///         },
    ///         DiskRefreshKind::everything(),
    ///     );
    /// }
    /// ```
    pub fn refresh_specifics(
        &mut self,
        refresh_include: DiskRefreshInclude,
        refreshes: DiskRefreshKind,
    ) {
        self.inner.refresh_specifics(refresh_include, refreshes);
    }
}

impl std::ops::Deref for Disks {
    type Target = [Disk];

    fn deref(&self) -> &Self::Target {
        self.inner.list()
    }
}

impl std::ops::DerefMut for Disks {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.inner.list_mut()
    }
}

impl From<Disks> for Vec<Disk> {
    fn from(disks: Disks) -> Self {
        disks.inner.into_vec()
    }
}

/// Enum containing the different supported kinds of disks.
///
/// This type is returned by [`Disk::kind`](`crate::Disk::kind`).
///
/// ```no_run
/// use sysinfo::Disks;
///
/// if let Ok(disks) = Disks::new_with_refreshed_list(false) {
///     for disk in &disks {
///         println!("{:?}: {:?}", disk.name(), disk.kind());
///     }
/// }
/// ```
#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Deserialize))]
pub enum DiskKind {
    /// HDD type.
    HDD,
    /// SSD type.
    SSD,
    /// External type (e.g. USB, SD)
    External,
    /// Network type.
    Network,
    /// Virtual disk image type. (e.g. ISO, Apple Disk Image (.dmg))
    DiskImage,
    /// Unknown type.
    Unknown(isize),
}

impl fmt::Display for DiskKind {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match *self {
            DiskKind::HDD => "HDD",
            DiskKind::SSD => "SSD",
            DiskKind::External => "External",
            DiskKind::Network => "Network",
            DiskKind::DiskImage => "Disk Image",
            _ => "Unknown",
        })
    }
}

/// Used to determine what you want to refresh specifically on the [`Disk`] type.
///
/// * `kind` is about refreshing the [`Disk::kind`] information.
/// * `storage` is about refreshing the [`Disk::available_space`] and [`Disk::total_space`] information.
/// * `io_usage` is about refreshing the [`Disk::usage`] information.
///
/// ```no_run
/// use sysinfo::{Disks, DiskRefreshKind};
///
/// if let Ok(disks) = Disks::new_with_refreshed_list_specifics(DiskRefreshKind::everything(), false) {
///     for disk in &disks {
///         assert!(disk.total_space() != 0);
///     }
/// }
/// ```
#[derive(Clone, Copy, Debug)]
pub struct DiskRefreshKind {
    kind: bool,
    storage: bool,
    io_usage: bool,
}

impl Default for DiskRefreshKind {
    /// Creates a `DiskRefreshKind` with the following default settings:
    ///
    /// - `kind`: `true`
    /// - `storage`: `true`
    /// - `io_usage`: `true`
    ///
    /// ```no_run
    /// use sysinfo::DiskRefreshKind;
    ///
    /// let r = DiskRefreshKind::default();
    ///
    /// assert_eq!(r.kind(), true);
    /// assert_eq!(r.storage(), true);
    /// assert_eq!(r.io_usage(), true);
    /// ```
    fn default() -> Self {
        Self {
            kind: true,
            storage: true,
            io_usage: true,
        }
    }
}

impl DiskRefreshKind {
    /// Creates a new `DiskRefreshKind` with every refresh set to false.
    ///
    /// ```
    /// use sysinfo::DiskRefreshKind;
    ///
    /// let r = DiskRefreshKind::nothing();
    ///
    /// assert_eq!(r.kind(), false);
    /// assert_eq!(r.storage(), false);
    /// assert_eq!(r.io_usage(), false);
    /// ```
    pub fn nothing() -> Self {
        Self {
            kind: false,
            storage: false,
            io_usage: false,
        }
    }

    /// Creates a new `DiskRefreshKind` with every refresh set to true.
    ///
    /// ```
    /// use sysinfo::DiskRefreshKind;
    ///
    /// let r = DiskRefreshKind::everything();
    ///
    /// assert_eq!(r.kind(), true);
    /// assert_eq!(r.storage(), true);
    /// assert_eq!(r.io_usage(), true);
    /// ```
    pub fn everything() -> Self {
        Self {
            kind: true,
            storage: true,
            io_usage: true,
        }
    }

    impl_get_set!(DiskRefreshKind, kind, with_kind, without_kind);
    impl_get_set!(DiskRefreshKind, storage, with_storage, without_storage);
    impl_get_set!(DiskRefreshKind, io_usage, with_io_usage, without_io_usage);
}

#[cfg(test)]
mod tests {
    /// This first doctest ensure that we can create a new `Disks`.
    ///
    /// ```
    /// let x = sysinfo::Disks::new();
    /// ```
    ///
    /// This second doctest ensures that `Disks` doesn't implement `Clone`.
    ///
    /// ```compile_fail
    /// let x = sysinfo::Disks::new();
    /// x.clone();
    /// ```
    #[test]
    fn check_if_disks_is_send() {
        fn is_send<T: Send>(_: &T) {}

        let disks = crate::Disks::new();
        is_send(&disks);
    }

    #[test]
    fn check_disk_refresh_kind() {
        let r = crate::DiskRefreshKind::default();

        assert!(r.kind());
        assert!(r.storage());
        assert!(r.io_usage());

        let r = crate::DiskRefreshKind::nothing();

        assert!(!r.kind());
        assert!(!r.storage());
        assert!(!r.io_usage());

        let r = crate::DiskRefreshKind::everything();

        assert!(r.kind());
        assert!(r.storage());
        assert!(r.io_usage());
    }
}
