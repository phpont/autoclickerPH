use std::ptr::{null, null_mut};
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock, mpsc};
use std::thread::{self, JoinHandle};

use windows_sys::Win32::Foundation::{GetLastError, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_INJECTED,
    LLKHF_LOWER_IL_INJECTED, LLMHF_INJECTED, LLMHF_LOWER_IL_INJECTED, MSG, MSLLHOOKSTRUCT,
    PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MBUTTONDOWN, WM_MBUTTONUP, WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN,
    WM_SYSKEYUP, WM_XBUTTONDOWN, WM_XBUTTONUP, XBUTTON1, XBUTTON2,
};

use crate::input::resolve_keyboard;
use crate::shared::Shared;

static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();

struct Hook(HHOOK);

impl Hook {
    fn install(
        id: i32,
        proc: unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT,
    ) -> Result<Self, u32> {
        let module = unsafe { GetModuleHandleW(null()) };
        if module.is_null() {
            return Err(unsafe { GetLastError() });
        }
        let hook = unsafe { SetWindowsHookExW(id, Some(proc), module, 0) };
        if hook.is_null() {
            Err(unsafe { GetLastError() })
        } else {
            Ok(Self(hook))
        }
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        unsafe {
            UnhookWindowsHookEx(self.0);
        }
    }
}

pub fn spawn(shared: Arc<Shared>) -> Result<JoinHandle<()>, String> {
    if SHARED.set(Arc::clone(&shared)).is_err() {
        return Err("Input hooks were already started".to_owned());
    }
    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
    let handle = thread::Builder::new()
        .name("autoclicker-hook".to_owned())
        .spawn(move || hook_thread(&shared, ready_tx))
        .map_err(|error| format!("Failed to start the input thread: {error}"))?;

    match ready_rx.recv() {
        Ok(Ok(())) => Ok(handle),
        Ok(Err(error)) => {
            let _ = handle.join();
            Err(error)
        }
        Err(_) => {
            let _ = handle.join();
            Err("Input thread terminated during startup".to_owned())
        }
    }
}

pub fn request_quit(shared: &Shared) -> bool {
    let thread_id = shared.hook_thread_id.load(Ordering::Acquire);
    thread_id != 0 && unsafe { PostThreadMessageW(thread_id, WM_QUIT, 0, 0) != 0 }
}

