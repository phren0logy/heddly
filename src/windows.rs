//! Windows desktop primitives. Keep OS handles out of the library and wire format.
use anyhow::{Result, ensure};
use std::{
    fs::File,
    os::windows::io::AsRawHandle,
    path::{Path, Prefix},
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
};

pub fn local_drive(path: &Path) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    let Some(std::path::Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return false;
    };
    let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
    // SAFETY: root is a NUL-terminated drive root. Exclude mapped network
    // drives, unknown devices and paths relative to a drive's working directory.
    path.is_absolute() && matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 5 | 6)
}

pub fn identity(file: &File) -> Result<String> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the borrowed handle stays open and info is writable for the call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    ensure!(index != 0, "File system did not supply a file ID");
    let created = (u64::from(info.ftCreationTime.dwHighDateTime) << 32)
        | u64::from(info.ftCreationTime.dwLowDateTime);
    Ok(format!("{}:{index}@{created}", info.dwVolumeSerialNumber))
}

pub fn open(target: &str) -> Result<()> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let path: Vec<_> = target.encode_utf16().chain([0]).collect();
    // SAFETY: the validated target is NUL terminated and remains alive
    // throughout the call. Never interpolate a path or URL into a command.
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            windows_sys::core::w!("open"),
            path.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    ensure!(
        result as isize > 32,
        "Windows could not open the selected item"
    );
    Ok(())
}

#[test]
fn foreign_and_device_paths_do_not_count_as_local_files() {
    for path in [
        "/home/example/document",
        r"C:relative.txt",
        r"\\server\share\document.txt",
        r"\\?\UNC\server\share\document.txt",
        r"\\.\PhysicalDrive0",
    ] {
        assert!(!local_drive(Path::new(path)));
    }
}
