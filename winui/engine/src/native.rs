use anyhow::{Result, ensure};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
};
use windows_sys::Win32::{
    Foundation::CloseHandle,
    System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    },
    UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
};

#[derive(Default, Clone)]
pub struct SessionSignal(Arc<AtomicBool>);

impl SessionSignal {
    pub fn request_repaint(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn pending(&self) -> bool {
        self.0.swap(false, Ordering::Acquire) || Arc::strong_count(&self.0) == 1
    }
}

// The original tracker already ignores its own process. The separate WinUI
// controller must be excluded too, including its Stop/Skip controls.
static CONTROLLER: AtomicU32 = AtomicU32::new(0);

pub fn check_controller(window: isize, owner: u32) -> Result<()> {
    let mut pid = 0;
    ensure!(
        window != 0
            && owner != 0
            && unsafe { GetForegroundWindow() } as isize == window
            && unsafe { GetWindowThreadProcessId(window as _, &mut pid) } != 0
            && pid == owner,
        "Bring Ghost to the foreground and review the session again."
    );
    CONTROLLER.store(pid, Ordering::Release);
    Ok(())
}

pub fn executable(pid: u32) -> Option<PathBuf> {
    if pid == CONTROLLER.load(Ordering::Acquire) || pid == std::process::id() {
        return None;
    }
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return None;
    }
    let mut path = [0; 1024];
    let mut len = path.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len) };
    unsafe { CloseHandle(process) };
    if ok == 0 {
        return None;
    }
    let name = PathBuf::from(String::from_utf16(path.get(..len as usize)?).ok()?);
    name.file_name().map(PathBuf::from)
}
