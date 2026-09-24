use std::cell::Cell;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use windows_sys::Win32::Foundation::{
    GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateEllipticRgn, CreateFontW,
    CreateRoundRectRgn, CreateSolidBrush, DEFAULT_CHARSET, DEFAULT_GUI_FONT, DT_CENTER, DT_LEFT,
    DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawTextW, EndPaint, FW_NORMAL, FW_SEMIBOLD,
    FillRect, FillRgn, GetStockObject, HFONT, InvalidateRect, OUT_DEFAULT_PRECIS, PAINTSTRUCT,
    SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRect, CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreateWindowExW,
    DefWindowProcW, DispatchMessageW, GWLP_USERDATA, GetClientRect, GetMessageW, GetWindowLongPtrW,
    IDC_ARROW, LoadCursorW, LoadIconW, MSG, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND,
    PBT_APMSUSPEND, PostQuitMessage, RegisterClassW, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, WM_CAPTURECHANGED, WM_DESTROY,
    WM_DPICHANGED, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCCREATE,
    WM_NCDESTROY, WM_PAINT, WM_POWERBROADCAST, WM_WTSSESSION_CHANGE, WNDCLASSW, WS_CAPTION,
    WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
};

use crate::bind;
use crate::hook;
use crate::settings;
use crate::shared::{
    MAX_CPS, MIN_CPS, RuntimeState, Shared, WM_APP_BIND_CHANGED, WM_APP_STATE_CHANGED, debug_log,
};

const BASE_WIDTH: i32 = 380;
const BASE_HEIGHT: i32 = 224;
const APP_ICON_RESOURCE_ID: usize = 1;

const COLOR_BACKGROUND: u32 = rgb(18, 18, 20);
const COLOR_TEXT: u32 = rgb(238, 238, 242);
const COLOR_TEXT_SECONDARY: u32 = rgb(150, 150, 160);
const COLOR_TEXT_MUTED: u32 = rgb(105, 105, 116);

const COLOR_ACCENT: u32 = rgb(126, 87, 194);
const COLOR_ACCENT_PRESSED: u32 = rgb(105, 72, 166);

const COLOR_TRACK: u32 = rgb(50, 50, 57);
const COLOR_TOGGLE_OFF: u32 = rgb(59, 59, 67);
const COLOR_TOGGLE_OFF_PRESSED: u32 = rgb(70, 70, 79);
const COLOR_THUMB: u32 = rgb(246, 245, 248);

const COLOR_ERROR: u32 = rgb(220, 88, 88);

#[derive(Clone, Copy)]
struct Layout {
    slider_track: RECT,
    slider_hit: RECT,
    toggle: RECT,
    bind_button: RECT,
}

struct UiFonts {
    body: Cell<HFONT>,
    label: Cell<HFONT>,
    small: Cell<HFONT>,
}

impl UiFonts {
    fn new() -> Self {
        Self {
            body: Cell::new(null_mut()),
            label: Cell::new(null_mut()),
            small: Cell::new(null_mut()),
        }
    }

    fn rebuild(&self, dpi: u32) {
        let body = create_ui_font(scale(14, dpi), FW_NORMAL as i32);
        let label = create_ui_font(scale(14, dpi), FW_SEMIBOLD as i32);
        let small = create_ui_font(scale(12, dpi), FW_NORMAL as i32);

        if body.is_null() || label.is_null() || small.is_null() {
            delete_gdi_object(body);
            delete_gdi_object(label);
            delete_gdi_object(small);
            return;
        }

        delete_gdi_object(self.body.replace(body));
        delete_gdi_object(self.label.replace(label));
        delete_gdi_object(self.small.replace(small));
    }

    fn body(&self) -> *mut core::ffi::c_void {
        font_or_fallback(self.body.get())
    }

    fn label(&self) -> *mut core::ffi::c_void {
        font_or_fallback(self.label.get())
    }

    fn small(&self) -> *mut core::ffi::c_void {
        font_or_fallback(self.small.get())
    }
}

