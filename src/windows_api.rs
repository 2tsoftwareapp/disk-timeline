//! The Windows calls the app needs that Rust's standard library lacks. All unsafe code is in this file.

#![allow(unsafe_code)]

use std::fs::File;
use std::io::{Error, Result};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE, RECT};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_STANDARD_INFO, FileIdBothDirectoryInfo, FileStandardInfo, GetDiskFreeSpaceExW, GetDriveTypeW,
    GetFileInformationByHandle, GetFileInformationByHandleEx, GetLogicalDrives,
};
use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem, SetProcessDpiAwarenessContext};
use windows_sys::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT, FOF_WANTNUKEWARNING, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI,
    SHERB_NOSOUND, SHEmptyRecycleBinW, SHFILEOPSTRUCTW, SHFileOperationW, SHQUERYRBINFO, SHQueryRecycleBinW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETWORKAREA, SystemParametersInfoW};

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

fn check(ok: i32) -> Result<()> {
    if ok == 0 { Err(Error::last_os_error()) } else { Ok(()) }
}

/// Free and total bytes of the disk holding `dir`, as far as this account may use them.
pub fn disk_space(dir: &Path) -> Result<(u64, u64)> {
    let dir = wide(dir);
    let (mut free, mut size) = (0, 0);
    // SAFETY: `dir` ends in a zero, and the numbers outlive the call.
    check(unsafe { GetDiskFreeSpaceExW(dir.as_ptr(), &mut free, &mut size, null_mut()) })?;
    Ok((free, size))
}

/// The roots of the disks in this computer or plugged into it, such as `C:\`.
pub fn disks() -> Vec<PathBuf> {
    // SAFETY: takes nothing.
    let letters = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|n| letters & (1 << n) != 0)
        .map(|n| PathBuf::from(format!(r"{}:\", (b'A' + n) as char)))
        // DRIVE_REMOVABLE and DRIVE_FIXED.
        // SAFETY: the path ends in a zero and outlives the call.
        .filter(|root| matches!(unsafe { GetDriveTypeW(wide(root).as_ptr()) }, 2 | 3))
        .collect()
}

/// What an open file takes on disk.
pub fn allocated(file: &File) -> Result<u64> {
    let mut info = FILE_STANDARD_INFO::default();
    // SAFETY: the handle is open, and the size is that of the struct this class fills.
    check(unsafe {
        GetFileInformationByHandleEx(file.as_raw_handle(), FileStandardInfo, (&raw mut info).cast(), size_of::<FILE_STANDARD_INFO>() as u32)
    })?;
    Ok(info.AllocationSize as u64)
}

/// The disk an open file is on, and its number there.
pub fn file_id(file: &File) -> Result<(u64, u64)> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is open, and `info` outlives the call.
    check(unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) })?;
    Ok((info.dwVolumeSerialNumber.into(), u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow)))
}

/// Hands `take` one batch of FILE_ID_BOTH_DIR_INFO records after another, until all of `dir` was listed.
pub fn list(dir: &File, take: &mut dyn FnMut(&[u8])) -> Result<()> {
    #[repr(align(8))]
    struct Buffer([u8; 64 << 10]);
    let mut buffer = Box::new(Buffer([0; 64 << 10]));
    loop {
        let len = buffer.0.len() as u32;
        // SAFETY: the handle is open, and the buffer is aligned for the records and as long as it says.
        let ok = unsafe { GetFileInformationByHandleEx(dir.as_raw_handle(), FileIdBothDirectoryInfo, buffer.0.as_mut_ptr().cast(), len) };
        if ok == 0 {
            let e = Error::last_os_error();
            return if e.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) { Ok(()) } else { Err(e) };
        }
        take(&buffer.0);
    }
}

