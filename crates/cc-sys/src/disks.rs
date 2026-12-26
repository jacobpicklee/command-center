//! Fixed and removable drives with their free space.

use cc_base::{from_wide, wide};
use windows::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
};
use windows::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode, THREAD_ERROR_MODE};
use windows::core::PCWSTR;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disk {
    /// Like `C:\`.
    pub root: String,
    /// Empty if the volume has no name.
    pub label: String,
    pub total: u64,
    /// Free bytes available to this user.
    pub free: u64,
}

const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;

/// The ready drives. Network drives are never touched. A sleeping hard disk has to spin up to answer, so
/// this can take seconds on a machine with one.
pub fn list() -> Vec<Disk> {
    // An empty card reader must fail quietly instead of showing Windows' "insert a disk" box.
    let mut old = THREAD_ERROR_MODE::default();
    let changed = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, Some(&mut old)) }.is_ok();
    let disks = roots(unsafe { GetLogicalDrives() }).filter_map(|root| read(&root)).collect();
    if changed {
        let _ = unsafe { SetThreadErrorMode(old, None) };
    }
    disks
}

/// The drive with Windows on it. It never sleeps while the PC is in use.
pub fn system() -> Option<Disk> {
    read(&format!("{}\\", std::env::var("SystemDrive").ok()?))
}

/// Bit 0 of the mask is `A:`.
fn roots(mask: u32) -> impl Iterator<Item = String> {
    (b'A'..=b'Z')
        .enumerate()
        .filter(move |(i, _)| mask >> i & 1 != 0)
        .map(|(_, letter)| format!("{}:\\", letter as char))
}

fn read(root: &str) -> Option<Disk> {
    let path = wide(root);
    let path = PCWSTR(path.as_ptr());
    // Answered from the mount table, without touching the drive.
    let kind = unsafe { GetDriveTypeW(path) };
    if kind != DRIVE_FIXED && kind != DRIVE_REMOVABLE {
        return None;
    }
    let (mut free, mut total) = (0, 0);
    unsafe { GetDiskFreeSpaceExW(path, Some(&mut free), Some(&mut total), None) }.ok()?;
    let mut label = [0u16; 261];
    let labelled = unsafe { GetVolumeInformationW(path, Some(&mut label), None, None, None, None) }.is_ok();
    let label = if labelled { from_wide(&label) } else { String::new() };
    Some(Disk { root: root.into(), label, total, free })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_bits_become_roots() {
        assert_eq!(roots(0b101).collect::<Vec<_>>(), ["A:\\", "C:\\"]);
        assert_eq!(roots(1 << 25).collect::<Vec<_>>(), ["Z:\\"]);
        assert_eq!(roots(0).count(), 0);
    }

    #[test]
    fn lists_the_system_drive() {
        let system = std::env::var("SystemDrive").unwrap() + "\\";
        let disk = list().into_iter().find(|d| d.root.eq_ignore_ascii_case(&system)).expect("system drive");
        assert!(disk.total > 0 && disk.free <= disk.total);
    }
}
