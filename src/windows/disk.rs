// Take a look at the license at the top of the repository in the LICENSE file.

use crate::sys::utils::HandleWrapper;
use crate::{Disk, DiskKind, DiskRefreshInclude, DiskRefreshKind, DiskUsage, Error as SError};

use std::ffi::{OsStr, OsString};
use std::mem::size_of;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;

use windows::Win32::Foundation::MAX_PATH;
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, BusType1394, BusTypeFileBackedVirtual, BusTypeMmc, BusTypeSd,
    BusTypeUsb, FILE_ACCESS_RIGHTS, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FindFirstVolumeW, FindNextVolumeW, FindVolumeClose, GetDiskFreeSpaceExW,
    GetDriveTypeW, GetFileInformationByHandle, GetLogicalDriveStringsW, GetVolumeInformationW,
    GetVolumePathNamesForVolumeNameW,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    DEVICE_SEEK_PENALTY_DESCRIPTOR, DISK_PERFORMANCE, IOCTL_DISK_PERFORMANCE,
    IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, STORAGE_DEVICE_DESCRIPTOR,
    STORAGE_PROPERTY_QUERY, StorageDeviceProperty, StorageDeviceSeekPenaltyProperty,
};
use windows::Win32::System::SystemServices::FILE_READ_ONLY_VOLUME;
use windows::Win32::System::WindowsProgramming::{
    DRIVE_CDROM, DRIVE_FIXED, DRIVE_REMOTE, DRIVE_REMOVABLE,
};
use windows::core::{Error, HRESULT, PCWSTR};

/// Creates a copy of the first zero-terminated wide string in `buf`.
/// The copy includes the zero terminator.
fn from_zero_terminated(buf: &[u16]) -> Vec<u16> {
    let end = buf.iter().position(|&x| x == 0).unwrap_or(buf.len());
    buf[..=end].to_vec()
}

// Realistically, volume names are probably not longer than 44 characters,
// but the example in the Microsoft documentation uses MAX_PATH as well.
// https://learn.microsoft.com/en-us/windows/win32/fileio/displaying-volume-paths
const VOLUME_NAME_SIZE: usize = MAX_PATH as usize + 1;

const ERROR_NO_MORE_FILES: HRESULT = windows::Win32::Foundation::ERROR_NO_MORE_FILES.to_hresult();
const ERROR_MORE_DATA: HRESULT = windows::Win32::Foundation::ERROR_MORE_DATA.to_hresult();

/// Returns a list of zero-terminated wide strings containing volume GUID paths.
/// Volume GUID paths have the form `\\?\{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}\`.
///
/// Rather confusingly, the Win32 API _also_ calls these "volume names".
pub(crate) fn get_volume_guid_paths() -> Vec<Vec<u16>> {
    let mut volume_names = Vec::new();
    unsafe {
        let mut buf = Box::new([0u16; VOLUME_NAME_SIZE]);
        let Ok(handle) = FindFirstVolumeW(&mut buf[..]) else {
            sysinfo_debug!(
                "Error: FindFirstVolumeW() = {:?}",
                Error::from_thread().code()
            );
            return Vec::new();
        };
        volume_names.push(from_zero_terminated(&buf[..]));
        loop {
            if FindNextVolumeW(handle, &mut buf[..]).is_err() {
                if Error::from_thread().code() != ERROR_NO_MORE_FILES {
                    sysinfo_debug!("Error: FindNextVolumeW = {}", Error::from_thread().code());
                }
                break;
            }
            volume_names.push(from_zero_terminated(&buf[..]));
        }
        if FindVolumeClose(handle).is_err() {
            sysinfo_debug!("Error: FindVolumeClose = {:?}", Error::from_thread().code());
        };
    }
    volume_names
}

