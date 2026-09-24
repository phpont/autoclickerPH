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
    CallNextHookEx, DispatchMessageW, GetMessageW, GetWindowRect, KBDLLHOOKSTRUCT, LLKHF_INJECTED,
    LLKHF_LOWER_IL_INJECTED, LLMHF_INJECTED, LLMHF_LOWER_IL_INJECTED, MSG, MSLLHOOKSTRUCT,
    PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_APP, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN,
    WM_SYSKEYUP, WM_XBUTTONDOWN, WM_XBUTTONUP, XBUTTON1, XBUTTON2,
};

use crate::bind;
use crate::shared::{ErrorKind, Shared, debug_log};

const WM_APP_HOOK_SYNC: u32 = WM_APP + 20;
const WM_APP_HOOK_QUIT: u32 = WM_APP + 21;
const WM_APP_PHYSICAL_DOWN: u32 = WM_APP + 22;
const WM_APP_PHYSICAL_UP: u32 = WM_APP + 23;
const WM_APP_BIND_DOWN: u32 = WM_APP + 24;
const WM_APP_BIND_UP: u32 = WM_APP + 25;

struct Hooks {
    mouse: *mut core::ffi::c_void,
    keyboard: *mut core::ffi::c_void,
}

impl Hooks {
    fn new() -> Self {
        Self {
            mouse: null_mut(),
            keyboard: null_mut(),
        }
    }
}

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

    let mut hooks = Hooks::new();
    let mut ui_hold = false;
    let mut bind_down = false;
    let mut observed_bind = shared.toggle_vk.load(Ordering::Acquire);

    sync_hooks(
        &shared,
        &mut hooks,
        &mut ui_hold,
        &mut bind_down,
        &mut observed_bind,
    );

    if ready_tx.send(Ok(())).is_err() {
        unhook_all(&mut hooks);
        shared.hook_thread_id.store(0, Ordering::Release);
        return;
    }

    debug_log("HOOK_THREAD_READY");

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
            WM_APP_HOOK_SYNC => sync_hooks(
                &shared,
                &mut hooks,
                &mut ui_hold,
                &mut bind_down,
                &mut observed_bind,
            ),
            WM_APP_HOOK_QUIT => break,
            WM_APP_PHYSICAL_DOWN => {
                let point = POINT {
                    x: message.wParam as u32 as i32,
                    y: message.lParam as i32,
                };
                process_physical_down(&shared, &mut ui_hold, point);
            }
            WM_APP_PHYSICAL_UP => process_physical_up(&shared, &mut ui_hold),
            WM_APP_BIND_DOWN | WM_APP_BIND_UP => {
                let changed = process_bind_event(
                    &shared,
                    &mut bind_down,
                    message.wParam as u32,
                    message.message == WM_APP_BIND_DOWN,
                );

                if changed {
                    sync_hooks(
                        &shared,
                        &mut hooks,
                        &mut ui_hold,
                        &mut bind_down,
                        &mut observed_bind,
                    );
                }
            }
            _ => unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            },
        }
    }

    unhook_all(&mut hooks);
    shared.bind_capture_active.store(false, Ordering::Release);
    shared.hook_installed.store(false, Ordering::Release);
    shared.physical_down.store(false, Ordering::Release);
    shared.hook_thread_id.store(0, Ordering::Release);
    shared.signal_input();
    shared.signal_hook();
    debug_log("HOOK_THREAD_STOPPED");
}

fn sync_hooks(
    shared: &Shared,
    hooks: &mut Hooks,
    ui_hold: &mut bool,
    bind_down: &mut bool,
    observed_bind: &mut u32,
) {
    let session_active = shared.session_active.load(Ordering::Acquire);
    let capturing = shared.bind_capture_active.load(Ordering::Acquire);
    let bind_vk = shared.toggle_vk.load(Ordering::Acquire);

    if bind_vk != *observed_bind {
        *bind_down = false;
        *observed_bind = bind_vk;
    }

    if !session_active {
        *bind_down = false;
    }

    let mouse_needed = session_active
        && (capturing
            || bind::is_mouse_bind(bind_vk)
            || shared.enabled_requested.load(Ordering::Acquire));
    let keyboard_needed = session_active && (capturing || !bind::is_mouse_bind(bind_vk));

    sync_mouse_hook(shared, &mut hooks.mouse, mouse_needed, ui_hold);
    sync_keyboard_hook(&mut hooks.keyboard, keyboard_needed);

    shared.signal_hook();
}

fn sync_mouse_hook(
    shared: &Shared,
    hook: &mut *mut core::ffi::c_void,
    needed: bool,
    ui_hold: &mut bool,
) {
    if needed && (*hook).is_null() {
        let module = unsafe { GetModuleHandleW(null()) };
        if module.is_null() {
            mouse_hook_failed(shared, unsafe { GetLastError() });
            return;
        }

        *hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), module, 0) };
        if (*hook).is_null() {
            mouse_hook_failed(shared, unsafe { GetLastError() });
            return;
        }

        shared.hook_installed.store(true, Ordering::Release);
        debug_log("MOUSE_HOOK_INSTALLED");
    } else if !needed && !(*hook).is_null() {
        unsafe {
            UnhookWindowsHookEx(*hook);
        }
        *hook = null_mut();
        *ui_hold = false;
        shared.hook_installed.store(false, Ordering::Release);
        shared.physical_down.store(false, Ordering::Release);
        shared.signal_input();
        debug_log("MOUSE_HOOK_REMOVED");
    }
}