impl Drop for UiFonts {
    fn drop(&mut self) {
        delete_gdi_object(self.body.get());
        delete_gdi_object(self.label.get());
        delete_gdi_object(self.small.get());
    }
}

struct UiState {
    shared: Arc<Shared>,
    slider_dragging: Cell<bool>,
    toggle_pressed: Cell<bool>,
    bind_pressed: Cell<bool>,
    session_notifications_registered: Cell<bool>,
    fonts: UiFonts,
}

impl UiState {
    fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            slider_dragging: Cell::new(false),
            toggle_pressed: Cell::new(false),
            bind_pressed: Cell::new(false),
            session_notifications_registered: Cell::new(false),
            fonts: UiFonts::new(),
        }
    }

    fn handle_left_down(&self, hwnd: HWND, x: i32, y: i32) {
        let layout = layout_for(hwnd);

        if point_in_rect(x, y, layout.slider_hit) {
            self.slider_dragging.set(true);

            unsafe {
                SetCapture(hwnd);
            }

            update_cps_from_x(&self.shared, x, layout.slider_track);
            return;
        }

        if point_in_rect(x, y, layout.toggle) {
            self.toggle_pressed.set(true);

            unsafe {
                SetCapture(hwnd);
                InvalidateRect(hwnd, &layout.toggle, 0);
            }

            return;
        }

        if point_in_rect(x, y, layout.bind_button) {
            self.bind_pressed.set(true);

            unsafe {
                SetCapture(hwnd);
                InvalidateRect(hwnd, &layout.bind_button, 0);
            }
        }
    }

    fn handle_mouse_move(&self, hwnd: HWND, x: i32) {
        if !self.slider_dragging.get() {
            return;
        }

        update_cps_from_x(&self.shared, x, layout_for(hwnd).slider_track);
    }

    fn handle_left_up(&self, hwnd: HWND, x: i32, y: i32) {
        let layout = layout_for(hwnd);

        if self.slider_dragging.replace(false) {
            update_cps_from_x(&self.shared, x, layout.slider_track);

            unsafe {
                ReleaseCapture();
            }

            return;
        }

        if self.toggle_pressed.replace(false) {
            unsafe {
                ReleaseCapture();
                InvalidateRect(hwnd, &layout.toggle, 0);
            }

            if point_in_rect(x, y, layout.toggle) {
                self.shared.toggle_enabled_requested();
                let _ = hook::request_sync(&self.shared);
            }

            return;
        }

        if self.bind_pressed.replace(false) {
            unsafe {
                ReleaseCapture();
                InvalidateRect(hwnd, &layout.bind_button, 0);
            }

            if point_in_rect(x, y, layout.bind_button) {
                let capturing = self.shared.bind_capture_active.load(Ordering::Acquire);
                self.shared.set_bind_capture_active(!capturing);
                let _ = hook::request_sync(&self.shared);
            }
        }
    }

    fn handle_capture_changed(&self, hwnd: HWND) {
        let slider_was_dragging = self.slider_dragging.replace(false);
        let toggle_was_pressed = self.toggle_pressed.replace(false);
        let bind_was_pressed = self.bind_pressed.replace(false);

        if slider_was_dragging || toggle_was_pressed || bind_was_pressed {
            unsafe {
                InvalidateRect(hwnd, null(), 0);
            }
        }
    }

    fn unregister_session_notifications(&self, hwnd: HWND) {
        if self.session_notifications_registered.replace(false) {
            unsafe {
                WTSUnRegisterSessionNotification(hwnd);
            }
        }
    }
}

