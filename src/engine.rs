use std::ptr::null;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread::{self, JoinHandle};

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, POINT, RECT};
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows_sys::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CancelWaitableTimer, CreateWaitableTimerExW,
    GetCurrentThread, INFINITE, SYNCHRONIZATION_SYNCHRONIZE, SetThreadPriority, SetWaitableTimerEx,
    THREAD_PRIORITY_ABOVE_NORMAL, TIMER_MODIFY_STATE, WaitForMultipleObjects,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect};

use crate::hook;
use crate::injector;
use crate::shared::{ErrorKind, RuntimeState, Shared, as_handle, debug_log};
use crate::timing::{Scheduler, qpc_delta_to_relative_100ns};

pub fn spawn(shared: Arc<Shared>) -> Result<JoinHandle<()>, String> {
    thread::Builder::new()
        .name("autoclicker-engine".to_owned())
        .spawn(move || engine_thread(shared))
        .map_err(|error| error.to_string())
}

fn engine_thread(shared: Arc<Shared>) {
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }

    let frequency = match qpc_frequency() {
        Ok(value) => value,
        Err(error) => {
            shared.set_error(ErrorKind::PerformanceCounter, error);
            return;
        }
    };

    let timer = match create_waitable_timer() {
        Ok(timer) => timer,
        Err(error) => {
            shared.set_error(ErrorKind::TimerCreate, error);
            return;
        }
    };

    let handles = [
        as_handle(shared.signals.shutdown),
        as_handle(shared.signals.control),
        as_handle(shared.signals.hook),
        as_handle(shared.signals.input),
        timer,
    ];

    let mut active = false;
    let mut last_cps = shared.cps.load(Ordering::Acquire);
    let mut scheduler = Scheduler::new(frequency, last_cps);

    debug_log("ENGINE_THREAD_READY");

    'main: loop {
        let wait =
            unsafe { WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, INFINITE) };

        match wait {
            0 => break 'main,
            1 => {
                if !handle_control(
                    &shared,
                    timer,
                    frequency,
                    &mut scheduler,
                    &mut active,
                    &mut last_cps,
                ) {
                    break 'main;
                }
            }
            2 => handle_hook_status(&shared, timer, &mut active),
            3 => {
                if !handle_input(&shared, timer, frequency, &mut scheduler, active, last_cps) {
                    active = false;
                }
            }
            4 => {
                if !handle_timer(&shared, timer, frequency, &mut scheduler, active) {
                    active = false;
                }
            }
            _ => {
                shared.set_error(ErrorKind::Wait, unsafe { GetLastError() });
                break 'main;
            }
        }
    }

    unsafe {
        CancelWaitableTimer(timer);
        CloseHandle(timer);
    }

    debug_log("ENGINE_THREAD_STOPPED");
}

fn handle_control(
    shared: &Shared,
    timer: *mut core::ffi::c_void,
    frequency: i64,
    scheduler: &mut Scheduler,
    active: &mut bool,
    last_cps: &mut u32,
) -> bool {
    let desired = shared.enabled_requested.load(Ordering::Acquire)
        && shared.session_active.load(Ordering::Acquire);

    if desired != *active {
        unsafe {
            CancelWaitableTimer(timer);
        }
        *active = desired;
        shared.physical_down.store(false, Ordering::Release);

        if desired {
            shared.set_state(RuntimeState::Arming);
        } else if shared.enabled_requested.load(Ordering::Acquire) {
            shared.set_state(RuntimeState::Paused);
        } else if shared.state() != RuntimeState::Error {
            shared.set_state(RuntimeState::Disabled);
        }

        if !hook::request_sync(shared) {
            shared.set_error(ErrorKind::HookInstall, 0);
            *active = false;
            return false;
        }
    }

    let cps = shared.cps.load(Ordering::Acquire).clamp(1, 100);
    if cps != *last_cps {
        *last_cps = cps;
        if *active && shared.state() == RuntimeState::Clicking {
            let now = match qpc_now() {
                Ok(value) => value,
                Err(error) => {
                    shared.set_error(ErrorKind::PerformanceCounter, error);
                    fault_and_disarm(shared, timer);
                    *active = false;
                    return false;
                }
            };
            scheduler.reset_from(now, cps);
            if !arm_timer(timer, now, scheduler.next_deadline(), frequency) {
                shared.set_error(ErrorKind::TimerArm, unsafe { GetLastError() });
                fault_and_disarm(shared, timer);
                *active = false;
                return false;
            }
        }
    }

    true
}

fn handle_hook_status(shared: &Shared, timer: *mut core::ffi::c_void, active: &mut bool) {
    if !*active {
        return;
    }

    if !shared.hook_installed.load(Ordering::Acquire) {
        if shared.state() != RuntimeState::Error {
            shared.set_error(
                ErrorKind::HookInstall,
                shared.win32_error.load(Ordering::Acquire),
            );
        }
        shared.enabled_requested.store(false, Ordering::Release);
        *active = false;
        let _ = hook::request_sync(shared);
        return;
    }

    let physically_down = unsafe { GetAsyncKeyState(VK_LBUTTON as i32) } < 0;
    shared
        .physical_down
        .store(physically_down, Ordering::Release);
    unsafe {
        CancelWaitableTimer(timer);
    }

    if physically_down {
        shared.set_state(RuntimeState::AwaitRelease);
    } else {
        shared.set_state(RuntimeState::Armed);
    }
}