/// Given a volume GUID path (`\\?\{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}\`), returns all
/// volume paths (drive letters and mount paths) associated with it
/// as zero terminated wide strings.
///
/// # Safety
/// `volume_name` must contain a zero-terminated wide string.
pub(crate) unsafe fn get_volume_path_names_for_volume_name(
    volume_guid_path: &[u16],
) -> Vec<Vec<u16>> {
    let volume_guid_path = PCWSTR::from_raw(volume_guid_path.as_ptr());

    // Initial buffer size is just a guess. There is no direct connection between MAX_PATH
    // the output of GetVolumePathNamesForVolumeNameW.
    let mut path_names_buf = vec![0u16; MAX_PATH as usize];
    let mut path_names_output_size = 0u32;
    for _ in 0..10 {
        let volume_path_names = unsafe {
            GetVolumePathNamesForVolumeNameW(
                volume_guid_path,
                Some(path_names_buf.as_mut_slice()),
                &mut path_names_output_size,
            )
        };
        let code = volume_path_names.map_err(|_| Error::from_thread().code());
        match code {
            Ok(()) => break,
            Err(ERROR_MORE_DATA) => {
                // We need a bigger buffer. path_names_output_size contains the required buffer size.
                path_names_buf = vec![0u16; path_names_output_size as usize];
                continue;
            }
            Err(_e) => {
                sysinfo_debug!("Error: GetVolumePathNamesForVolumeNameW() = {}", _e);
                return Vec::new();
            }
        }
    }

    // path_names_buf contains multiple zero terminated wide strings.
    // An additional zero terminates the list.
    let mut path_names = Vec::new();
    let mut buf = &path_names_buf[..];
    while !buf.is_empty() && buf[0] != 0 {
        let path = from_zero_terminated(buf);
        buf = &buf[path.len()..];
        path_names.push(path);
    }
    path_names
}

fn get_logical_drive_strings() -> Vec<Vec<u16>> {
    unsafe {
        let required = GetLogicalDriveStringsW(None);

        if required == 0 {
            sysinfo_debug!(
                "GetLogicalDriveStringsW failed: {:?}",
                windows::core::Error::from_thread().code()
            );
            return Vec::new();
        }

        //  `GetLogicalDriveStringsW`'s return value does not include '\0'
        let mut buffer = vec![0u16; required as usize + 1];

        for _ in 0..3 {
            let len = GetLogicalDriveStringsW(Some(&mut buffer));

            if len == 0 {
                sysinfo_debug!(
                    "GetLogicalDriveStringsW failed: {:?}",
                    windows::core::Error::from_thread().code()
                );
                return Vec::new();
            }

            if len as usize <= buffer.len() {
                // `GetLogicalDriveStringsW` returns a multi-string.
                // '\0' terminates a string; an additional '\0' terminates the list.
                return buffer[..(len as usize)]
                    .split_inclusive(|w| *w == 0)
                    .filter(|s| s.len() > 1) // If len <= 1, it means it only contains `\0`
                    .map(|s| s.to_vec())
                    .collect();
            }

            buffer.resize(len as usize + 1, 0);
        }

        sysinfo_debug!("GetLogicalDriveStringsW failed after 3 retries");
        Vec::new()
    }
}

pub(crate) struct DiskInner {
    type_: DiskKind,
    name: OsString,
    volume_serial_number: Option<u32>,
    pub(crate) file_system: OsString,
    mount_point: Vec<u16>,
    s_mount_point: OsString,
    total_space: u64,
    available_space: u64,
    is_removable: bool,
    is_read_only: bool,
    device_path: Vec<u16>,
    old_written_bytes: u64,
    old_read_bytes: u64,
    written_bytes: u64,
    read_bytes: u64,
    updated: bool,
}

#[cfg(test)]
impl Default for DiskInner {
    fn default() -> Self {
        Self {
            type_: DiskKind::Unknown(0),
            name: OsString::new(),
            volume_serial_number: None,
            file_system: OsString::new(),
            mount_point: Vec::new(),
            s_mount_point: OsString::new(),
            total_space: 0,
            available_space: 0,
            is_removable: false,
            is_read_only: false,
            device_path: Vec::new(),
            old_written_bytes: 0,
            old_read_bytes: 0,
            written_bytes: 0,
            read_bytes: 0,
            updated: false,
        }
    }
}

impl DiskInner {
    pub(crate) fn kind(&self) -> DiskKind {
        self.type_
    }

    pub(crate) fn name(&self) -> &OsStr {
        &self.name
    }

    pub(crate) fn id(&self) -> Option<u64> {
        self.volume_serial_number.map(|v| v as u64)
    }

    pub(crate) fn file_system(&self) -> &OsStr {
        &self.file_system
    }

    pub(crate) fn mount_point(&self) -> &Path {
        self.s_mount_point.as_ref()
    }

    pub(crate) fn total_space(&self) -> u64 {
        self.total_space
    }

    pub(crate) fn available_space(&self) -> u64 {
        self.available_space
    }

    pub(crate) fn is_removable(&self) -> bool {
        self.is_removable
    }