pub fn run(shared: Arc<Shared>) -> Result<(), u32> {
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

    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;

    let mut outer = RECT {
        left: 0,
        top: 0,
        right: scale(BASE_WIDTH, dpi),
        bottom: scale(BASE_HEIGHT, dpi),
    };

    if unsafe { AdjustWindowRect(&mut outer, style, 0) } == 0 {
        return Err(unsafe { GetLastError() });
    }

    let mut state = Box::new(UiState::new(shared));
    let state_ptr = state.as_mut() as *mut UiState;

    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            outer.right - outer.left,
            outer.bottom - outer.top,
            null_mut(),
            null_mut(),
            instance,
            state_ptr.cast(),
        )
    };

    if hwnd.is_null() {
        return Err(unsafe { GetLastError() });
    }

    state.shared.ui_hwnd.store(hwnd as usize, Ordering::Release);

    let window_dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    state.fonts.rebuild(window_dpi);

    let dark_mode: i32 = 1;

    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            &dark_mode as *const i32 as *const core::ffi::c_void,
            std::mem::size_of::<i32>() as u32,
        );
    }

    let session_registered = unsafe { WTSRegisterSessionNotification(hwnd, 0) } != 0;
    state
        .session_notifications_registered
        .set(session_registered);

    unsafe {
        ShowWindow(hwnd, SW_SHOW);
    }

    let mut message: MSG = unsafe { std::mem::zeroed() };

    loop {
        let result = unsafe { GetMessageW(&mut message, null_mut(), 0, 0) };

        if result == -1 {
            let error = unsafe { GetLastError() };

            state.unregister_session_notifications(hwnd);

            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }

            state.shared.ui_hwnd.store(0, Ordering::Release);

            return Err(error);
        }

        if result == 0 {
            break;
        }

        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }

    state.shared.ui_hwnd.store(0, Ordering::Release);

    Ok(())
}

