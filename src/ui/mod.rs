mod paint;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_NEXT,
    VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW,
    DispatchMessageW, GWLP_USERDATA, GetClientRect, GetMessageW, GetWindowLongPtrW, GetWindowRect,
    IDC_ARROW, LoadCursorW, LoadIconW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MSG, MessageBoxW,
    PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND, PostQuitMessage, RegisterClassW,
    SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TranslateMessage, WINDOW_STYLE, WM_ACTIVATEAPP, WM_CAPTURECHANGED, WM_DESTROY, WM_DPICHANGED,
    WM_ERASEBKGND, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WM_POWERBROADCAST,
    WM_RBUTTONUP, WM_WTSSESSION_CHANGE, WM_XBUTTONUP, WNDCLASSW, WS_CAPTION, WS_MINIMIZEBOX,
    WS_OVERLAPPED, WS_SYSMENU, WTS_CONSOLE_CONNECT, WTS_CONSOLE_DISCONNECT, WTS_REMOTE_CONNECT,
    WTS_REMOTE_DISCONNECT, WTS_SESSION_LOCK, WTS_SESSION_LOGOFF, WTS_SESSION_UNLOCK, XBUTTON1,
};

use crate::config::{Action, Config, DEFAULT_RATE, MAX_ACTIONS, MAX_RATE, MIN_RATE, Mode};
use crate::input::{self, Input};
use crate::runtime::{ApplyError, CaptureKind, CaptureStatus, Command, EngineState, Snapshot};
use crate::settings::{self, Loaded};
use crate::shared::{Shared, WM_APP_STATE_CHANGED};

