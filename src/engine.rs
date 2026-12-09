use std::ptr::null;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, HANDLE, HWND, LPARAM, POINT, RECT, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows_sys::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CancelWaitableTimer, CreateWaitableTimerExW,
    GetCurrentProcessId, GetCurrentThread, INFINITE, SYNCHRONIZATION_SYNCHRONIZE,
    SetThreadPriority, SetWaitableTimerEx, THREAD_PRIORITY_ABOVE_NORMAL, TIMER_MODIFY_STATE,
    WaitForMultipleObjects,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumThreadWindows, GetCursorPos, GetForegroundWindow, GetSystemMetrics, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, SM_SWAPBUTTON,
};
use windows_sys::core::BOOL;

use crate::config::Config;
use crate::injector;
use crate::input::Input;
use crate::queue::RING_CAPACITY;
use crate::runtime::{
    EngineState, Fault, FaultKind, Foreground, KeyMask, Platform, PulseOutcome, Runtime, Snapshot,
};
use crate::shared::Shared;
use crate::timing::qpc_delta_to_relative_100ns;

pub fn spawn(shared: Arc<Shared>, config: Config) -> Result<JoinHandle<()>, String> {
    thread::Builder::new()
        .name("autoclicker-engine".to_owned())
        .spawn(move || engine_thread(&shared, config))
        .map_err(|error| format!("Failed to start the engine thread: {error}"))
}

struct Timer {
    handle: usize,
    high_resolution: bool,
}

impl Timer {
    fn create() -> Result<Self, u32> {
        let access = TIMER_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE;
        let high = unsafe {
            CreateWaitableTimerExW(
                null(),
                null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                access,
            )
        };
        if !high.is_null() {
            return Ok(Self {
                handle: high as usize,
                high_resolution: true,
            });
        }
        let fallback = unsafe { CreateWaitableTimerExW(null(), null(), 0, access) };
        if fallback.is_null() {
            Err(unsafe { GetLastError() })
        } else {
            Ok(Self {
                handle: fallback as usize,
                high_resolution: false,
            })
        }
    }

    fn handle(&self) -> HANDLE {
        self.handle as HANDLE
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        unsafe {
            CancelWaitableTimer(self.handle());
            CloseHandle(self.handle());
        }
    }
}

fn engine_thread(shared: &Shared, config: Config) {
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }

    let resources = qpc_frequency()
        .map_err(|error| (FaultKind::Clock, error))
        .and_then(|frequency| {
            Timer::create()
                .map(|timer| (frequency, timer))
                .map_err(|error| (FaultKind::Timer, error))
        });
    let (frequency, timer) = match resources {
        Ok(resources) => resources,
        Err((kind, error)) => {
            shared.publish_snapshot(Snapshot {
                state: EngineState::Faulted,
                fault: Some(Fault {
                    kind,
                    win32: Some(error),
                    fatal: true,
                }),
                ..Snapshot::default()
            });
            return;
        }
    };

    let mut platform = Win32Platform {
        shared,
        timer: timer.handle(),
        frequency,
        process_id: unsafe { GetCurrentProcessId() },
    };
    let mut runtime = Runtime::new(frequency, config, &mut platform);
    let [shutdown, control, input] = shared.wait_handles();
    let handles = [shutdown, control, input, timer.handle()];
    let mut requests = Vec::new();
    let mut published = None;

    loop {
        let wait =
            unsafe { WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, INFINITE) };
        match wait.wrapping_sub(WAIT_OBJECT_0) {
            0 => break,
            1 | 2 => {}
            3 => runtime.on_timer_fired(),
            _ => {
                runtime.fail(
                    FaultKind::Wait,
                    Some(unsafe { GetLastError() }),
                    true,
                    &mut platform,
                );
                publish(shared, &runtime, &timer, &mut published);
                break;
            }
        }

        if let Some(error) = shared.hook_failure() {
            runtime.fail(FaultKind::HookLost, Some(error), true, &mut platform);
        }
        if shared.wake_failed() {
            runtime.fail(FaultKind::WakeFailed, None, true, &mut platform);
        }
        runtime.sync_stop_latch(&mut platform);

        let overflow = shared.take_overflow();
        for _ in 0..RING_CAPACITY {
            let Some(event) = shared.ring.pop() else {
                break;
            };
            runtime.handle_event(event, &mut platform);
        }
        if overflow {
            runtime.fail(FaultKind::QueueOverflow, None, false, &mut platform);
            runtime.resync_held(&mut platform);
        }

        shared.drain_commands(&mut requests);
        for request in requests.drain(..) {
            runtime.handle_request(request, &mut platform);
        }

        runtime.service(&mut platform);

        if !publish(shared, &runtime, &timer, &mut published) && runtime.is_emitting_state() {
            runtime.fail(FaultKind::UiNotify, None, false, &mut platform);
            publish(shared, &runtime, &timer, &mut published);
        }
    }
}