    pub(crate) fn is_read_only(&self) -> bool {
        self.is_read_only
    }

    pub(crate) fn refresh_specifics(&mut self, refreshes: DiskRefreshKind) -> bool {
        if self.type_ != DiskKind::Network && (refreshes.kind() || refreshes.io_usage()) {
            unsafe {
                if let Some(handle) = HandleWrapper::new_from_file(
                    &self.device_path,
                    Default::default(),
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    Default::default(),
                ) {
                    if refreshes.kind() && self.type_ == DiskKind::Unknown(-1) {
                        self.type_ = get_disk_kind(&handle);
                    }

                    if refreshes.io_usage() {
                        if let Some((read_bytes, written_bytes)) = get_disk_io(handle) {
                            self.old_read_bytes = self.read_bytes;
                            self.old_written_bytes = self.written_bytes;
                            self.read_bytes = read_bytes;
                            self.written_bytes = written_bytes;
                        } else {
                            sysinfo_debug!("Failed to update disk i/o stats");
                        }
                    }
                }
            }
        }

        if refreshes.storage()
            && let Some((total_space, available_space)) =
                unsafe { get_drive_size(&self.mount_point) }
        {
            self.total_space = total_space;
            self.available_space = available_space;
        }
        true
    }

    pub(crate) fn usage(&self) -> DiskUsage {
        DiskUsage {
            read_bytes: self.read_bytes.saturating_sub(self.old_read_bytes),
            total_read_bytes: self.read_bytes,
            written_bytes: self.written_bytes.saturating_sub(self.old_written_bytes),
            total_written_bytes: self.written_bytes,
        }
    }
}

pub(crate) struct DisksInner {
    pub(crate) disks: Vec<Disk>,
}

impl DisksInner {
    pub(crate) fn new() -> Result<Self, SError> {
        Ok(Self {
            disks: Vec::with_capacity(2),
        })
    }

    pub(crate) fn refresh_specifics(
        &mut self,
        refresh_include: DiskRefreshInclude,
        refreshes: DiskRefreshKind,
    ) {
        unsafe {
            get_list(&mut self.disks, refresh_include, refreshes);
        }
    }

    pub(crate) fn list(&self) -> &[Disk] {
        &self.disks
    }

    pub(crate) fn list_mut(&mut self) -> &mut [Disk] {
        &mut self.disks
    }

    pub(crate) fn into_vec(self) -> Vec<Disk> {
        self.disks
    }
}

unsafe fn get_drive_size(mount_point: &[u16]) -> Option<(u64, u64)> {
    let mut total_size = 0;
    let mut available_space = 0;
    let lpdirectoryname = PCWSTR::from_raw(mount_point.as_ptr());
    if unsafe {
        GetDiskFreeSpaceExW(
            lpdirectoryname,
            None,
            Some(&mut total_size),
            Some(&mut available_space),
        )
    }
    .is_ok()
    {
        Some((total_size, available_space))
    } else {
        None
    }
}

pub(crate) unsafe fn get_list(
    disks: &mut Vec<Disk>,
    refresh_include: DiskRefreshInclude,
    refreshes: DiskRefreshKind,
) {
    get_local_volumes(disks, refreshes);
    if refresh_include.network_disks {
        get_remote_volumes(disks, refreshes);
    }

    if refresh_include.remove_not_listed_disks {
        disks.retain_mut(|disk| {
            if !disk.inner.updated {
                return false;
            }
            disk.inner.updated = false;
            true
        });
    } else {
        for c in disks.iter_mut() {
            c.inner.updated = false;
        }
    }
}

