use std::ptr::null;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, HWND};
use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const MIN_CPS: u32 = 1;
pub const MAX_CPS: u32 = 100;
pub const DEFAULT_CPS: u32 = 20;
pub const WM_APP_STATE_CHANGED: u32 = WM_APP + 1;
pub const WM_APP_BIND_CHANGED: u32 = WM_APP + 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum RuntimeState {
    Disabled = 0,
    Arming = 1,
    AwaitRelease = 2,
    Armed = 3,
    Clicking = 4,
    Paused = 5,
    Error = 6,
}

impl RuntimeState {
    pub fn from_raw(value: u32) -> Self {
        match value {
            1 => Self::Arming,
            2 => Self::AwaitRelease,
            3 => Self::Armed,
            4 => Self::Clicking,
            5 => Self::Paused,
            6 => Self::Error,
            _ => Self::Disabled,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum ErrorKind {
    None = 0,
    HookInstall = 1,
    TimerCreate = 2,
    TimerArm = 3,
    PerformanceCounter = 4,
    SendInput = 5,
    Wait = 6,
    HookLoop = 7,
}

pub struct Signals {
    pub control: usize,
    pub input: usize,
    pub hook: usize,
    pub shutdown: usize,
}

impl Signals {
    pub fn new() -> Result<Self, u32> {
        let control = create_auto_reset_event()?;
        let input = match create_auto_reset_event() {
            Ok(value) => value,
            Err(error) => {
                close_raw(control);
                return Err(error);
            }
        };
        let hook = match create_auto_reset_event() {
            Ok(value) => value,
            Err(error) => {
                close_raw(input);
                close_raw(control);
                return Err(error);
            }
        };
        let shutdown = match create_auto_reset_event() {
            Ok(value) => value,
            Err(error) => {
                close_raw(hook);
                close_raw(input);
                close_raw(control);
                return Err(error);
            }
        };

        Ok(Self {
            control,
            input,
            hook,
            shutdown,
        })
    }
}

impl Drop for Signals {
    fn drop(&mut self) {
        close_raw(self.shutdown);
        close_raw(self.hook);
        close_raw(self.input);
        close_raw(self.control);
    }
}

pub struct Shared {
    pub signals: Signals,
    pub enabled_requested: AtomicBool,
    pub session_active: AtomicBool,
    pub physical_down: AtomicBool,
    pub hook_installed: AtomicBool,
    pub cps: AtomicU32,
    pub toggle_vk: AtomicU32,
    pub bind_capture_active: AtomicBool,
    pub state: AtomicU32,
    pub error_kind: AtomicU32,
    pub win32_error: AtomicU32,
    pub ui_hwnd: AtomicUsize,
    pub hook_thread_id: AtomicU32,
}

impl Shared {
    pub fn new(toggle_vk: u32) -> Result<Self, u32> {
        Ok(Self {
            signals: Signals::new()?,
            enabled_requested: AtomicBool::new(false),
            session_active: AtomicBool::new(true),
            physical_down: AtomicBool::new(false),
            hook_installed: AtomicBool::new(false),
            cps: AtomicU32::new(DEFAULT_CPS),
            toggle_vk: AtomicU32::new(toggle_vk),
            bind_capture_active: AtomicBool::new(false),
            state: AtomicU32::new(RuntimeState::Disabled as u32),
            error_kind: AtomicU32::new(ErrorKind::None as u32),
            win32_error: AtomicU32::new(0),
            ui_hwnd: AtomicUsize::new(0),
            hook_thread_id: AtomicU32::new(0),
        })
    }

    pub fn state(&self) -> RuntimeState {
        RuntimeState::from_raw(self.state.load(Ordering::Acquire))
    }

    pub fn set_state(&self, state: RuntimeState) {
        let previous = self.state.swap(state as u32, Ordering::AcqRel);
        if previous != state as u32 {
            self.notify_ui();
            #[cfg(debug_assertions)]
            debug_log(&format!("STATE={state:?}"));
        }
    }

    pub fn set_error(&self, kind: ErrorKind, win32_error: u32) {
        self.error_kind.store(kind as u32, Ordering::Release);
        self.win32_error.store(win32_error, Ordering::Release);
        self.set_state(RuntimeState::Error);
        #[cfg(debug_assertions)]
        debug_log(&format!("ERROR={kind:?} WIN32={win32_error}"));
    }

    pub fn clear_error(&self) {
        self.error_kind
            .store(ErrorKind::None as u32, Ordering::Release);
        self.win32_error.store(0, Ordering::Release);
    }

    pub fn set_enabled_requested(&self, enabled: bool) {
        if enabled {
            self.clear_error();
        }
        self.enabled_requested.store(enabled, Ordering::Release);
        self.signal_control();
        self.notify_ui();
    }

    pub fn toggle_enabled_requested(&self) -> bool {
        let enabled = !self.enabled_requested.fetch_xor(true, Ordering::AcqRel);
        if enabled {
            self.clear_error();
        }
        self.signal_control();
        self.notify_ui();
        enabled
    }

    pub fn set_cps(&self, cps: u32) {
        let cps = cps.clamp(MIN_CPS, MAX_CPS);
        if self.cps.swap(cps, Ordering::AcqRel) != cps {
            self.signal_control();
            self.notify_ui();
        }
    }

    pub fn set_toggle_vk(&self, vk: u32) {
        if self.toggle_vk.swap(vk, Ordering::AcqRel) != vk {
            self.notify_bind_changed();
        }
    }

    pub fn set_bind_capture_active(&self, active: bool) {
        if self.bind_capture_active.swap(active, Ordering::AcqRel) != active {
            self.notify_ui();
        }
    }

    pub fn set_session_active(&self, active: bool) {
        if self.session_active.swap(active, Ordering::AcqRel) != active {
            self.signal_control();
        }
    }

    pub fn signal_control(&self) {
        set_raw_event(self.signals.control);
    }

    pub fn signal_input(&self) {
        set_raw_event(self.signals.input);
    }

    pub fn signal_hook(&self) {
        set_raw_event(self.signals.hook);
    }

    pub fn signal_shutdown(&self) {
        set_raw_event(self.signals.shutdown);
    }

    pub fn notify_ui(&self) {
        self.post_ui_message(WM_APP_STATE_CHANGED);
    }

    pub fn notify_bind_changed(&self) {
        self.post_ui_message(WM_APP_BIND_CHANGED);
    }

    fn post_ui_message(&self, message: u32) {
        let hwnd = self.ui_hwnd.load(Ordering::Acquire);
        if hwnd != 0 {
            unsafe {
                PostMessageW(hwnd as HWND, message, 0, 0);
            }
        }
    }
}

#[inline]
pub fn as_handle(raw: usize) -> HANDLE {
    raw as HANDLE
}

fn create_auto_reset_event() -> Result<usize, u32> {
    let handle = unsafe { CreateEventW(null(), 0, 0, null()) };
    if handle.is_null() {
        Err(unsafe { GetLastError() })
    } else {
        Ok(handle as usize)
    }
}

fn close_raw(raw: usize) {
    if raw != 0 {
        unsafe {
            CloseHandle(as_handle(raw));
        }
    }
}

fn set_raw_event(raw: usize) {
    if raw != 0 {
        unsafe {
            SetEvent(as_handle(raw));
        }
    }
}

#[cfg(debug_assertions)]
pub fn debug_log(message: &str) {
    eprintln!("[autoclicker] {message}");
}

#[cfg(not(debug_assertions))]
pub fn debug_log(_message: &str) {}
