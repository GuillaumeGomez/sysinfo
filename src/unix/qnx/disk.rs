// Take a look at the license at the top of the repository in the LICENSE file.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::utils::c_buf_to_os_string;
use crate::{Disk, DiskKind, DiskRefreshKind, DiskUsage, Error};

#[derive(Debug)]
pub(crate) struct DiskInner {
    name: OsString,
    c_mount_point: Vec<libc::c_char>,
    device_id: Option<u64>,
    mount_point: PathBuf,
    total_space: u64,
    available_space: u64,
    pub(crate) file_system: OsString,
    registration: Option<String>,
    is_network: bool,
    is_read_only: bool,
}

#[cfg(test)]
impl Default for DiskInner {
    fn default() -> Self {
        Self {
            name: OsString::new(),
            c_mount_point: Vec::new(),
            device_id: None,
            mount_point: PathBuf::new(),
            total_space: 0,
            available_space: 0,
            file_system: OsString::new(),
            registration: None,
            is_network: false,
            is_read_only: false,
        }
    }
}

impl DiskInner {
    pub(crate) fn kind(&self) -> DiskKind {
        if self.is_network {
            DiskKind::Network
        } else {
            DiskKind::Unknown(-1)
        }
    }

    pub(crate) fn name(&self) -> &OsStr {
        &self.name
    }

    pub(crate) fn id(&self) -> Option<u64> {
        self.device_id
    }

    pub(crate) fn file_system(&self) -> &OsStr {
        &self.file_system
    }

    pub(crate) fn mount_point(&self) -> &Path {
        &self.mount_point
    }

    pub(crate) fn total_space(&self) -> u64 {
        self.total_space
    }

    pub(crate) fn available_space(&self) -> u64 {
        self.available_space
    }

    pub(crate) fn is_removable(&self) -> bool {
        false
    }

    pub(crate) fn is_read_only(&self) -> bool {
        self.is_read_only
    }

    pub(crate) fn refresh_specifics(&mut self, refresh_kind: DiskRefreshKind) -> bool {
        if refresh_kind.storage() {
            unsafe {
                refresh_storage(self);
            }
        }
        true
    }

    pub(crate) fn usage(&self) -> DiskUsage {
        DiskUsage::default()
    }
}

impl crate::unix::DisksInner {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self {
            disks: Vec::with_capacity(4),
        })
    }

    pub(crate) fn refresh_specifics(
        &mut self,
        remove_not_listed_disks: bool,
        refresh_kind: DiskRefreshKind,
    ) {
        let mount_entries = discover_mount_entries();
        let mut seen = HashSet::new();

        for mount_entry in mount_entries {
            let network_classification = mount_entry.network_classification();
            // Unlike statvfs(2), this classification uses only procfs and the
            // resource-manager owner PID, so excluded or unidentified mounts
            // are never touched and cannot block on an unreachable server.
            if network_classification != NetworkClassification::Local && !refresh_kind.network() {
                continue;
            }
            let is_network = network_classification == NetworkClassification::Network;
            let mount_point = mount_entry.path;
            seen.insert(mount_point.clone());
            if let Some(position) = self
                .disks
                .iter()
                .position(|disk| disk.inner.mount_point == mount_point)
            {
                let unchanged = self.disks[position].inner.registration == mount_entry.registration
                    && self.disks[position].inner.is_network == is_network;
                if unchanged {
                    self.disks[position].inner.refresh_specifics(refresh_kind);
                } else {
                    self.disks.remove(position);
                    if let Some(disk) = new_disk(
                        mount_point,
                        mount_entry.registration,
                        is_network,
                        refresh_kind,
                    ) {
                        self.disks.push(disk);
                    }
                }
            } else if let Some(disk) = new_disk(
                mount_point,
                mount_entry.registration,
                is_network,
                refresh_kind,
            ) {
                self.disks.push(disk);
            }
        }

        if remove_not_listed_disks {
            self.disks
                .retain(|disk| seen.contains(&disk.inner.mount_point));
        }
    }

    pub(crate) fn list(&self) -> &[Disk] {
        &self.disks
    }

    pub(crate) fn list_mut(&mut self) -> &mut [Disk] {
        &mut self.disks
    }
}

fn os_to_c_chars(value: &OsStr) -> Vec<libc::c_char> {
    use std::os::unix::ffi::OsStrExt;

    value
        .as_bytes()
        .iter()
        .map(|byte| *byte as libc::c_char)
        .chain(std::iter::once(0))
        .collect()
}

fn new_disk(
    mount_point: PathBuf,
    registration: Option<String>,
    is_network: bool,
    refresh_kind: DiskRefreshKind,
) -> Option<Disk> {
    let c_mount_point = os_to_c_chars(mount_point.as_os_str());
    // QNX has no mount table carrying filesystem type strings. A statvfs probe
    // is therefore the only local type/validity check available to the backend.
    // Network mounts were already classified and filtered before this point.
    let probe = unsafe { statvfs_mount(&c_mount_point) }?;
    let metadata = std::fs::metadata(&mount_point).ok();
    let mut inner = DiskInner {
        name: mount_point.as_os_str().to_os_string(),
        c_mount_point,
        device_id: metadata.map(|metadata| metadata.dev()),
        mount_point,
        total_space: 0,
        available_space: 0,
        file_system: c_buf_to_os_string(&probe.f_basetype),
        registration,
        is_network,
        is_read_only: false,
    };
    if refresh_kind.storage() {
        unsafe {
            refresh_storage(&mut inner);
        }
    }
    Some(Disk { inner })
}

