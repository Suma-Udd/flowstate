//! Looks at running programs from the outside, the same way for both apps.

use std::collections::HashMap;

use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation};
use windows_sys::Win32::Foundation::{
    CloseHandle, FILETIME, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, RECT, UNICODE_STRING,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
};

struct Handle(HANDLE);

impl Handle {
    fn open(pid: u32, access: u32) -> Option<Self> {
        let handle = unsafe { OpenProcess(access, 0, pid) };
        (!handle.is_null()).then_some(Self(handle))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub struct Process {
    pub pid: u32,
    parent: u32,
    pub name: String,
}

pub fn all() -> Vec<Process> {
    let mut found = Vec::new();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return found;
        }
        let snapshot = Handle(snapshot);
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot.0, &mut entry);
        while more != 0 {
            let end = entry
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(entry.szExeFile.len());
            found.push(Process {
                pid: entry.th32ProcessID,
                parent: entry.th32ParentProcessID,
                name: String::from_utf16_lossy(&entry.szExeFile[..end]),
            });
            more = Process32NextW(snapshot.0, &mut entry);
        }
    }
    found
}

fn ticks(time: FILETIME) -> u64 {
    (time.dwHighDateTime as u64) << 32 | time.dwLowDateTime as u64
}

/// Start time and used processor time, both in 100 ns steps.
fn times(pid: u32) -> Option<(u64, u64)> {
    let handle = Handle::open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    unsafe {
        let mut times: [FILETIME; 4] = std::mem::zeroed();
        let [created, ended, kernel, user] = &mut times;
        (GetProcessTimes(handle.0, created, ended, kernel, user) != 0)
            .then(|| (ticks(*created), ticks(*kernel) + ticks(*user)))
    }
}

/// The program and everything it started. A process id can be used again
/// later, so a "child" older than its parent does not count.
pub fn tree(root: u32) -> Vec<u32> {
    let processes = all();
    let mut started: HashMap<u32, u64> = HashMap::new();
    let mut found = vec![root];
    started.insert(root, times(root).map_or(0, |(created, _)| created));
    let mut at = 0;
    while at < found.len() {
        let parent = found[at];
        for process in processes.iter().filter(|p| p.parent == parent && p.pid != parent) {
            if started.contains_key(&process.pid) {
                continue;
            }
            let Some((created, _)) = times(process.pid) else {
                continue;
            };
            if created >= started[&parent] {
                started.insert(process.pid, created);
                found.push(process.pid);
            }
        }
        at += 1;
    }
    found
}

/// Processor time used so far, in seconds, per process.
pub fn cpu_seconds(pids: &[u32]) -> HashMap<u32, f64> {
    pids.iter()
        .filter_map(|pid| Some((*pid, times(*pid)?.1 as f64 / 1e7)))
        .collect()
}

/// The number Task Manager shows as memory: what only this process uses.
pub fn memory(pid: u32) -> Option<u64> {
    let handle = Handle::open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    unsafe {
        let mut counters: PROCESS_MEMORY_COUNTERS_EX2 = std::mem::zeroed();
        let size = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
        counters.cb = size;
        let pointer = &mut counters as *mut _ as *mut PROCESS_MEMORY_COUNTERS;
        (GetProcessMemoryInfo(handle.0, pointer, size) != 0).then_some(counters.PrivateWorkingSetSize as u64)
    }
}

pub fn command_line(pid: u32) -> String {
    let Some(handle) = Handle::open(pid, PROCESS_QUERY_LIMITED_INFORMATION) else {
        return String::new();
    };
    unsafe {
        let mut length = 0u32;
        NtQueryInformationProcess(
            handle.0,
            ProcessCommandLineInformation,
            std::ptr::null_mut(),
            0,
            &mut length,
        );
        // u64 keeps the structure at the front correctly aligned.
        let mut buffer = vec![0u64; length as usize / 8 + 1];
        let size = (buffer.len() * 8) as u32;
        let status = NtQueryInformationProcess(
            handle.0,
            ProcessCommandLineInformation,
            buffer.as_mut_ptr() as *mut _,
            size,
            &mut length,
        );
        if status < 0 || (length as usize) < size_of::<UNICODE_STRING>() {
            return String::new();
        }
        let text = &*(buffer.as_ptr() as *const UNICODE_STRING);
        if text.Buffer.is_null() {
            return String::new();
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(text.Buffer, text.Length as usize / 2))
    }
}

/// Waits for a program to end.
pub fn wait_for_exit(pid: u32, limit_ms: u32) {
    if let Some(handle) = Handle::open(pid, PROCESS_SYNCHRONIZE) {
        unsafe { WaitForSingleObject(handle.0, limit_ms) };
    }
}

/// The first normal, visible window of these processes.
pub fn main_window(pids: &[u32]) -> Option<isize> {
    struct Search<'a> {
        pids: &'a [u32],
        found: Option<isize>,
    }
    unsafe extern "system" fn visit(window: HWND, data: LPARAM) -> i32 {
        let search = &mut *(data as *mut Search);
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        let mut area: RECT = std::mem::zeroed();
        // Bigger than the recording pill of either app.
        if search.pids.contains(&pid)
            && IsWindowVisible(window) != 0
            && GetWindowRect(window, &mut area) != 0
            && area.right - area.left >= 500
            && area.bottom - area.top >= 400
        {
            search.found = Some(window as isize);
            return 0;
        }
        1
    }
    let mut search = Search { pids, found: None };
    unsafe { EnumWindows(Some(visit), &mut search as *mut _ as LPARAM) };
    search.found
}

/// The same as clicking the X.
pub fn close_window(window: isize) {
    unsafe { PostMessageW(window as HWND, WM_CLOSE, 0, 0) };
}