fn publish(
    shared: &Shared,
    runtime: &Runtime,
    timer: &Timer,
    published: &mut Option<Snapshot>,
) -> bool {
    let mut snapshot = runtime.snapshot();
    snapshot.timer_fallback = !timer.high_resolution;
    if *published == Some(snapshot) {
        return true;
    }
    let notified = shared.publish_snapshot(snapshot);
    *published = notified.then_some(snapshot);
    notified
}

struct Win32Platform<'a> {
    shared: &'a Shared,
    timer: HANDLE,
    frequency: i64,
    process_id: u32,
}

impl Platform for Win32Platform<'_> {
    fn now(&mut self) -> Result<i64, u32> {
        let mut value = 0_i64;
        if unsafe { QueryPerformanceCounter(&mut value) } == 0 {
            Err(unsafe { GetLastError() })
        } else {
            Ok(value)
        }
    }

    fn current_seq(&self) -> u64 {
        self.shared.current_seq()
    }

    fn stop_seq(&self) -> u64 {
        self.shared.stop_seq()
    }

    fn foreground(&mut self) -> Foreground {
        let window = unsafe { GetForegroundWindow() };
        if window.is_null() {
            return Foreground::Unknown;
        }
        let mut process_id = 0;
        unsafe {
            GetWindowThreadProcessId(window, &mut process_id);
        }
        if process_id == self.process_id && unsafe { IsIconic(window) } == 0 {
            Foreground::Own
        } else {
            Foreground::External
        }
    }

    fn own_window_at(&mut self, point: Option<(i32, i32)>) -> Result<bool, u32> {
        let point = match point {
            Some((x, y)) => POINT { x, y },
            None => {
                let mut cursor = POINT { x: 0, y: 0 };
                if unsafe { GetCursorPos(&mut cursor) } == 0 {
                    return Err(unsafe { GetLastError() });
                }
                cursor
            }
        };
        let ui_thread = self.shared.ui_thread();
        if ui_thread == 0 {
            return Err(0);
        }
        let mut probe = Probe { point, hit: false };
        unsafe {
            EnumThreadWindows(
                ui_thread,
                Some(probe_window),
                &mut probe as *mut Probe as LPARAM,
            );
        }
        Ok(probe.hit)
    }

    fn async_down(&mut self, vk: u8) -> bool {
        unsafe { GetAsyncKeyState(i32::from(vk)) < 0 }
    }

    fn mouse_buttons_swapped(&mut self) -> bool {
        unsafe { GetSystemMetrics(SM_SWAPBUTTON) != 0 }
    }

    fn send_pulse(&mut self, input: Input) -> PulseOutcome {
        injector::pulse(input)
    }

    fn arm_timer(&mut self, now: i64, deadline: i64) -> Result<(), u32> {
        let due = qpc_delta_to_relative_100ns(deadline.saturating_sub(now), self.frequency);
        if unsafe { SetWaitableTimerEx(self.timer, &due, 0, None, null(), null(), 0) } == 0 {
            Err(unsafe { GetLastError() })
        } else {
            Ok(())
        }
    }

    fn cancel_timer(&mut self) {
        unsafe {
            CancelWaitableTimer(self.timer);
        }
    }

    fn publish_mask(&mut self, mask: &KeyMask, emergency: Input) {
        self.shared.set_mask(mask, emergency.vk());
    }
}

struct Probe {
    point: POINT,
    hit: bool,
}

unsafe extern "system" fn probe_window(window: HWND, lparam: LPARAM) -> BOOL {
    let probe = unsafe { &mut *(lparam as *mut Probe) };
    if unsafe { IsWindowVisible(window) } == 0 || unsafe { IsIconic(window) } != 0 {
        return 1;
    }
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let p = probe.point;
    if unsafe { GetWindowRect(window, &mut rect) } == 0
        || p.x >= rect.left && p.x < rect.right && p.y >= rect.top && p.y < rect.bottom
    {
        probe.hit = true;
        return 0;
    }
    1
}

fn qpc_frequency() -> Result<i64, u32> {
    let mut value = 0_i64;
    if unsafe { QueryPerformanceFrequency(&mut value) } == 0 || value <= 0 {
        Err(unsafe { GetLastError() })
    } else {
        Ok(value)
    }
}