/// Moves `path` to the Recycle Bin. Where it does not fit in there, or the disk has none, Windows asks first.
pub fn recycle(path: &Path) -> std::result::Result<(), String> {
    let mut from = wide(path);
    // The call knows no longer paths.
    if from.len() > 260 {
        return Err(format!("{}: the path is too long for the Recycle Bin", path.display()));
    }
    // It takes a list, which ends in a second zero.
    from.push(0);
    let mut job = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_WANTNUKEWARNING) as u16,
        ..Default::default()
    };
    // SAFETY: `job` is complete, and it and the list it points to outlive the call.
    match unsafe { SHFileOperationW(&mut job) } {
        0 if job.fAnyOperationsAborted == 0 => Ok(()),
        // ERROR_CANCELLED and DE_OPCANCELLED.
        0 | 1223 | 0x75 => Err(format!("{}: not moved to the Recycle Bin", path.display())),
        code => Err(format!("{}: the Recycle Bin did not take it (error {code:#x})", path.display())),
    }
}

/// Deletes what is in the Recycle Bins of all disks for good.
pub fn empty_recycle_bins() -> std::result::Result<(), String> {
    let mut held = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    // SAFETY: `held` gives its own size and outlives the call. No path stands for all disks.
    let asked = unsafe { SHQueryRecycleBinW(null(), &mut held) };
    // Emptying an empty one is an error to Windows.
    if asked >= 0 && held.i64NumItems == 0 {
        return Ok(());
    }
    // SAFETY: no window and no path are both allowed.
    let done = unsafe { SHEmptyRecycleBinW(null_mut(), null(), SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND) };
    if done >= 0 { Ok(()) } else { Err(format!("the Recycle Bin was not emptied: {}", Error::from_raw_os_error(done))) }
}

/// The main screen without its taskbar, as left, top, width and height in pixels, and how many pixels a point takes.
pub fn work_area() -> Result<([i32; 4], f32)> {
    let mut area = RECT::default();
    // SAFETY: the first takes a constant, and fails harmlessly where this is already set. Without it Windows answers
    // in points on a scaled screen. The second writes one RECT, which `area` is.
    let ok = unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut area).cast(), 0)
    };
    check(ok)?;
    // SAFETY: takes nothing.
    let scale = unsafe { GetDpiForSystem() } as f32 / 96.0;
    Ok(([area.left, area.top, area.right - area.left, area.bottom - area.top], scale))
}

/// Lets a command print to the terminal it was typed in, which Windows does not give an app with windows.
pub fn attach_console() {
    // Fails where there is no terminal, and then nobody is there to read.
    // SAFETY: takes a number.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

/// Free and total bytes of memory.
pub fn memory() -> Result<(u64, u64)> {
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: the struct says its own size and outlives the call.
    check(unsafe { GlobalMemoryStatusEx(&mut status) })?;
    Ok((status.ullAvailPhys, status.ullTotalPhys))
}

/// Every process: its number, the number of the one that started it, and the name of its program.
pub fn processes() -> Result<Vec<(u32, u32, String)>> {
    // SAFETY: takes numbers.
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw == INVALID_HANDLE_VALUE {
        return Err(Error::last_os_error());
    }
    // SAFETY: the handle is open and nobody else closes it.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut found = Vec::new();
    // SAFETY: the handle is open, and the struct says its own size and outlives the calls.
    let mut more = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) };
    while more != 0 {
        let end = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
        found.push((entry.th32ProcessID, entry.th32ParentProcessID, String::from_utf16_lossy(&entry.szExeFile[..end])));
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) };
    }
    Ok(found)
}

/// The memory a process asked for itself, and its program's file where Windows tells it.
pub fn process_memory(pid: u32) -> Result<(u64, Option<String>)> {
    // SAFETY: takes numbers.
    let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if raw.is_null() {
        return Err(Error::last_os_error());
    }
    // SAFETY: the handle is open and nobody else closes it.
    let process = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
    // SAFETY: the handle is open. The size given is that of the longer struct, which starts like the one asked for.
    check(unsafe {
        K32GetProcessMemoryInfo(process.as_raw_handle(), (&raw mut counters).cast(), size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32)
    })?;
    let mut file = [0u16; 1024];
    let mut length = file.len() as u32;
    // SAFETY: the handle is open, and `length` is how much room `file` has.
    let named = unsafe { QueryFullProcessImageNameW(process.as_raw_handle(), 0, file.as_mut_ptr(), &mut length) } != 0;
    Ok((counters.PrivateUsage as u64, named.then(|| String::from_utf16_lossy(&file[..length as usize]))))
}