fn hook_thread(shared: &Shared, ready_tx: mpsc::SyncSender<Result<(), String>>) {
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }

    let mut message: MSG = unsafe { std::mem::zeroed() };
    unsafe {
        PeekMessageW(&mut message, null_mut(), 0, 0, PM_NOREMOVE);
    }

    let hooks = Hook::install(WH_MOUSE_LL, mouse_proc)
        .map_err(|error| format!("Failed to install the mouse hook. Win32 {error}"))
        .and_then(|mouse| {
            Hook::install(WH_KEYBOARD_LL, keyboard_proc)
                .map(|keyboard| (mouse, keyboard))
                .map_err(|error| format!("Failed to install the keyboard hook. Win32 {error}"))
        });
    let _hooks = match hooks {
        Ok(hooks) => hooks,
        Err(error) => {
            let _ = ready_tx.send(Err(error));
            return;
        }
    };

    shared
        .hook_thread_id
        .store(unsafe { GetCurrentThreadId() }, Ordering::Release);
    if ready_tx.send(Ok(())).is_err() {
        shared.hook_thread_id.store(0, Ordering::Release);
        return;
    }

    loop {
        match unsafe { GetMessageW(&mut message, null_mut(), 0, 0) } {
            0 => break,
            -1 => {
                shared.set_hook_failure(unsafe { GetLastError() });
                break;
            }
            _ => {}
        }
    }

    shared.hook_thread_id.store(0, Ordering::Release);
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && lparam != 0 {
        let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        if let Some((vk, down)) =
            keyboard_event(wparam as u32, info.vkCode, info.flags, info.scanCode)
            && let Some(shared) = SHARED.get()
        {
            shared.on_physical(vk, down, None);
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && lparam != 0 {
        let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
        if let Some((vk, down)) = mouse_event(wparam as u32, info.mouseData, info.flags)
            && let Some(shared) = SHARED.get()
        {
            shared.on_physical(vk, down, Some((info.pt.x, info.pt.y)));
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}

fn keyboard_event(message: u32, vk: u32, flags: u32, scan_code: u32) -> Option<(u8, bool)> {
    if flags & (LLKHF_INJECTED | LLKHF_LOWER_IL_INJECTED) != 0 {
        return None;
    }
    let down = match message {
        WM_KEYDOWN | WM_SYSKEYDOWN => true,
        WM_KEYUP | WM_SYSKEYUP => false,
        _ => return None,
    };
    resolve_keyboard(vk, flags & LLKHF_EXTENDED != 0, scan_code).map(|vk| (vk, down))
}

fn mouse_event(message: u32, mouse_data: u32, flags: u32) -> Option<(u8, bool)> {
    if flags & (LLMHF_INJECTED | LLMHF_LOWER_IL_INJECTED) != 0 {
        return None;
    }
    match message {
        WM_LBUTTONDOWN => Some((0x01, true)),
        WM_LBUTTONUP => Some((0x01, false)),
        WM_RBUTTONDOWN => Some((0x02, true)),
        WM_RBUTTONUP => Some((0x02, false)),
        WM_MBUTTONDOWN => Some((0x04, true)),
        WM_MBUTTONUP => Some((0x04, false)),
        WM_XBUTTONDOWN | WM_XBUTTONUP => {
            let vk = match (mouse_data >> 16) as u16 {
                XBUTTON1 => 0x05,
                XBUTTON2 => 0x06,
                _ => return None,
            };
            Some((vk, message == WM_XBUTTONDOWN))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{WM_MOUSEMOVE, WM_MOUSEWHEEL};

    #[test]
    fn injected_events_are_never_forwarded() {
        for flag in [
            LLKHF_INJECTED,
            LLKHF_LOWER_IL_INJECTED,
            LLKHF_INJECTED | LLKHF_LOWER_IL_INJECTED,
        ] {
            assert_eq!(keyboard_event(WM_KEYDOWN, 0x56, flag, 0x2F), None);
        }
        for flag in [LLMHF_INJECTED, LLMHF_LOWER_IL_INJECTED] {
            assert_eq!(mouse_event(WM_LBUTTONDOWN, 0, flag), None);
            assert_eq!(mouse_event(WM_XBUTTONDOWN, 1 << 16, flag), None);
        }
        assert_eq!(
            keyboard_event(WM_KEYDOWN, 0x56, 0, 0x2F),
            Some((0x56, true))
        );
        assert_eq!(
            keyboard_event(WM_SYSKEYUP, 0x56, 0, 0x2F),
            Some((0x56, false))
        );
    }

    #[test]
    fn mouse_buttons_map_to_catalog_identities() {
        assert_eq!(mouse_event(WM_LBUTTONDOWN, 0, 0), Some((0x01, true)));
        assert_eq!(mouse_event(WM_RBUTTONUP, 0, 0), Some((0x02, false)));
        assert_eq!(mouse_event(WM_MBUTTONDOWN, 0, 0), Some((0x04, true)));
        assert_eq!(mouse_event(WM_XBUTTONDOWN, 1 << 16, 0), Some((0x05, true)));
        assert_eq!(mouse_event(WM_XBUTTONUP, 2 << 16, 0), Some((0x06, false)));
        assert_eq!(mouse_event(WM_XBUTTONDOWN, 3 << 16, 0), None);
        assert_eq!(mouse_event(WM_MOUSEMOVE, 0, 0), None);
        assert_eq!(mouse_event(WM_MOUSEWHEEL, 120 << 16, 0), None);
    }

    #[test]
    fn keyboard_aliases_and_extended_flag_are_respected() {
        assert_eq!(
            keyboard_event(WM_KEYDOWN, 0x25, LLKHF_EXTENDED, 0x4B),
            Some((0x25, true))
        );
        assert_eq!(keyboard_event(WM_KEYDOWN, 0x25, 0, 0x4B), None);
        assert_eq!(keyboard_event(WM_KEYDOWN, 0x0D, LLKHF_EXTENDED, 0x1C), None);
        assert_eq!(keyboard_event(WM_KEYDOWN, 0x14, 0, 0x3A), None);
    }
}