const APP_ICON_RESOURCE_ID: usize = 1;
const STYLE: WINDOW_STYLE = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
const ACTIVATION_CLICK_WINDOW: Duration = Duration::from_millis(500);
const VK_LBUTTON: u8 = 0x01;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Widget {
    Enable,
    Edit,
    Cancel,
    Save,
    Banner,
    Input(usize),
    Mode(usize),
    Rate(usize),
    Remove(usize),
    Add,
    Toggle,
    Emergency,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Slot {
    Action(usize),
    NewAction,
    Toggle,
    Emergency,
}

struct Edit {
    draft: Config,
    acknowledged: bool,
    capture: Option<(u32, Slot)>,
    apply: Option<u32>,
    error: Option<String>,
}

#[derive(Clone, Copy)]
enum BannerAction {
    Reset,
    Retry,
    Dismiss,
}

struct Banner {
    text: String,
    error: bool,
    button: Option<(&'static str, BannerAction)>,
}

struct Model {
    applied: Config,
    snapshot: Snapshot,
    edit: Option<Edit>,
    load_issue: Option<String>,
    save_error: Option<String>,
    notice: Option<String>,
    engine_error: Option<String>,
    focus: Option<Widget>,
    show_focus: bool,
    pressed: Option<Widget>,
    press_from_activation: bool,
    activation: Option<Instant>,
    suppress_vk: Option<u8>,
    scroll: i32,
    next_request: u32,
    locked: bool,
    disconnected: bool,
    suspended: bool,
}

impl Model {
    fn config(&self) -> &Config {
        self.edit.as_ref().map_or(&self.applied, |edit| &edit.draft)
    }

    fn fatal(&self) -> bool {
        self.engine_error.is_some() || self.snapshot.fault.is_some_and(|fault| fault.fatal)
    }

    fn edit_ready(&self) -> bool {
        self.edit
            .as_ref()
            .is_some_and(|edit| edit.acknowledged && edit.capture.is_none() && edit.apply.is_none())
    }

    fn capturing(&self) -> Option<Slot> {
        self.edit
            .as_ref()
            .and_then(|edit| edit.capture)
            .map(|(_, slot)| slot)
    }

    fn running(&self) -> bool {
        matches!(
            self.snapshot.state,
            EngineState::AwaitTarget | EngineState::Armed
        )
    }

    fn banner(&self) -> Option<Banner> {
        let (text, error, button) = if let Some(error) = &self.engine_error {
            (error.clone(), true, None)
        } else if let Some(fault) = self.snapshot.fault.filter(|fault| fault.fatal) {
            (paint::fault_text(fault), true, None)
        } else if let Some(issue) = &self.load_issue {
            (
                format!("{issue} Using defaults; changes aren't saved until you reset."),
                true,
                Some(("Reset", BannerAction::Reset)),
            )
        } else if let Some(error) = &self.save_error {
            (
                format!("Settings were not saved: {error}"),
                true,
                Some(("Retry", BannerAction::Retry)),
            )
        } else if let Some(notice) = &self.notice {
            (notice.clone(), false, Some(("OK", BannerAction::Dismiss)))
        } else {
            return None;
        };
        Some(Banner {
            text,
            error,
            button,
        })
    }

    fn enabled(&self, widget: Widget) -> bool {
        let count = self.config().actions.len();
        match widget {
            Widget::Enable | Widget::Edit => self.edit.is_none() && !self.fatal(),
            Widget::Cancel => self.edit.is_some(),
            Widget::Banner => self.banner().is_some_and(|banner| banner.button.is_some()),
            Widget::Remove(_) => self.edit_ready() && count > 1,
            Widget::Add => self.edit_ready() && count < MAX_ACTIONS,
            Widget::Save
            | Widget::Input(_)
            | Widget::Mode(_)
            | Widget::Rate(_)
            | Widget::Toggle
            | Widget::Emergency => self.edit_ready(),
        }
    }

    fn next_request(&mut self) -> u32 {
        self.next_request = self.next_request.wrapping_add(1);
        self.next_request
    }

    fn revalidate(&mut self) {
        if let Some(edit) = &mut self.edit {
            edit.error = edit.draft.validate().err().map(|error| error.to_string());
        }
    }
}

struct App {
    shared: Arc<Shared>,
    path: Option<PathBuf>,
    model: RefCell<Model>,
    fonts: paint::Fonts,
    session_registered: Cell<bool>,
}

impl App {
    fn send(&self, m: &mut Model, command: Command) -> bool {
        if self.shared.push_command(command).is_ok() {
            return true;
        }
        m.engine_error = Some("The engine is not responding. Restart AutoClicker.".to_owned());
        false
    }

    fn stop(&self, m: &mut Model) {
        if !self.shared.request_stop() {
            m.engine_error = Some("Stop could not be signaled. Restart AutoClicker.".to_owned());
        }
    }

    fn persist(&self, m: &mut Model) {
        if m.load_issue.is_some() {
            return;
        }
        let Some(path) = &self.path else {
            return;
        };
        m.save_error = settings::save(path, &m.applied)
            .err()
            .map(|error| error.to_string());
    }

    fn activate(&self, m: &mut Model, widget: Widget, from_activation: bool) {
        if !m.enabled(widget) {
            return;
        }
        match widget {
            Widget::Enable => {
                if from_activation {
                    return;
                }
                match m.snapshot.state {
                    EngineState::Disabled | EngineState::Faulted => {
                        self.send(m, Command::Enable);
                    }
                    EngineState::AwaitTarget | EngineState::Armed => self.stop(m),
                    EngineState::Configuring => {}
                }
            }
            Widget::Edit => {
                if self.send(m, Command::BeginConfigure) {
                    m.edit = Some(Edit {
                        draft: m.applied.clone(),
                        acknowledged: false,
                        capture: None,
                        apply: None,
                        error: None,
                    });
                    m.focus = Some(Widget::Cancel);
                }
            }
            Widget::Cancel => {
                if let Some(edit) = m.edit.take() {
                    if edit.capture.is_some() {
                        self.send(m, Command::CancelCapture);
                    }
                    self.send(m, Command::EndConfigure);
                    m.focus = Some(Widget::Edit);
                }
            }
            Widget::Save => {
                let Some(edit) = &mut m.edit else {
                    return;
                };
                if let Err(error) = edit.draft.validate() {
                    edit.error = Some(error.to_string());
                    return;
                }
                let config = edit.draft.clone();
                let request = m.next_request();
                if self.send(m, Command::ApplyConfig { request, config })
                    && let Some(edit) = &mut m.edit
                {
                    edit.apply = Some(request);
                }
            }
            Widget::Banner => match m.banner().and_then(|banner| banner.button) {
                Some((_, BannerAction::Reset)) => {
                    if let Some(path) = &self.path {
                        match settings::reset(path, &m.applied) {
                            Ok(()) => {
                                m.load_issue = None;
                                m.save_error = None;
                            }
                            Err(error) => m.load_issue = Some(format!("Reset failed ({error}).")),
                        }
                    }
                }
                Some((_, BannerAction::Retry)) => self.persist(m),
                Some((_, BannerAction::Dismiss)) => m.notice = None,
                None => {}
            },
            Widget::Input(index) => self.start_capture(m, Slot::Action(index)),
            Widget::Add => self.start_capture(m, Slot::NewAction),
            Widget::Toggle => self.start_capture(m, Slot::Toggle),
            Widget::Emergency => self.start_capture(m, Slot::Emergency),
            Widget::Mode(index) => {
                self.edit_action(m, index, |action| {
                    action.mode = match action.mode {
                        Mode::Hold => Mode::Continuous,
                        Mode::Continuous => Mode::Hold,
                    };
                });
            }
            Widget::Rate(_) => {}
            Widget::Remove(index) => {
                if let Some(edit) = &mut m.edit
                    && index < edit.draft.actions.len()
                {
                    edit.draft.actions.remove(index);
                    let last = edit.draft.actions.len() - 1;
                    m.focus = Some(Widget::Remove(index.min(last)));
                    m.revalidate();
                }
            }
        }
    }

    fn edit_action(&self, m: &mut Model, index: usize, change: impl FnOnce(&mut Action)) {
        if let Some(action) = m
            .edit
            .as_mut()
            .and_then(|edit| edit.draft.actions.get_mut(index))
        {
            change(action);
            m.revalidate();
        }
    }

    fn adjust_rate(&self, m: &mut Model, index: usize, delta: i32) {
        self.edit_action(m, index, |action| {
            let rate = i64::from(action.rate) + i64::from(delta);
            action.rate = rate.clamp(i64::from(MIN_RATE), i64::from(MAX_RATE)) as u32;
        });
    }

    fn start_capture(&self, m: &mut Model, slot: Slot) {
        let kind = match slot {
            Slot::Action(_) | Slot::NewAction => CaptureKind::Action,
            Slot::Toggle | Slot::Emergency => CaptureKind::Control,
        };
        let request = m.next_request();
        if self.send(m, Command::StartCapture { request, kind })
            && let Some(edit) = &mut m.edit
        {
            edit.capture = Some((request, slot));
        }
    }

    fn on_state(&self) {
        self.shared.acknowledge_ui_notification();
        let snapshot = self.shared.snapshot();
        let Ok(mut m) = self.model.try_borrow_mut() else {
            return;
        };
        m.snapshot = snapshot;

        let Some(edit) = &mut m.edit else {
            return;
        };
        if !edit.acknowledged && snapshot.state == EngineState::Configuring {
            edit.acknowledged = true;
        }

        let mut suppress = None;
        if let Some((request, slot)) = edit.capture {
            match snapshot.capture {
                CaptureStatus::Captured {
                    request: done,
                    input,
                } if done == request => {
                    apply_capture(&mut edit.draft, slot, input);
                    edit.capture = None;
                    suppress = Some(input.vk());
                }
                CaptureStatus::Cancelled { request: done } if done == request => {
                    edit.capture = None;
                    suppress = Some(input::VK_ESCAPE);
                }
                _ => {}
            }
        }

        let mut applied = None;
        if let Some(request) = edit.apply
            && let Some((done, result)) = snapshot.apply
            && done == request
        {
            edit.apply = None;
            match result {
                Ok(()) => applied = Some(edit.draft.clone()),
                Err(ApplyError::Invalid(error)) => edit.error = Some(error.to_string()),
                Err(ApplyError::NotEditing) => {
                    edit.error = Some("Editing was interrupted; try again.".to_owned());
                }
            }
        }
        let aborted =
            applied.is_none() && edit.acknowledged && snapshot.state != EngineState::Configuring;

        if suppress.is_some() {
            m.suppress_vk = suppress;
            m.revalidate();
        }
        if let Some(config) = applied {
            m.applied = config;
            m.edit = None;
            m.focus = Some(Widget::Edit);
            self.persist(&mut m);
        } else if aborted {
            m.edit = None;
            m.focus = Some(Widget::Edit);
            m.notice = Some("Editing was cancelled and your changes were discarded.".to_owned());
        }
    }

    fn update_session(&self, m: &mut Model) {
        let available = !(m.locked || m.disconnected || m.suspended);
        if m.snapshot.session_available != available {
            m.snapshot.session_available = available;
            self.send(m, Command::Session { available });
        }
    }

    fn on_key_down(&self, hwnd: HWND, vk: u16, repeat: bool) {
        let Ok(mut m) = self.model.try_borrow_mut() else {
            return;
        };
        if m.suppress_vk == Some(vk as u8) || m.capturing().is_some() {
            return;
        }
        let shift = unsafe { GetKeyState(i32::from(VK_SHIFT)) } < 0;
        m.show_focus = true;
        let focus = m.focus.filter(|widget| m.enabled(*widget));
        let rate_index = match focus {
            Some(Widget::Rate(index)) => Some(index),
            _ => None,
        };
        match vk {
            VK_TAB => {
                let order = self.focus_order(hwnd, &m);
                if order.is_empty() {
                    return;
                }
                let position = focus.and_then(|widget| order.iter().position(|w| *w == widget));
                let next = match (position, shift) {
                    (None, false) => 0,
                    (None, true) => order.len() - 1,
                    (Some(p), false) => (p + 1) % order.len(),
                    (Some(p), true) => (p + order.len() - 1) % order.len(),
                };
                m.focus = Some(order[next]);
            }
            VK_RETURN | VK_SPACE if !repeat => {
                if let Some(widget) = focus {
                    self.activate(&mut m, widget, false);
                }
            }
            VK_ESCAPE if !repeat && m.edit.is_some() => {
                self.activate(&mut m, Widget::Cancel, false);
            }
            VK_LEFT | VK_DOWN | VK_RIGHT | VK_UP | VK_PRIOR | VK_NEXT | VK_HOME | VK_END => {
                if let Some(index) = rate_index {
                    let delta = match vk {
                        VK_LEFT | VK_DOWN => -1,
                        VK_RIGHT | VK_UP => 1,
                        VK_PRIOR => 10,
                        VK_NEXT => -10,
                        VK_HOME => -(MAX_RATE as i32),
                        _ => MAX_RATE as i32,
                    };
                    self.adjust_rate(&mut m, index, delta);
                }
            }
            _ => return,
        }
        self.ensure_focus_visible(hwnd, &mut m);
        drop(m);
        self.refresh(hwnd);
    }

    fn on_left_down(&self, hwnd: HWND, x: i32, y: i32) {
        let Ok(mut m) = self.model.try_borrow_mut() else {
            return;
        };
        if m.capturing().is_some() || m.suppress_vk == Some(VK_LBUTTON) {
            return;
        }
        let hit = self.hit(hwnd, &m, x, y);
        m.press_from_activation = m
            .activation
            .take()
            .is_some_and(|at| at.elapsed() < ACTIVATION_CLICK_WINDOW);
        m.pressed = hit;
        m.show_focus = false;
        if hit.is_some() {
            m.focus = hit;
        }
        if let Some(Widget::Rate(index)) = hit {
            self.drag_rate(hwnd, &mut m, index, x);
        }
        drop(m);
        if hit.is_some() {
            unsafe {
                SetCapture(hwnd);
            }
        }
        self.refresh(hwnd);
    }

    fn on_left_up(&self, hwnd: HWND, x: i32, y: i32) {
        let Ok(mut m) = self.model.try_borrow_mut() else {
            return;
        };
        if m.suppress_vk == Some(VK_LBUTTON) {
            m.suppress_vk = None;
            return;
        }
        let Some(pressed) = m.pressed.take() else {
            return;
        };
        let from_activation = std::mem::take(&mut m.press_from_activation);
        if self.hit(hwnd, &m, x, y) == Some(pressed) {
            self.activate(&mut m, pressed, from_activation);
        }
        drop(m);
        unsafe {
            ReleaseCapture();
        }
        self.refresh(hwnd);
    }

    fn on_mouse_move(&self, hwnd: HWND, x: i32) {
        let Ok(mut m) = self.model.try_borrow_mut() else {
            return;
        };
        if let Some(Widget::Rate(index)) = m.pressed {
            self.drag_rate(hwnd, &mut m, index, x);
            drop(m);
            unsafe {
                InvalidateRect(hwnd, null(), 0);
            }
        }
    }

    fn drag_rate(&self, hwnd: HWND, m: &mut Model, index: usize, x: i32) {
        let dpi = dpi_of(hwnd);
        let layout = paint::layout(m, dpi);
        let Some((_, hit)) = layout.items.iter().find(|(w, _)| *w == Widget::Rate(index)) else {
            return;
        };
        let track = paint::slider_track(*hit, dpi);
        let width = (track.right - track.left).max(1);
        let offset = i64::from(x.clamp(track.left, track.right) - track.left);
        let span = i64::from(MAX_RATE - MIN_RATE);
        let rate = MIN_RATE + ((offset * span + i64::from(width / 2)) / i64::from(width)) as u32;
        self.edit_action(m, index, |action| action.rate = rate);
    }

    fn hit(&self, hwnd: HWND, m: &Model, x: i32, y: i32) -> Option<Widget> {
        let layout = paint::layout(m, dpi_of(hwnd));
        layout
            .items
            .iter()
            .find(|(widget, rect)| m.enabled(*widget) && contains(rect, x, y + m.scroll))
            .map(|(widget, _)| *widget)
    }

    fn focus_order(&self, hwnd: HWND, m: &Model) -> Vec<Widget> {
        paint::layout(m, dpi_of(hwnd))
            .items
            .iter()
            .map(|(widget, _)| *widget)
            .filter(|widget| m.enabled(*widget))
            .collect()
    }

    fn ensure_focus_visible(&self, hwnd: HWND, m: &mut Model) {
        let dpi = dpi_of(hwnd);
        let layout = paint::layout(m, dpi);
        let Some((_, rect)) = layout.items.iter().find(|(w, _)| Some(*w) == m.focus) else {
            return;
        };
        let view = client_height(hwnd);
        let margin = paint::scale(8, dpi);
        if rect.top - margin < m.scroll {
            m.scroll = rect.top - margin;
        } else if rect.bottom + margin > m.scroll + view {
            m.scroll = rect.bottom + margin - view;
        }
        m.scroll = m.scroll.clamp(0, (layout.height - view).max(0));
    }

    fn scroll_by(&self, hwnd: HWND, delta: i32) {
        let Ok(mut m) = self.model.try_borrow_mut() else {
            return;
        };
        let height = paint::layout(&m, dpi_of(hwnd)).height;
        let max = (height - client_height(hwnd)).max(0);
        m.scroll = (m.scroll + delta).clamp(0, max);
        drop(m);
        self.refresh(hwnd);
    }

    fn refresh(&self, hwnd: HWND) {
        self.fit_window(hwnd);
        unsafe {
            InvalidateRect(hwnd, null(), 0);
        }
    }

    fn fit_window(&self, hwnd: HWND) {
        let dpi = dpi_of(hwnd);
        let content = match self.model.try_borrow() {
            Ok(m) => paint::layout(&m, dpi).height,
            Err(_) => return,
        };
        let width = paint::scale(paint::BASE_WIDTH, dpi);

        let mut frame = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: content,
        };
        if unsafe { AdjustWindowRectExForDpi(&mut frame, STYLE, 0, 0, dpi) } == 0 {
            return;
        }
        let chrome = (frame.bottom - frame.top) - content;
        let mut window = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if unsafe { GetWindowRect(hwnd, &mut window) } == 0 {
            return;
        }
        let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
        info.cbSize = size_of::<MONITORINFO>() as u32;
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let work = if unsafe { GetMonitorInfoW(monitor, &mut info) } != 0 {
            info.rcWork
        } else {
            window
        };

        let max_client = (work.bottom - work.top - chrome).max(paint::scale(200, dpi));
        let client = content.min(max_client);
        let outer_width = frame.right - frame.left;
        let outer_height = client + chrome;
        let top = window.top.min(work.bottom - outer_height).max(work.top);
        if window.right - window.left != outer_width
            || window.bottom - window.top != outer_height
            || window.top != top
        {
            unsafe {
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    window.left,
                    top,
                    outer_width,
                    outer_height,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
        if let Ok(mut m) = self.model.try_borrow_mut() {
            m.scroll = m.scroll.clamp(0, (content - client_height(hwnd)).max(0));
        }
    }

    fn unregister_session(&self, hwnd: HWND) {
        if self.session_registered.replace(false) {
            unsafe {
                WTSUnRegisterSessionNotification(hwnd);
            }
        }
    }
}

fn apply_capture(draft: &mut Config, slot: Slot, input: Input) {
    match slot {
        Slot::Action(index) => {
            if let Some(action) = draft.actions.get_mut(index) {
                action.input = input;
            }
        }
        Slot::NewAction => {
            if draft.actions.len() < MAX_ACTIONS {
                draft.actions.push(Action {
                    input,
                    mode: Mode::Hold,
                    rate: DEFAULT_RATE,
                });
            }
        }
        Slot::Toggle => draft.toggle = input,
        Slot::Emergency => draft.emergency = input,
    }
}

pub fn run(shared: Arc<Shared>, loaded: Loaded, path: Option<PathBuf>) -> Result<(), u32> {
    let instance = unsafe { GetModuleHandleW(null()) };
    if instance.is_null() {
        return Err(unsafe { GetLastError() });
    }
    let class_name = wide("PH_AUTOCLICKER_WINDOW");
    let title = wide("AutoClicker");
    let cursor = unsafe { LoadCursorW(null_mut(), IDC_ARROW) };
    if cursor.is_null() {
        return Err(unsafe { GetLastError() });
    }
    let icon = unsafe {
        LoadIconW(
            instance,
            std::ptr::without_provenance::<u16>(APP_ICON_RESOURCE_ID),
        )
    };
    let window_class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(window_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance as HINSTANCE,
        hIcon: icon,
        hCursor: cursor,
        hbrBackground: null_mut(),
        lpszMenuName: null(),
        lpszClassName: class_name.as_ptr(),
    };
    if unsafe { RegisterClassW(&window_class) } == 0 {
        return Err(unsafe { GetLastError() });
    }

    let needs_save = loaded.needs_save;
    let app = Box::new(App {
        shared,
        path,
        model: RefCell::new(Model {
            applied: loaded.config,
            snapshot: Snapshot::default(),
            edit: None,
            load_issue: loaded.issue.map(|issue| issue.to_string()),
            save_error: None,
            notice: loaded.notice,
            engine_error: None,
            focus: None,
            show_focus: false,
            pressed: None,
            press_from_activation: false,
            activation: None,
            suppress_vk: None,
            scroll: 0,
            next_request: 0,
            locked: false,
            disconnected: false,
            suspended: false,
        }),
        fonts: paint::Fonts::new(),
        session_registered: Cell::new(false),
    });
    let app_ptr = &*app as *const App;

    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            STYLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            paint::BASE_WIDTH,
            400,
            null_mut(),
            null_mut(),
            instance,
            app_ptr.cast(),
        )
    };
    if hwnd.is_null() {
        return Err(unsafe { GetLastError() });
    }

    app.fonts.rebuild(dpi_of(hwnd));
    let dark_mode: i32 = 1;
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            &dark_mode as *const i32 as *const core::ffi::c_void,
            size_of::<i32>() as u32,
        );
    }

    let registered = unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) } != 0;
    app.session_registered.set(registered);
    app.shared.set_ui_window(hwnd);
    {
        let mut m = app.model.borrow_mut();
        app.send(
            &mut m,
            Command::SessionMonitor {
                available: registered,
            },
        );
        if needs_save {
            app.persist(&mut m);
        }
    }
    app.fit_window(hwnd);
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
    }

    let mut message: MSG = unsafe { std::mem::zeroed() };
    let result = loop {
        match unsafe { GetMessageW(&mut message, null_mut(), 0, 0) } {
            0 => break Ok(()),
            -1 => break Err(unsafe { GetLastError() }),
            _ => unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            },
        }
    };

    app.shared.set_ui_window(null_mut());
    if result.is_err() {
        app.shared.request_stop();
        app.unregister_session(hwnd);
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        }
    }
    result
}

