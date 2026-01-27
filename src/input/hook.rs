use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::thread;

use crate::error::{ClickerError, Result};

#[cfg(windows)]
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, MSLLHOOKSTRUCT, MSG, WH_MOUSE_LL, WM_LBUTTONDOWN, WM_LBUTTONUP,
};

const LLMHF_INJECTED: u32 = 0x00000001;

static LEFT_HELD: AtomicBool = AtomicBool::new(false);
static HOOK_HANDLE: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(ptr::null_mut());
static HOOK_THREAD_RUNNING: AtomicBool = AtomicBool::new(false);

#[cfg(windows)]
unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let info = &*(lparam as *const MSLLHOOKSTRUCT);
        let is_injected = (info.flags & LLMHF_INJECTED) != 0;

        if !is_injected {
            match wparam as u32 {
                WM_LBUTTONDOWN => LEFT_HELD.store(true, Ordering::SeqCst),
                WM_LBUTTONUP => LEFT_HELD.store(false, Ordering::SeqCst),
                _ => {}
            }
        }
    }

    let handle = HOOK_HANDLE.load(Ordering::SeqCst);
    CallNextHookEx(handle, code, wparam, lparam)
}

#[cfg(windows)]
pub fn install_hook() -> Result<()> {
    if HOOK_THREAD_RUNNING.load(Ordering::SeqCst) {
        return Ok(());
    }

    let (tx, rx) = std::sync::mpsc::channel();

    thread::spawn(move || {
        unsafe {
            let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), ptr::null_mut(), 0);

            if hook.is_null() {
                let _ = tx.send(Err(ClickerError::HookInstallFailed));
                return;
            }

            HOOK_HANDLE.store(hook, Ordering::SeqCst);
            HOOK_THREAD_RUNNING.store(true, Ordering::SeqCst);
            let _ = tx.send(Ok(()));

            let mut msg: MSG = std::mem::zeroed();
            while HOOK_THREAD_RUNNING.load(Ordering::SeqCst) {
                let ret = GetMessageW(&mut msg, ptr::null_mut(), 0, 0);
                if ret == 0 || ret == -1 {
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let h = HOOK_HANDLE.load(Ordering::SeqCst);
            if !h.is_null() {
                UnhookWindowsHookEx(h);
            }
        }
    });

    rx.recv().map_err(|_| ClickerError::HookInstallFailed)?
}

#[cfg(windows)]
pub fn uninstall_hook() {
    HOOK_THREAD_RUNNING.store(false, Ordering::SeqCst);
    LEFT_HELD.store(false, Ordering::SeqCst);
}

pub fn is_left_held() -> bool {
    LEFT_HELD.load(Ordering::SeqCst)
}

#[cfg(not(windows))]
pub fn install_hook() -> Result<()> {
    Err(ClickerError::HookInstallFailed)
}

#[cfg(not(windows))]
pub fn uninstall_hook() {}