fn get_local_volumes(disks: &mut Vec<Disk>, refreshes: DiskRefreshKind) {
    for volume_name in get_volume_guid_paths() {
        let mount_paths = unsafe { get_volume_path_names_for_volume_name(&volume_name[..]) };
        if mount_paths.is_empty() {
            continue;
        }

        let raw_volume_name = PCWSTR::from_raw(volume_name.as_ptr());
        let drive_type = unsafe { GetDriveTypeW(raw_volume_name) };

        if !matches!(drive_type, DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_CDROM) {
            continue;
        }

        let is_removable = matches!(drive_type, DRIVE_REMOVABLE | DRIVE_CDROM);

        let Some((name, file_system, is_read_only)) = get_volume_information(raw_volume_name)
        else {
            continue;
        };

        // The device path is the volume name without the trailing backslash.
        let device_path = volume_name[..volume_name.len().saturating_sub(2)]
            .iter()
            .copied()
            .chain([0])
            .collect::<Vec<_>>();

        for mount_path in mount_paths {
            if let Some(disk) = disks
                .iter_mut()
                .find(|d| d.inner.mount_point == mount_path && d.inner.file_system == file_system)
            {
                disk.refresh_specifics(refreshes);
                disk.inner.updated = true;
                continue;
            }

            //  FIXME: replace with `std::os::windows::fs::MetadataExt::volume_serial_number` when stable
            //  https://github.com/rust-lang/rust/issues/63010
            let volume_serial_number = unsafe { get_volume_serial_number(&mount_path) };

            let s_mount_point =
                OsString::from_wide(&mount_path[..mount_path.len().saturating_sub(1)]);

            disks
                .push_mut(new_disk(
                    DiskKind::Unknown(-1),
                    name.clone(),
                    volume_serial_number,
                    file_system.clone(),
                    mount_path,
                    s_mount_point,
                    is_removable,
                    is_read_only,
                    device_path.clone(),
                ))
                .refresh_specifics(refreshes);
        }
    }
}

fn get_remote_volumes(disks: &mut Vec<Disk>, refreshes: DiskRefreshKind) {
    for mount_path in get_logical_drive_strings() {
        let raw_mount_path = PCWSTR::from_raw(mount_path.as_ptr());
        let drive_type = unsafe { GetDriveTypeW(raw_mount_path) };

        if drive_type != DRIVE_REMOTE {
            continue;
        }

        let Some((name, file_system, is_read_only)) = get_volume_information(raw_mount_path) else {
            continue;
        };

        // The `device_path` that `CreateFileW` expects is `\\.\${local_path}` without trailing backslash.
        let device_path = r"\\.\"
            .encode_utf16()
            .chain(
                mount_path[..mount_path.len().saturating_sub(2)]
                    .iter()
                    .copied(),
            )
            .chain([0])
            .collect::<Vec<_>>();

        if let Some(disk) = disks
            .iter_mut()
            .find(|d| d.inner.mount_point == mount_path && d.inner.file_system == file_system)
        {
            disk.refresh_specifics(refreshes);
            disk.inner.updated = true;
            continue;
        }

        //  FIXME: replace with `std::os::windows::fs::MetadataExt::volume_serial_number` when stable
        //  https://github.com/rust-lang/rust/issues/63010
        let volume_serial_number = unsafe { get_volume_serial_number(&mount_path) };

        let s_mount_point = OsString::from_wide(&mount_path[..mount_path.len().saturating_sub(1)]);

        disks
            .push_mut(new_disk(
                DiskKind::Network,
                name,
                volume_serial_number,
                file_system,
                mount_path,
                s_mount_point,
                true,
                is_read_only,
                device_path,
            ))
            .refresh_specifics(refreshes);
    }
}

// Returns (name, file_system, is_read_only)
fn get_volume_information(volume: PCWSTR) -> Option<(OsString, OsString, bool)> {
    let mut name = [0u16; MAX_PATH as usize + 1];
    let mut file_system = [0u16; 32];
    let mut flags = 0;
    let volume_info_res = unsafe {
        GetVolumeInformationW(
            volume,
            Some(&mut name),
            None,
            None,
            Some(&mut flags),
            Some(&mut file_system),
        )
    }
    .is_ok();

    if volume_info_res {
        let name = os_string_from_zero_terminated(&name);
        let file_system = os_string_from_zero_terminated(&file_system);
        let is_read_only = (flags & FILE_READ_ONLY_VOLUME) != 0;

        Some((name, file_system, is_read_only))
    } else {
        sysinfo_debug!(
            "Error: GetVolumeInformationW = {:?}",
            windows::core::Error::from_thread().code()
        );
        None
    }
}

/// # Safety
/// `path` must be a NULL-terminated wide string.
unsafe fn get_volume_serial_number(path: &[u16]) -> Option<u32> {
    unsafe {
        if let Some(handle) = HandleWrapper::new_from_file(
            path,
            FILE_ACCESS_RIGHTS(0),
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_FLAG_BACKUP_SEMANTICS,
        ) {
            let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();

            if GetFileInformationByHandle(handle.0, info.as_mut_ptr()).is_ok() {
                Some(info.assume_init().dwVolumeSerialNumber)
            } else {
                None
            }
        } else {
            None
        }
    }
}

