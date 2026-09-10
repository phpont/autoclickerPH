use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use windows_sys::Win32::Foundation::{GetLastError, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, GetWindowRect, LLMHF_INJECTED,
    LLMHF_LOWER_IL_INJECTED, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW, PostThreadMessageW,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_MOUSE_LL, WM_APP, WM_LBUTTONDOWN,
    WM_LBUTTONUP,
};

use crate::shared::{ErrorKind, Shared, debug_log};

const WM_APP_HOOK_SYNC: u32 = WM_APP + 20;
const WM_APP_HOOK_QUIT: u32 = WM_APP + 21;
const WM_APP_PHYSICAL_DOWN: u32 = WM_APP + 22;
const WM_APP_PHYSICAL_UP: u32 = WM_APP + 23;

pub fn spawn(shared: Arc<Shared>) -> Result<JoinHandle<()>, String> {
    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
    let handle = thread::Builder::new()
        .name("autoclicker-hook".to_owned())
        .spawn(move || hook_thread(shared, ready_tx))
        .map_err(|error| error.to_string())?;

    match ready_rx.recv() {
        Ok(Ok(())) => Ok(handle),
        Ok(Err(error)) => {
            let _ = handle.join();
            Err(error)
        }
        Err(error) => {
            let _ = handle.join();
            Err(error.to_string())
        }
    }
}

pub fn request_sync(shared: &Shared) -> bool {
    post_hook_message(shared, WM_APP_HOOK_SYNC)
}

pub fn request_quit(shared: &Shared) -> bool {
    post_hook_message(shared, WM_APP_HOOK_QUIT)
}

fn post_hook_message(shared: &Shared, message: u32) -> bool {
    let thread_id = shared.hook_thread_id.load(Ordering::Acquire);
    if thread_id == 0 {
        return false;
    }

    unsafe { PostThreadMessageW(thread_id, message, 0, 0) != 0 }
}

fn hook_thread(shared: Arc<Shared>, ready_tx: mpsc::SyncSender<Result<(), String>>) {
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }

    let thread_id = unsafe { GetCurrentThreadId() };
    shared.hook_thread_id.store(thread_id, Ordering::Release);

    let mut message: MSG = unsafe { std::mem::zeroed() };
    unsafe {
        PeekMessageW(&mut message, null_mut(), 0, 0, PM_NOREMOVE);
    }

    if ready_tx.send(Ok(())).is_err() {
        shared.hook_thread_id.store(0, Ordering::Release);
        return;
    }

    debug_log("HOOK_THREAD_READY");
    let mut hook = null_mut();
    let mut ui_hold = false;

    loop {
        let result = unsafe { GetMessageW(&mut message, null_mut(), 0, 0) };
        if result == -1 {
            shared.set_error(ErrorKind::HookLoop, unsafe { GetLastError() });
            break;
        }
        if result == 0 {
            break;
        }

        match message.message {
            WM_APP_HOOK_SYNC => sync_hook(&shared, &mut hook, &mut ui_hold),
            WM_APP_HOOK_QUIT => break,
            WM_APP_PHYSICAL_DOWN => {
                let point = POINT {
                    x: message.wParam as u32 as i32,
                    y: message.lParam as i32,
                };
                process_physical_down(&shared, &mut ui_hold, point);
            }
            WM_APP_PHYSICAL_UP => process_physical_up(&shared, &mut ui_hold),
            _ => unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            },
        }
    }

    if !hook.is_null() {
        unsafe {
            UnhookWindowsHookEx(hook);
        }
    }

    shared.hook_installed.store(false, Ordering::Release);
    shared.physical_down.store(false, Ordering::Release);
    shared.hook_thread_id.store(0, Ordering::Release);
    shared.signal_input();
    shared.signal_hook();
    debug_log("HOOK_THREAD_STOPPED");
}

fn sync_hook(shared: &Shared, hook: &mut *mut core::ffi::c_void, ui_hold: &mut bool) {
    let should_install = shared.enabled_requested.load(Ordering::Acquire)
        && shared.session_active.load(Ordering::Acquire);

    if should_install && (*hook).is_null() {
        let module = unsafe { GetModuleHandleW(null()) };
        if module.is_null() {
            let error = unsafe { GetLastError() };
            shared.hook_installed.store(false, Ordering::Release);
            shared.set_error(ErrorKind::HookInstall, error);
            shared.signal_hook();
            return;
        }

        *hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), module, 0) };
        if (*hook).is_null() {
            let error = unsafe { GetLastError() };
            shared.hook_installed.store(false, Ordering::Release);
            shared.set_error(ErrorKind::HookInstall, error);
            debug_log("HOOK_INSTALL_FAILED");
        } else {
            shared.hook_installed.store(true, Ordering::Release);
            debug_log("HOOK_INSTALLED");
        }
    } else if !should_install && !(*hook).is_null() {
        unsafe {
            UnhookWindowsHookEx(*hook);
        }
        *hook = null_mut();
        *ui_hold = false;
        shared.hook_installed.store(false, Ordering::Release);
        shared.physical_down.store(false, Ordering::Release);
        shared.signal_input();
        debug_log("HOOK_REMOVED");
    }

    shared.signal_hook();
}

fn process_physical_down(shared: &Shared, ui_hold: &mut bool, point: POINT) {
    if point_inside_ui(shared, point) {
        *ui_hold = true;
        return;
    }

    *ui_hold = false;
    shared.physical_down.store(true, Ordering::Release);
    shared.signal_input();
    debug_log("PHYSICAL_DOWN");
}

fn process_physical_up(shared: &Shared, ui_hold: &mut bool) {
    if std::mem::take(ui_hold) {
        return;
    }

    shared.physical_down.store(false, Ordering::Release);
    shared.signal_input();
    debug_log("PHYSICAL_UP");
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code < 0 {
        return unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) };
    }

    let message = wparam as u32;
    if message != WM_LBUTTONDOWN && message != WM_LBUTTONUP {
        return unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) };
    }

    if lparam == 0 {
        return unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) };
    }

    let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
    if info.flags & (LLMHF_INJECTED | LLMHF_LOWER_IL_INJECTED) != 0 {
        return unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) };
    }

    let posted_message = if message == WM_LBUTTONDOWN {
        WM_APP_PHYSICAL_DOWN
    } else {
        WM_APP_PHYSICAL_UP
    };

    let thread_id = unsafe { GetCurrentThreadId() };
    unsafe {
        PostThreadMessageW(
            thread_id,
            posted_message,
            info.pt.x as u32 as usize,
            info.pt.y as isize,
        );
    }

    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}

fn point_inside_ui(shared: &Shared, point: POINT) -> bool {
    let hwnd = shared.ui_hwnd.load(Ordering::Acquire);
    if hwnd == 0 {
        return false;
    }

    let mut rect: RECT = unsafe { std::mem::zeroed() };
    if unsafe { GetWindowRect(hwnd as _, &mut rect) } == 0 {
        return false;
    }

    point.x >= rect.left && point.x < rect.right && point.y >= rect.top && point.y < rect.bottom
}