pub fn fatal_message(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};

    let title = wide("AutoClicker");
    let body = wide(message);

    unsafe {
        MessageBoxW(
            null_mut(),
            body.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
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
        let state_ptr = create.lpCreateParams as *mut UiState;

        if state_ptr.is_null() {
            return 0;
        }

        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
        }

        let stored = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };

        if stored != state_ptr as isize {
            return 0;
        }

        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    }

    if message == WM_NCDESTROY {
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            return DefWindowProcW(hwnd, message, wparam, lparam);
        }
    }

    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const UiState;

    if state_ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    }

    let state = unsafe { &*state_ptr };

    match message {
        WM_PAINT => {
            paint(hwnd, state);
            0
        }

        WM_ERASEBKGND => 1,

        WM_APP_STATE_CHANGED => {
            unsafe {
                InvalidateRect(hwnd, null(), 0);
            }

            0
        }

        WM_APP_BIND_CHANGED => {
            let vk = state.shared.toggle_vk.load(Ordering::Acquire);
            if let Err(error) = settings::save_bind(vk) {
                debug_log(&format!("SETTINGS_SAVE_FAILED={error}"));
            }

            unsafe {
                InvalidateRect(hwnd, null(), 0);
            }

            0
        }

        WM_LBUTTONDOWN => {
            let (x, y) = point_from_lparam(lparam);
            state.handle_left_down(hwnd, x, y);
            0
        }

        WM_MOUSEMOVE => {
            let (x, _) = point_from_lparam(lparam);
            state.handle_mouse_move(hwnd, x);
            0
        }

        WM_LBUTTONUP => {
            let (x, y) = point_from_lparam(lparam);
            state.handle_left_up(hwnd, x, y);
            0
        }

        WM_CAPTURECHANGED => {
            state.handle_capture_changed(hwnd);
            0
        }

        WM_POWERBROADCAST => {
            match wparam as u32 {
                PBT_APMSUSPEND => {
                    state.shared.set_session_active(false);
                    let _ = hook::request_sync(&state.shared);
                }

                PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => {
                    state.shared.set_session_active(true);
                    let _ = hook::request_sync(&state.shared);
                }

                _ => {}
            }

            1
        }

        WM_WTSSESSION_CHANGE => {
            match wparam as u32 {
                WTS_SESSION_LOCK => {
                    state.shared.set_session_active(false);
                    let _ = hook::request_sync(&state.shared);
                }
                WTS_SESSION_UNLOCK => {
                    state.shared.set_session_active(true);
                    let _ = hook::request_sync(&state.shared);
                }
                _ => {}
            }

            0
        }

        WM_DPICHANGED => {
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

            let new_dpi = ((wparam as u32) & 0xFFFF).max(96);
            state.fonts.rebuild(new_dpi);

            unsafe {
                InvalidateRect(hwnd, null(), 0);
            }

            0
        }

        WM_DESTROY => {
            state.shared.ui_hwnd.store(0, Ordering::Release);
            state.shared.set_enabled_requested(false);
            state.shared.set_bind_capture_active(false);
            let _ = hook::request_sync(&state.shared);

            state.slider_dragging.set(false);
            state.toggle_pressed.set(false);
            state.bind_pressed.set(false);
            state.unregister_session_notifications(hwnd);

            unsafe {
                PostQuitMessage(0);
            }

            0
        }

        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn paint(hwnd: HWND, state: &UiState) {
    let mut paint: PAINTSTRUCT = unsafe { std::mem::zeroed() };
    let hdc = unsafe { BeginPaint(hwnd, &mut paint) };

    if hdc.is_null() {
        return;
    }

    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);

    let mut client: RECT = unsafe { std::mem::zeroed() };

    unsafe {
        GetClientRect(hwnd, &mut client);
        SetBkMode(hdc, TRANSPARENT as i32);
    }

    fill(hdc, client, COLOR_BACKGROUND);

    let layout = layout_for_dpi(dpi);
    let runtime_state = state.shared.state();
    let cps = state.shared.cps.load(Ordering::Acquire);
    let enabled = state.shared.enabled_requested.load(Ordering::Acquire);
    let toggle_vk = state.shared.toggle_vk.load(Ordering::Acquire);
    let bind_capturing = state.shared.bind_capture_active.load(Ordering::Acquire);

    draw_text(
        hdc,
        "Click speed",
        scaled_rect(24, 24, 200, 46, dpi),
        COLOR_TEXT,
        DT_LEFT | DT_SINGLELINE | DT_VCENTER,
        state.fonts.label(),
    );

    let cps_text = format!("{cps} CPS");

    draw_text(
        hdc,
        &cps_text,
        scaled_rect(200, 24, 356, 46, dpi),
        COLOR_TEXT_SECONDARY,
        DT_RIGHT | DT_SINGLELINE | DT_VCENTER,
        state.fonts.body(),
    );

    draw_slider(hdc, layout.slider_track, cps, dpi);

    draw_text(
        hdc,
        "1",
        scaled_rect(24, 68, 60, 88, dpi),
        COLOR_TEXT_MUTED,
        DT_LEFT | DT_SINGLELINE | DT_VCENTER,
        state.fonts.small(),
    );

    draw_text(
        hdc,
        "100",
        scaled_rect(320, 68, 356, 88, dpi),
        COLOR_TEXT_MUTED,
        DT_RIGHT | DT_SINGLELINE | DT_VCENTER,
        state.fonts.small(),
    );

    draw_text(
        hdc,
        "Auto click",
        scaled_rect(24, 104, 220, 130, dpi),
        COLOR_TEXT,
        DT_LEFT | DT_SINGLELINE | DT_VCENTER,
        state.fonts.label(),
    );

    draw_toggle(hdc, layout.toggle, enabled, state.toggle_pressed.get(), dpi);

    draw_text(
        hdc,
        "Toggle bind",
        scaled_rect(24, 142, 220, 170, dpi),
        COLOR_TEXT,
        DT_LEFT | DT_SINGLELINE | DT_VCENTER,
        state.fonts.label(),
    );

    let bind_text = if bind_capturing {
        "Press...".to_owned()
    } else {
        bind::label(toggle_vk)
    };

    draw_bind_button(
        hdc,
        layout.bind_button,
        &bind_text,
        bind_capturing,
        state.bind_pressed.get(),
        dpi,
        state.fonts.body(),
    );

    let (helper_text, helper_color) = if bind_capturing {
        (
            "Press a key or mouse button. Esc cancels.",
            COLOR_TEXT_SECONDARY,
        )
    } else {
        match runtime_state {
            RuntimeState::AwaitRelease => {
                ("Release the mouse button to start.", COLOR_TEXT_SECONDARY)
            }

            RuntimeState::Paused => ("Paused while Windows is unavailable.", COLOR_TEXT_SECONDARY),

            RuntimeState::Error => ("Input unavailable.", COLOR_ERROR),

            _ => ("Hold the left mouse button to click.", COLOR_TEXT_SECONDARY),
        }
    };

    draw_text(
        hdc,
        helper_text,
        scaled_rect(24, 188, 356, 210, dpi),
        helper_color,
        DT_LEFT | DT_SINGLELINE | DT_VCENTER,
        state.fonts.body(),
    );

    unsafe {
        EndPaint(hwnd, &paint);
    }
}