fn os_string_from_zero_terminated(name: &[u16]) -> OsString {
    let len = name.iter().position(|&x| x == 0).unwrap_or(name.len());
    OsString::from_wide(&name[..len])
}

unsafe fn get_disk_kind(handle: &HandleWrapper) -> DiskKind {
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let mut device_descriptor: STORAGE_DEVICE_DESCRIPTOR = unsafe { std::mem::zeroed() };
    let mut dw_size = 0;

    let ret = unsafe {
        DeviceIoControl(
            handle.0,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(&query as *const STORAGE_PROPERTY_QUERY as *const _),
            size_of::<STORAGE_PROPERTY_QUERY>() as _,
            Some(&mut device_descriptor as *mut STORAGE_DEVICE_DESCRIPTOR as *mut _),
            size_of::<STORAGE_DEVICE_DESCRIPTOR>() as _,
            Some(&mut dw_size),
            None,
        )
        .is_ok()
    };

    if ret {
        #[allow(non_upper_case_globals)]
        match device_descriptor.BusType {
            BusTypeFileBackedVirtual => {
                return DiskKind::DiskImage;
            }
            BusType1394 | BusTypeMmc | BusTypeSd | BusTypeUsb => {
                return DiskKind::External;
            }
            _ => {}
        }
    }

    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceSeekPenaltyProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let mut seek_penalty_descriptor: DEVICE_SEEK_PENALTY_DESCRIPTOR = unsafe { std::mem::zeroed() };
    let mut dw_size = 0;

    let ret = unsafe {
        DeviceIoControl(
            handle.0,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(&query as *const STORAGE_PROPERTY_QUERY as *const _),
            size_of::<STORAGE_PROPERTY_QUERY>() as _,
            Some(&mut seek_penalty_descriptor as *mut DEVICE_SEEK_PENALTY_DESCRIPTOR as *mut _),
            size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as _,
            Some(&mut dw_size),
            None,
        )
        .is_ok()
    };

    if ret && dw_size == size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as u32 {
        // BOOLEAN is bool in windows 0.62 and u8 in 0.101.
        #[allow(clippy::unnecessary_cast)]
        let incurs_seek_penalty = seek_penalty_descriptor.IncursSeekPenalty as u8;
        if incurs_seek_penalty != 0 {
            DiskKind::HDD
        } else {
            DiskKind::SSD
        }
    } else {
        DiskKind::Unknown(-1)
    }
}

/// Returns a tuple consisting of the total number of bytes read and written by the volume with the
/// specified device path
fn get_disk_io(handle: HandleWrapper) -> Option<(u64, u64)> {
    let mut disk_perf = DISK_PERFORMANCE::default();
    let mut bytes_returned = 0;

    // SAFETY: the handle is checked for validity above
    unsafe {
        // See <https://learn.microsoft.com/en-us/windows/win32/api/winioctl/ni-winioctl-ioctl_disk_performance> for reference
        DeviceIoControl(
            handle.0,
            IOCTL_DISK_PERFORMANCE,
            None, // Must be None as per docs
            0,
            Some(&mut disk_perf as *mut _ as _),
            size_of::<DISK_PERFORMANCE>() as u32,
            Some(&mut bytes_returned),
            None,
        )
    }
    .inspect_err(|_err| {
        sysinfo_debug!(
            "Error: DeviceIoControl(IOCTL_DISK_PERFORMANCE) = {:?}",
            _err
        );
    })
    .ok()?;

    Some((
        disk_perf.BytesRead.try_into().ok()?,
        disk_perf.BytesWritten.try_into().ok()?,
    ))
}

#[allow(clippy::too_many_arguments)]
fn new_disk(
    type_: DiskKind,
    name: OsString,
    volume_serial_number: Option<u32>,
    file_system: OsString,
    mount_point: Vec<u16>,
    s_mount_point: OsString,
    is_removable: bool,
    is_read_only: bool,
    device_path: Vec<u16>,
) -> Disk {
    Disk {
        inner: DiskInner {
            type_,
            name,
            volume_serial_number,
            file_system,
            mount_point,
            s_mount_point,
            total_space: 0,
            available_space: 0,
            is_removable,
            is_read_only,
            device_path,
            old_written_bytes: 0,
            old_read_bytes: 0,
            written_bytes: 0,
            read_bytes: 0,
            updated: true,
        },
    }
}
