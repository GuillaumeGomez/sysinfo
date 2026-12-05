// Take a look at the license at the top of the repository in the LICENSE file.

use std::ffi::{CStr, OsString};
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::io::AsRawFd;

#[allow(dead_code)]
pub(crate) fn read_to_string_nul(path: &str) -> io::Result<Vec<OsString>> {
    let mut data = Vec::new();
    File::open(path)?.read_to_end(&mut data)?;
    Ok(data
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(|part| OsString::from_vec(part.to_vec()))
        .collect())
}

#[allow(dead_code)]
pub(crate) fn open_ctl(pid: libc::pid_t) -> io::Result<File> {
    File::open(format!("/proc/{pid}/ctl"))
}

#[allow(dead_code)]
pub(crate) fn proc_ctl_fd(file: &File) -> libc::c_int {
    file.as_raw_fd()
}

#[allow(dead_code)]
pub(crate) fn ns_to_secs(ns: u64) -> u64 {
    ns / 1_000_000_000
}

pub(crate) fn c_buf_to_os_string(buf: &[libc::c_char]) -> OsString {
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    let bytes = buf[..end].iter().map(|c| *c as u8).collect::<Vec<_>>();
    OsString::from_vec(bytes)
}

#[allow(dead_code)]
pub(crate) unsafe fn cstr_at(ptr: *const libc::c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .ok()
        .map(str::to_owned)
}