fn draw_slider(hdc: *mut core::ffi::c_void, track: RECT, cps: u32, dpi: u32) {
    let track_radius = scale(2, dpi);

    fill_round_rect(hdc, track, track_radius, COLOR_TRACK);

    let width = track.right - track.left;

    let progress =
        ((cps - MIN_CPS) as i64 * i64::from(width) / i64::from(MAX_CPS - MIN_CPS)) as i32;

    if progress > 0 {
        let progress_rect = RECT {
            left: track.left,
            top: track.top,
            right: track.left + progress,
            bottom: track.bottom,
        };

        fill_round_rect(hdc, progress_rect, track_radius, COLOR_ACCENT);
    }

    let thumb_radius = scale(7, dpi);
    let thumb_x = track.left + progress;
    let thumb_y = (track.top + track.bottom) / 2;

    let thumb = RECT {
        left: thumb_x - thumb_radius,
        top: thumb_y - thumb_radius,
        right: thumb_x + thumb_radius,
        bottom: thumb_y + thumb_radius,
    };

    fill_ellipse(hdc, thumb, COLOR_THUMB);
}

fn draw_toggle(hdc: *mut core::ffi::c_void, rect: RECT, enabled: bool, pressed: bool, dpi: u32) {
    let track_color = if enabled {
        if pressed {
            COLOR_ACCENT_PRESSED
        } else {
            COLOR_ACCENT
        }
    } else if pressed {
        COLOR_TOGGLE_OFF_PRESSED
    } else {
        COLOR_TOGGLE_OFF
    };

    let radius = (rect.bottom - rect.top) / 2;

    fill_round_rect(hdc, rect, radius, track_color);

    let inset = scale(3, dpi);
    let diameter = rect.bottom - rect.top - (inset * 2);

    let thumb_left = if enabled {
        rect.right - inset - diameter
    } else {
        rect.left + inset
    };

    let thumb = RECT {
        left: thumb_left,
        top: rect.top + inset,
        right: thumb_left + diameter,
        bottom: rect.top + inset + diameter,
    };

    fill_ellipse(hdc, thumb, COLOR_THUMB);
}

fn draw_bind_button(
    hdc: *mut core::ffi::c_void,
    rect: RECT,
    text: &str,
    active: bool,
    pressed: bool,
    dpi: u32,
    font: *mut core::ffi::c_void,
) {
    let color = if active {
        COLOR_ACCENT
    } else if pressed {
        COLOR_TOGGLE_OFF_PRESSED
    } else {
        COLOR_TRACK
    };

    fill_round_rect(hdc, rect, scale(6, dpi), color);
    draw_text(
        hdc,
        text,
        rect,
        COLOR_TEXT,
        DT_CENTER | DT_SINGLELINE | DT_VCENTER,
        font,
    );
}

fn layout_for(hwnd: HWND) -> Layout {
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    layout_for_dpi(dpi)
}

fn layout_for_dpi(dpi: u32) -> Layout {
    Layout {
        slider_track: scaled_rect(31, 57, 349, 61, dpi),
        slider_hit: scaled_rect(20, 46, 360, 76, dpi),
        toggle: scaled_rect(314, 105, 356, 127, dpi),
        bind_button: scaled_rect(270, 142, 356, 170, dpi),
    }
}