fn sync_keyboard_hook(hook: &mut *mut core::ffi::c_void, needed: bool) {
    if needed && (*hook).is_null() {
        let module = unsafe { GetModuleHandleW(null()) };
        if module.is_null() {
            debug_log(&format!("KEYBOARD_HOOK_MODULE_FAILED WIN32={}", unsafe {
                GetLastError()
            }));
            return;
        }

        *hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), module, 0) };
        if (*hook).is_null() {
            debug_log(&format!("KEYBOARD_HOOK_INSTALL_FAILED WIN32={}", unsafe {
                GetLastError()
            }));
            return;
        }

        debug_log("KEYBOARD_HOOK_INSTALLED");
    } else if !needed && !(*hook).is_null() {
        unsafe {
            UnhookWindowsHookEx(*hook);
        }
        *hook = null_mut();
        debug_log("KEYBOARD_HOOK_REMOVED");
    }
}

fn mouse_hook_failed(shared: &Shared, error: u32) {
    shared.hook_installed.store(false, Ordering::Release);
    if shared.enabled_requested.load(Ordering::Acquire) {
        shared.set_error(ErrorKind::HookInstall, error);
    }
    debug_log(&format!("MOUSE_HOOK_INSTALL_FAILED WIN32={error}"));
}

fn unhook_all(hooks: &mut Hooks) {
    if !hooks.keyboard.is_null() {
        unsafe {
            UnhookWindowsHookEx(hooks.keyboard);
        }
        hooks.keyboard = null_mut();
    }

    if !hooks.mouse.is_null() {
        unsafe {
            UnhookWindowsHookEx(hooks.mouse);
        }
        hooks.mouse = null_mut();
    }
}

fn process_bind_event(shared: &Shared, bind_down: &mut bool, vk: u32, down: bool) -> bool {
    if down && shared.bind_capture_active.load(Ordering::Acquire) {
        if vk == bind::VK_ESCAPE {
            shared.set_bind_capture_active(false);
            *bind_down = false;
            debug_log("BIND_CAPTURE_CANCELLED");
            return true;
        }

        if bind::is_supported(vk) {
            shared.set_toggle_vk(vk);
            shared.set_bind_capture_active(false);
            *bind_down = false;
            debug_log(&format!("BIND_CHANGED VK={vk}"));
            return true;
        }

        return false;
    }

    let configured = shared.toggle_vk.load(Ordering::Acquire);
    if vk != configured {
        return false;
    }

    if down {
        if *bind_down {
            return false;
        }

        *bind_down = true;
        let enabled = shared.toggle_enabled_requested();
        debug_log(if enabled {
            "BIND_TOGGLE_ON"
        } else {
            "BIND_TOGGLE_OFF"
        });
        true
    } else {
        *bind_down = false;
        false
    }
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
    if code < 0 || lparam == 0 {
        return unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) };
    }

    let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
    if info.flags & (LLMHF_INJECTED | LLMHF_LOWER_IL_INJECTED) != 0 {
        return unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) };
    }

    let message = wparam as u32;
    let thread_id = unsafe { GetCurrentThreadId() };

    match message {
        WM_LBUTTONDOWN => unsafe {
            PostThreadMessageW(
                thread_id,
                WM_APP_PHYSICAL_DOWN,
                info.pt.x as u32 as usize,
                info.pt.y as isize,
            );
        },
        WM_LBUTTONUP => unsafe {
            PostThreadMessageW(thread_id, WM_APP_PHYSICAL_UP, 0, 0);
        },
        WM_RBUTTONDOWN => post_bind_message(thread_id, true, bind::VK_RBUTTON),
        WM_RBUTTONUP => post_bind_message(thread_id, false, bind::VK_RBUTTON),
        WM_MBUTTONDOWN => post_bind_message(thread_id, true, bind::VK_MBUTTON),
        WM_MBUTTONUP => post_bind_message(thread_id, false, bind::VK_MBUTTON),
        WM_XBUTTONDOWN | WM_XBUTTONUP => {
            let xbutton = ((info.mouseData >> 16) & 0xFFFF) as u16;
            let vk = match xbutton {
                XBUTTON1 => bind::VK_XBUTTON1,
                XBUTTON2 => bind::VK_XBUTTON2,
                _ => 0,
            };

            if vk != 0 {
                post_bind_message(thread_id, message == WM_XBUTTONDOWN, vk);
            }
        }
        _ => {}
    }

    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code < 0 || lparam == 0 {
        return unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) };
    }

    let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
    if info.flags & (LLKHF_INJECTED | LLKHF_LOWER_IL_INJECTED) != 0 {
        return unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) };
    }

    let down = match wparam as u32 {
        WM_KEYDOWN | WM_SYSKEYDOWN => true,
        WM_KEYUP | WM_SYSKEYUP => false,
        _ => return unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) },
    };

    post_bind_message(unsafe { GetCurrentThreadId() }, down, info.vkCode);

    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}

fn post_bind_message(thread_id: u32, down: bool, vk: u32) {
    let message = if down {
        WM_APP_BIND_DOWN
    } else {
        WM_APP_BIND_UP
    };

    unsafe {
        PostThreadMessageW(thread_id, message, vk as usize, 0);
    }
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