pub fn fatal_message(message: &str) {
    message_box(message, MB_ICONERROR);
}

pub fn info_message(message: &str) {
    message_box(message, MB_ICONINFORMATION);
}

fn message_box(message: &str, icon: u32) {
    let title = wide("AutoClicker");
    let body = wide(message);
    unsafe {
        MessageBoxW(null_mut(), body.as_ptr(), title.as_ptr(), MB_OK | icon);
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_NCCREATE {
        if lparam == 0 {
            return 0;
        }
        let create = unsafe { &*(lparam as *const CREATESTRUCTW) };
        if create.lpCreateParams.is_null() {
            return 0;
        }
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            return DefWindowProcW(hwnd, message, wparam, lparam);
        }
    }
    if message == WM_NCDESTROY {
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            return DefWindowProcW(hwnd, message, wparam, lparam);
        }
    }

    let app_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const App;
    if app_ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    }
    let app = unsafe { &*app_ptr };

    match message {
        WM_PAINT => {
            let Ok(m) = app.model.try_borrow() else {
                return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
            };
            paint::paint(hwnd, &m, &app.fonts);
            0
        }
        WM_ERASEBKGND => 1,
        WM_APP_STATE_CHANGED => {
            app.on_state();
            app.refresh(hwnd);
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = point_from_lparam(lparam);
            app.on_left_down(hwnd, x, y);
            0
        }
        WM_LBUTTONUP => {
            let (x, y) = point_from_lparam(lparam);
            app.on_left_up(hwnd, x, y);
            0
        }
        WM_MOUSEMOVE => {
            let (x, _) = point_from_lparam(lparam);
            app.on_mouse_move(hwnd, x);
            0
        }
        WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP => {
            let vk = match message {
                WM_RBUTTONUP => 0x02,
                WM_MBUTTONUP => 0x04,
                _ if (wparam >> 16) as u16 == XBUTTON1 => 0x05,
                _ => 0x06,
            };
            if let Ok(mut m) = app.model.try_borrow_mut()
                && m.suppress_vk == Some(vk)
            {
                m.suppress_vk = None;
            }
            unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
        }
        WM_CAPTURECHANGED => {
            if let Ok(mut m) = app.model.try_borrow_mut()
                && m.pressed.take().is_some()
            {
                unsafe {
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            0
        }
        WM_KEYDOWN => {
            app.on_key_down(hwnd, wparam as u16, lparam & (1 << 30) != 0);
            0
        }
        WM_KEYUP => {
            if let Ok(mut m) = app.model.try_borrow_mut()
                && m.suppress_vk == Some(wparam as u8)
            {
                m.suppress_vk = None;
            }
            0
        }
        WM_KILLFOCUS => {
            if let Ok(mut m) = app.model.try_borrow_mut() {
                m.suppress_vk = None;
            }
            0
        }
        WM_MOUSEWHEEL => {
            let delta = i32::from((wparam >> 16) as u16 as i16);
            app.scroll_by(hwnd, -delta * paint::scale(48, dpi_of(hwnd)) / 120);
            0
        }
        WM_ACTIVATEAPP => {
            if let Ok(mut m) = app.model.try_borrow_mut() {
                m.activation =
                    (wparam != 0 && m.snapshot.state == EngineState::Armed).then(Instant::now);
                app.send(&mut m, Command::ForegroundChanged { own: wparam != 0 });
            }
            0
        }
        WM_POWERBROADCAST => {
            if let Ok(mut m) = app.model.try_borrow_mut() {
                match wparam as u32 {
                    PBT_APMSUSPEND => m.suspended = true,
                    PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => m.suspended = false,
                    _ => {}
                }
                app.update_session(&mut m);
            }
            1
        }
        WM_WTSSESSION_CHANGE => {
            if let Ok(mut m) = app.model.try_borrow_mut() {
                match wparam as u32 {
                    WTS_SESSION_LOCK | WTS_SESSION_LOGOFF => m.locked = true,
                    WTS_SESSION_UNLOCK => m.locked = false,
                    WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT => m.disconnected = true,
                    WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT => m.disconnected = false,
                    _ => {}
                }
                app.update_session(&mut m);
            }
            0
        }
        WM_DPICHANGED => {
            app.fonts.rebuild(u32::from(wparam as u16).max(96));
            if lparam != 0 {
                let suggested = unsafe { &*(lparam as *const RECT) };
                unsafe {
                    SetWindowPos(
                        hwnd,
                        null_mut(),
                        suggested.left,
                        suggested.top,
                        suggested.right - suggested.left,
                        suggested.bottom - suggested.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            app.refresh(hwnd);
            0
        }
        WM_DESTROY => {
            app.shared.request_stop();
            app.shared.set_ui_window(null_mut());
            app.unregister_session(hwnd);
            unsafe {
                PostQuitMessage(0);
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn dpi_of(hwnd: HWND) -> u32 {
    unsafe { GetDpiForWindow(hwnd) }.max(96)
}

fn client_height(hwnd: HWND) -> i32 {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    unsafe {
        GetClientRect(hwnd, &mut rect);
    }
    rect.bottom - rect.top
}

fn contains(rect: &RECT, x: i32, y: i32) -> bool {
    x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom
}

fn point_from_lparam(lparam: LPARAM) -> (i32, i32) {
    let value = lparam as u32;
    (
        i32::from(value as u16 as i16),
        i32::from((value >> 16) as u16 as i16),
    )
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}