fn update_cps_from_x(shared: &Shared, x: i32, slider: RECT) {
    let width = (slider.right - slider.left).max(1);
    let clamped = x.clamp(slider.left, slider.right) - slider.left;
    let span = MAX_CPS - MIN_CPS;

    let cps = MIN_CPS
        + ((i64::from(clamped) * i64::from(span) + i64::from(width / 2)) / i64::from(width)) as u32;

    shared.set_cps(cps);
}

fn create_ui_font(pixel_height: i32, weight: i32) -> HFONT {
    let face = wide("Segoe UI");

    unsafe {
        CreateFontW(
            -pixel_height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            0,
            face.as_ptr(),
        )
    }
}

fn font_or_fallback(font: HFONT) -> *mut core::ffi::c_void {
    if !font.is_null() {
        return font;
    }

    unsafe { GetStockObject(DEFAULT_GUI_FONT) }
}

fn delete_gdi_object(object: *mut core::ffi::c_void) {
    if object.is_null() {
        return;
    }

    unsafe {
        DeleteObject(object);
    }
}

fn point_from_lparam(lparam: LPARAM) -> (i32, i32) {
    let value = lparam as u32;

    let x = (value as u16 as i16) as i32;
    let y = ((value >> 16) as u16 as i16) as i32;

    (x, y)
}

fn point_in_rect(x: i32, y: i32, rect: RECT) -> bool {
    x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom
}

fn scale(value: i32, dpi: u32) -> i32 {
    ((i64::from(value) * i64::from(dpi) + 48) / 96) as i32
}

fn scaled_rect(left: i32, top: i32, right: i32, bottom: i32, dpi: u32) -> RECT {
    RECT {
        left: scale(left, dpi),
        top: scale(top, dpi),
        right: scale(right, dpi),
        bottom: scale(bottom, dpi),
    }
}

const fn rgb(red: u8, green: u8, blue: u8) -> u32 {
    (red as u32) | ((green as u32) << 8) | ((blue as u32) << 16)
}

fn fill(hdc: *mut core::ffi::c_void, rect: RECT, color: u32) {
    let brush = unsafe { CreateSolidBrush(color) };

    if brush.is_null() {
        return;
    }

    unsafe {
        FillRect(hdc, &rect, brush);
        DeleteObject(brush);
    }
}

fn fill_round_rect(hdc: *mut core::ffi::c_void, rect: RECT, radius: i32, color: u32) {
    let diameter = (radius * 2).max(1);

    let region = unsafe {
        CreateRoundRectRgn(
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            diameter,
            diameter,
        )
    };

    if region.is_null() {
        return;
    }

    let brush = unsafe { CreateSolidBrush(color) };

    if brush.is_null() {
        unsafe {
            DeleteObject(region);
        }

        return;
    }

    unsafe {
        FillRgn(hdc, region, brush);
        DeleteObject(brush);
        DeleteObject(region);
    }
}

fn fill_ellipse(hdc: *mut core::ffi::c_void, rect: RECT, color: u32) {
    let region = unsafe { CreateEllipticRgn(rect.left, rect.top, rect.right, rect.bottom) };

    if region.is_null() {
        return;
    }

    let brush = unsafe { CreateSolidBrush(color) };

    if brush.is_null() {
        unsafe {
            DeleteObject(region);
        }

        return;
    }

    unsafe {
        FillRgn(hdc, region, brush);
        DeleteObject(brush);
        DeleteObject(region);
    }
}

fn draw_text(
    hdc: *mut core::ffi::c_void,
    text: &str,
    mut rect: RECT,
    color: u32,
    format: u32,
    font: *mut core::ffi::c_void,
) {
    let text = wide(text);

    unsafe {
        SetTextColor(hdc, color);

        let previous_font = if font.is_null() {
            null_mut()
        } else {
            SelectObject(hdc, font)
        };

        DrawTextW(
            hdc,
            text.as_ptr(),
            text.len().saturating_sub(1) as i32,
            &mut rect,
            format,
        );

        if !previous_font.is_null() {
            SelectObject(hdc, previous_font);
        }
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}