unsafe fn statvfs_mount(c_mount_point: &[libc::c_char]) -> Option<libc::statvfs> {
    let mut vfs: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c_mount_point.as_ptr(), &mut vfs) } != 0 {
        sysinfo_debug!("statvfs failed for a QNX mount point");
        None
    } else {
        Some(vfs)
    }
}

unsafe fn refresh_storage(disk: &mut DiskInner) {
    let Some(vfs) = (unsafe { statvfs_mount(&disk.c_mount_point) }) else {
        return;
    };
    let fragment_size = if vfs.f_frsize != 0 {
        vfs.f_frsize as u64
    } else {
        vfs.f_bsize as u64
    };
    disk.total_space = vfs.f_blocks.saturating_mul(fragment_size);
    disk.available_space = vfs.f_bavail.saturating_mul(fragment_size);
    disk.file_system = c_buf_to_os_string(&vfs.f_basetype);
    disk.is_read_only = (vfs.f_flag & libc::ST_RDONLY) != 0;
}

struct MountEntry {
    path: PathBuf,
    owner_pids: Vec<i32>,
    registration: Option<String>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum NetworkClassification {
    Local,
    Network,
    Unknown,
}

impl MountEntry {
    fn network_classification(&self) -> NetworkClassification {
        // Pathname resolution uses the first registration. A network standby
        // behind a local filesystem must not hide that local filesystem.
        self.owner_pids
            .first()
            .map_or(NetworkClassification::Unknown, |pid| {
                process_network_classification(*pid)
            })
    }
}

fn discover_mount_entries() -> Vec<MountEntry> {
    let mut out = vec![MountEntry {
        path: PathBuf::from("/"),
        owner_pids: Vec::new(),
        registration: None,
    }];
    scan_proc_mount(Path::new("/proc/mount"), PathBuf::from("/"), &mut out, 0);
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out.dedup_by(|a, b| a.path == b.path);
    out
}

fn scan_proc_mount(dir: &Path, mount: PathBuf, out: &mut Vec<MountEntry>, depth: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let entries = entries.flatten().collect::<Vec<_>>();

    // In QNX's /proc/mount tree, comma-separated numeric entries are the
    // resource-manager registrations for the pathname represented by their
    // parent directory. Named entries only form the path hierarchy; they are
    // mount points themselves when they contain at least one numeric child.
    let mut owner_pids = Vec::new();
    let mut registrations = Vec::new();
    for entry in &entries {
        let bytes = entry.file_name().as_encoded_bytes().to_vec();
        if let Some(owner) = numeric_mount_owner(&bytes) {
            owner_pids.push(owner);
            registrations.push(String::from_utf8_lossy(&bytes).into_owned());
        }
    }
    if !owner_pids.is_empty() && mount != Path::new("/proc") {
        let entry = MountEntry {
            path: mount.clone(),
            owner_pids,
            registration: registrations.first().cloned(),
        };
        if mount == Path::new("/") {
            out[0] = entry;
        } else {
            out.push(entry);
        }
    }

    for entry in entries {
        let name = entry.file_name();
        let bytes = name.as_encoded_bytes();
        if bytes.is_empty() || numeric_mount_owner(bytes).is_some() {
            continue;
        }
        let is_dir = entry
            .file_type()
            .map(|file_type| file_type.is_dir())
            .unwrap_or(false);
        if !is_dir {
            continue;
        }
        let child_mount = if mount.as_os_str() == "/" {
            PathBuf::from("/").join(&name)
        } else {
            mount.join(&name)
        };
        scan_proc_mount(&entry.path(), child_mount, out, depth + 1);
    }
}

fn numeric_mount_owner(bytes: &[u8]) -> Option<i32> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut parts = text.split(',');
    let values = [
        parts.next()?.parse::<i64>().ok()?,
        parts.next()?.parse::<i64>().ok()?,
        parts.next()?.parse::<i64>().ok()?,
        parts.next()?.parse::<i64>().ok()?,
        parts.next()?.parse::<i64>().ok()?,
    ];
    if parts.next().is_some() {
        return None;
    }
    i32::try_from(values[1]).ok()
}

fn process_network_classification(pid: i32) -> NetworkClassification {
    let mut saw_identity = false;
    let mut commands = Vec::new();
    // QNX exposes exefile as a procfs file containing the executable path,
    // not as a symbolic link.
    if let Ok(exe) = std::fs::read(format!("/proc/{pid}/exefile")) {
        let exe = exe.split(|byte| *byte == 0).next().unwrap_or_default();
        if !exe.is_empty() {
            saw_identity = true;
            commands.push(String::from_utf8_lossy(exe).to_ascii_lowercase());
        }
    }
    if let Ok(cmdline) = std::fs::read(format!("/proc/{pid}/cmdline")) {
        let command = cmdline.split(|byte| *byte == 0).next().unwrap_or_default();
        if !command.is_empty() {
            saw_identity = true;
            commands.push(String::from_utf8_lossy(command).to_ascii_lowercase());
        }
    }
    if !saw_identity {
        // A mount whose owner cannot be identified may be a network filesystem.
        // Excluding it is safer than touching a possibly unreachable server,
        // but it must not be reported as a confirmed network disk.
        return NetworkClassification::Unknown;
    }
    if commands.iter().any(|command| {
        command.contains("fs-nfs") || command.contains("fs-cifs") || command.contains("smb")
    }) {
        NetworkClassification::Network
    } else {
        NetworkClassification::Local
    }
}