fn handle_input(
    shared: &Shared,
    timer: *mut core::ffi::c_void,
    frequency: i64,
    scheduler: &mut Scheduler,
    active: bool,
    cps: u32,
) -> bool {
    if !active {
        return true;
    }

    let held = shared.physical_down.load(Ordering::Acquire);

    match shared.state() {
        RuntimeState::AwaitRelease if !held => {
            shared.set_state(RuntimeState::Armed);
        }
        RuntimeState::Armed if held => {
            if !safe_to_inject(shared) {
                return true;
            }

            if let Err(error) = injector::click_left() {
                shared.set_error(ErrorKind::SendInput, error);
                fault_and_disarm(shared, timer);
                return false;
            }

            let now = match qpc_now() {
                Ok(value) => value,
                Err(error) => {
                    shared.set_error(ErrorKind::PerformanceCounter, error);
                    fault_and_disarm(shared, timer);
                    return false;
                }
            };

            scheduler.reset_from(now, cps);
            if !arm_timer(timer, now, scheduler.next_deadline(), frequency) {
                shared.set_error(ErrorKind::TimerArm, unsafe { GetLastError() });
                fault_and_disarm(shared, timer);
                return false;
            }

            shared.set_state(RuntimeState::Clicking);
        }
        RuntimeState::Clicking if !held => {
            unsafe {
                CancelWaitableTimer(timer);
            }
            shared.set_state(RuntimeState::Armed);
        }
        _ => {}
    }

    true
}

fn handle_timer(
    shared: &Shared,
    timer: *mut core::ffi::c_void,
    frequency: i64,
    scheduler: &mut Scheduler,
    active: bool,
) -> bool {
    if !active
        || shared.state() != RuntimeState::Clicking
        || !shared.enabled_requested.load(Ordering::Acquire)
        || !shared.session_active.load(Ordering::Acquire)
        || !shared.physical_down.load(Ordering::Acquire)
    {
        unsafe {
            CancelWaitableTimer(timer);
        }
        return true;
    }

    if cursor_outside_ui(shared)
        && let Err(error) = injector::click_left()
    {
        shared.set_error(ErrorKind::SendInput, error);
        fault_and_disarm(shared, timer);
        return false;
    }

    let now = match qpc_now() {
        Ok(value) => value,
        Err(error) => {
            shared.set_error(ErrorKind::PerformanceCounter, error);
            fault_and_disarm(shared, timer);
            return false;
        }
    };

    scheduler.advance_after_fire(now);
    if !arm_timer(timer, now, scheduler.next_deadline(), frequency) {
        shared.set_error(ErrorKind::TimerArm, unsafe { GetLastError() });
        fault_and_disarm(shared, timer);
        return false;
    }

    true
}

fn safe_to_inject(shared: &Shared) -> bool {
    shared.enabled_requested.load(Ordering::Acquire)
        && shared.session_active.load(Ordering::Acquire)
        && shared.physical_down.load(Ordering::Acquire)
        && cursor_outside_ui(shared)
}

fn cursor_outside_ui(shared: &Shared) -> bool {
    let hwnd = shared.ui_hwnd.load(Ordering::Acquire);
    if hwnd == 0 {
        return false;
    }

    let mut point: POINT = unsafe { std::mem::zeroed() };
    let mut rect: RECT = unsafe { std::mem::zeroed() };

    if unsafe { GetCursorPos(&mut point) } == 0
        || unsafe { GetWindowRect(hwnd as _, &mut rect) } == 0
    {
        return false;
    }

    point.x < rect.left || point.x >= rect.right || point.y < rect.top || point.y >= rect.bottom
}

fn fault_and_disarm(shared: &Shared, timer: *mut core::ffi::c_void) {
    unsafe {
        CancelWaitableTimer(timer);
    }
    shared.enabled_requested.store(false, Ordering::Release);
    shared.physical_down.store(false, Ordering::Release);
    let _ = hook::request_sync(shared);
}

fn create_waitable_timer() -> Result<*mut core::ffi::c_void, u32> {
    let desired_access = TIMER_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE;
    let high_resolution = unsafe {
        CreateWaitableTimerExW(
            null(),
            null(),
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
            desired_access,
        )
    };

    if !high_resolution.is_null() {
        return Ok(high_resolution);
    }

    let fallback = unsafe { CreateWaitableTimerExW(null(), null(), 0, desired_access) };
    if fallback.is_null() {
        Err(unsafe { GetLastError() })
    } else {
        Ok(fallback)
    }
}

fn arm_timer(timer: *mut core::ffi::c_void, now: i64, deadline: i64, frequency: i64) -> bool {
    let due_time = qpc_delta_to_relative_100ns(deadline.saturating_sub(now), frequency);
    unsafe { SetWaitableTimerEx(timer, &due_time, 0, None, null(), null(), 0) != 0 }
}

fn qpc_frequency() -> Result<i64, u32> {
    let mut value = 0_i64;
    if unsafe { QueryPerformanceFrequency(&mut value) } == 0 || value <= 0 {
        Err(unsafe { GetLastError() })
    } else {
        Ok(value)
    }
}

fn qpc_now() -> Result<i64, u32> {
    let mut value = 0_i64;
    if unsafe { QueryPerformanceCounter(&mut value) } == 0 {
        Err(unsafe { GetLastError() })
    } else {
        Ok(value)
    }
}
