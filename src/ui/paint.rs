use std::cell::Cell;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateCompatibleBitmap,
    CreateCompatibleDC, CreateEllipticRgn, CreateFontW, CreateRoundRectRgn, CreateSolidBrush,
    DEFAULT_CHARSET, DEFAULT_GUI_FONT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_RIGHT,
    DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, DeleteDC, DeleteObject, DrawTextW, EndPaint,
    FW_NORMAL, FW_SEMIBOLD, FillRect, FillRgn, FrameRgn, GetStockObject, HDC, HFONT,
    OUT_DEFAULT_PRECIS, PAINTSTRUCT, SRCCOPY, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;

use super::{Model, Slot, Widget};
use crate::config::{MAX_ACTIONS, MAX_RATE, MIN_RATE};
use crate::runtime::{ActionStatus, EngineState, Fault, FaultKind, StopReason};

pub const BASE_WIDTH: i32 = 420;
const MARGIN: i32 = 20;
const CARD_VIEW: i32 = 44;
const CARD_EDIT: i32 = 76;
const GAP: i32 = 8;

const COLOR_BACKGROUND: u32 = rgb(16, 16, 18);
const COLOR_CARD: u32 = rgb(24, 24, 28);
const COLOR_CONTROL: u32 = rgb(36, 36, 42);
const COLOR_CONTROL_PRESSED: u32 = rgb(50, 50, 58);
const COLOR_CONTROL_DISABLED: u32 = rgb(28, 28, 33);
const COLOR_TEXT: u32 = rgb(236, 236, 240);
const COLOR_TEXT_SECONDARY: u32 = rgb(150, 150, 162);
const COLOR_TEXT_MUTED: u32 = rgb(96, 96, 108);
const COLOR_ACCENT: u32 = rgb(126, 87, 194);
const COLOR_ACCENT_PRESSED: u32 = rgb(105, 72, 166);
const COLOR_ACCENT_TEXT: u32 = rgb(184, 156, 238);
const COLOR_TRACK: u32 = rgb(44, 44, 52);
const COLOR_SWITCH_OFF: u32 = rgb(52, 52, 60);
const COLOR_THUMB: u32 = rgb(246, 245, 248);
const COLOR_WAIT: u32 = rgb(214, 170, 84);
const COLOR_ERROR: u32 = rgb(226, 96, 96);

pub struct Fonts {
    title: Cell<HFONT>,
    body: Cell<HFONT>,
    small: Cell<HFONT>,
    caption: Cell<HFONT>,
}

impl Fonts {
    pub fn new() -> Self {
        Self {
            title: Cell::new(null_mut()),
            body: Cell::new(null_mut()),
            small: Cell::new(null_mut()),
            caption: Cell::new(null_mut()),
        }
    }

    pub fn rebuild(&self, dpi: u32) {
        let fonts = [
            create_font(scale(17, dpi), FW_SEMIBOLD as i32),
            create_font(scale(14, dpi), FW_NORMAL as i32),
            create_font(scale(12, dpi), FW_NORMAL as i32),
            create_font(scale(11, dpi), FW_SEMIBOLD as i32),
        ];
        if fonts.iter().any(|font| font.is_null()) {
            fonts.into_iter().for_each(delete_object);
            return;
        }
        let [title, body, small, caption] = fonts;
        delete_object(self.title.replace(title));
        delete_object(self.body.replace(body));
        delete_object(self.small.replace(small));
        delete_object(self.caption.replace(caption));
    }

    fn title(&self) -> HFONT {
        font_or_stock(self.title.get())
    }

    fn body(&self) -> HFONT {
        font_or_stock(self.body.get())
    }

    fn small(&self) -> HFONT {
        font_or_stock(self.small.get())
    }

    fn caption(&self) -> HFONT {
        font_or_stock(self.caption.get())
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        delete_object(self.title.get());
        delete_object(self.body.get());
        delete_object(self.small.get());
        delete_object(self.caption.get());
    }
}

pub struct Layout {
    pub items: Vec<(Widget, RECT)>,
    pub height: i32,
    title: RECT,
    status: RECT,
    banner: Option<RECT>,
    actions_caption: RECT,
    cards: Vec<RECT>,
    rates: Vec<RECT>,
    error: Option<RECT>,
    shortcuts_caption: RECT,
    shortcuts: RECT,
    toggle_label: RECT,
    emergency_label: RECT,
    helper: RECT,
}

pub fn layout(m: &Model, dpi: u32) -> Layout {
    let r = |l: i32, t: i32, rt: i32, b: i32| RECT {
        left: scale(l, dpi),
        top: scale(t, dpi),
        right: scale(rt, dpi),
        bottom: scale(b, dpi),
    };
    let right = BASE_WIDTH - MARGIN;
    let editing = m.edit.is_some();
    let mut items = Vec::new();
    let mut y = 18;

    let title = r(MARGIN, y, right - 60, y + 26);
    items.push((Widget::Enable, r(right - 40, y + 2, right, y + 24)));
    y += 28;
    let status = r(MARGIN, y, right, y + 20);
    y += 34;

    let banner = m.banner().map(|banner| {
        let rect = r(MARGIN, y, right, y + 52);
        if banner.button.is_some() {
            items.push((Widget::Banner, r(right - 74, y + 12, right - 12, y + 40)));
        }
        y += 62;
        rect
    });

    let actions_caption = r(MARGIN, y, right - 150, y + 28);
    if editing {
        items.push((Widget::Cancel, r(right - 136, y, right - 70, y + 28)));
        items.push((Widget::Save, r(right - 62, y, right, y + 28)));
    } else {
        items.push((Widget::Edit, r(right - 56, y, right, y + 28)));
    }
    y += 36;

    let count = m.config().actions.len();
    let height = if editing { CARD_EDIT } else { CARD_VIEW };
    let mut cards = Vec::with_capacity(count);
    let mut rates = Vec::with_capacity(count);
    for index in 0..count {
        cards.push(r(MARGIN, y, right, y + height));
        if editing {
            items.push((
                Widget::Input(index),
                r(MARGIN + 12, y + 10, MARGIN + 150, y + 36),
            ));
            items.push((
                Widget::Mode(index),
                r(MARGIN + 158, y + 10, MARGIN + 262, y + 36),
            ));
            items.push((
                Widget::Remove(index),
                r(right - 40, y + 10, right - 12, y + 36),
            ));
            items.push((
                Widget::Rate(index),
                r(MARGIN + 12, y + 44, right - 70, y + 68),
            ));
            rates.push(r(right - 66, y + 44, right - 12, y + 68));
        } else {
            rates.push(r(right - 80, y, right - 14, y + height));
        }
        y += height + GAP;
    }

    let mut error = None;
    if let Some(edit) = &m.edit {
        if count < MAX_ACTIONS {
            items.push((Widget::Add, r(MARGIN, y, right, y + 36)));
            y += 36 + GAP;
        }
        if edit.error.is_some() {
            error = Some(r(MARGIN + 2, y, right, y + 20));
            y += 24;
        }
    }

    y += 10;
    let shortcuts_caption = r(MARGIN, y, right, y + 24);
    y += 28;
    let shortcuts = r(MARGIN, y, right, y + 92);
    let toggle_label = r(MARGIN + 14, y + 8, right - 120, y + 40);
    items.push((Widget::Toggle, r(right - 112, y + 10, right - 12, y + 38)));
    let emergency_label = r(MARGIN + 14, y + 52, right - 120, y + 84);
    items.push((
        Widget::Emergency,
        r(right - 112, y + 54, right - 12, y + 82),
    ));
    y += 100;
    let helper = r(MARGIN + 2, y + 2, right, y + 38);
    y += 46;

    Layout {
        items,
        height: scale(y, dpi),
        title,
        status,
        banner,
        actions_caption,
        cards,
        rates,
        error,
        shortcuts_caption,
        shortcuts,
        toggle_label,
        emergency_label,
        helper,
    }
}

pub fn slider_track(hit: RECT, dpi: u32) -> RECT {
    let center = (hit.top + hit.bottom) / 2;
    RECT {
        left: hit.left + scale(7, dpi),
        top: center - scale(2, dpi),
        right: hit.right - scale(7, dpi),
        bottom: center + scale(2, dpi),
    }
}

pub fn fault_text(fault: Fault) -> String {
    let code = fault
        .win32
        .filter(|code| *code != 0)
        .map(|code| format!(" (code {code})"))
        .unwrap_or_default();
    let text = match fault.kind {
        FaultKind::HookLost => "Input hooks stopped working. Restart AutoClicker.",
        FaultKind::QueueOverflow => "Too many input events; stopped to stay safe. Enable to retry.",
        FaultKind::WakeFailed => "Internal signaling failed. Restart AutoClicker.",
        FaultKind::Timer => "The timer failed. Enable to retry.",
        FaultKind::Clock => "The high-resolution clock failed. Restart AutoClicker.",
        FaultKind::Wait => "The engine stopped unexpectedly. Restart AutoClicker.",
        FaultKind::SendInput => "Windows rejected synthetic input. Enable to retry.",
        FaultKind::StuckInput => {
            "A synthetic press may be stuck. Press and release it, then restart AutoClicker."
        }
        FaultKind::SwappedButtons => {
            "Swapped mouse buttons aren't supported with left/right mouse."
        }
        FaultKind::SessionMonitor => {
            "Session notifications are unavailable; repeating is disabled."
        }
        FaultKind::UiNotify => "The window could not be notified. Enable to retry.",
    };
    format!("{text}{code}")
}

fn status_text(m: &Model) -> (String, u32) {
    if let Some(error) = &m.engine_error {
        return (error.clone(), COLOR_ERROR);
    }
    if m.edit.as_ref().is_some_and(|edit| !edit.acknowledged) {
        return ("Stopping…".to_owned(), COLOR_TEXT_MUTED);
    }
    let snapshot = &m.snapshot;
    match snapshot.state {
        EngineState::Disabled => {
            let text = match snapshot.stop_reason {
                Some(StopReason::OwnWindowFocused) => {
                    "Off · stopped because AutoClicker was focused"
                }
                Some(StopReason::SessionChanged) => "Off · stopped by lock, sign-out or sleep",
                Some(StopReason::SessionUnavailable) => {
                    "Off · can't start while the session is locked"
                }
                None => "Off",
            };
            (text.to_owned(), COLOR_TEXT_MUTED)
        }
        EngineState::AwaitTarget => (
            "Waiting · switch to the target window".to_owned(),
            COLOR_WAIT,
        ),
        EngineState::Armed => {
            let repeating = snapshot
                .statuses
                .iter()
                .filter(|status| **status == ActionStatus::Repeating)
                .count();
            let text = if repeating == 0 {
                "On".to_owned()
            } else {
                format!("On · {repeating} repeating")
            };
            (text, COLOR_ACCENT_TEXT)
        }
        EngineState::Configuring => ("Editing · repeating paused".to_owned(), COLOR_TEXT_MUTED),
        EngineState::Faulted => (
            snapshot.fault.map(fault_text).unwrap_or_default(),
            COLOR_ERROR,
        ),
    }
}

fn helper_text(m: &Model) -> String {
    let config = m.config();
    match m.capturing() {
        Some(Slot::Action(_) | Slot::NewAction) => {
            return "Press the key or mouse button to repeat. Esc cancels.".to_owned();
        }
        Some(Slot::Toggle | Slot::Emergency) => {
            return "Press a key or mouse button (not left click). Esc cancels.".to_owned();
        }
        None => {}
    }
    if m.edit.is_some() {
        return "Changes apply when you save.".to_owned();
    }
    let toggle = config.toggle.label();
    let emergency = config.emergency.label();
    let mut text = match m.snapshot.state {
        EngineState::Armed => {
            format!("{toggle} or {emergency} stops. Focusing this window also stops.")
        }
        EngineState::AwaitTarget => "Switch to another window to start.".to_owned(),
        _ => format!("Press {toggle} to start. {emergency} always stops."),
    };
    if m.snapshot.timer_fallback {
        text.push_str(" High-resolution timer unavailable; timing is coarser.");
    }
    text
}

pub fn paint(hwnd: HWND, m: &Model, fonts: &Fonts) {
    let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
    let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
    if hdc.is_null() {
        return;
    }
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let mut client = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    unsafe {
        GetClientRect(hwnd, &mut client);
    }
    let (width, height) = (client.right, client.bottom);

    let memory = unsafe { CreateCompatibleDC(hdc) };
    let bitmap = if memory.is_null() {
        null_mut()
    } else {
        unsafe { CreateCompatibleBitmap(hdc, width, height) }
    };
    if bitmap.is_null() {
        if !memory.is_null() {
            unsafe {
                DeleteDC(memory);
            }
        }
        draw(hdc, client, m, fonts, dpi);
    } else {
        unsafe {
            let previous = SelectObject(memory, bitmap);
            draw(memory, client, m, fonts, dpi);
            BitBlt(hdc, 0, 0, width, height, memory, 0, 0, SRCCOPY);
            SelectObject(memory, previous);
            DeleteObject(bitmap);
            DeleteDC(memory);
        }
    }
    unsafe {
        EndPaint(hwnd, &ps);
    }
}

fn draw(hdc: HDC, client: RECT, m: &Model, fonts: &Fonts, dpi: u32) {
    unsafe {
        SetBkMode(hdc, TRANSPARENT as i32);
    }
    fill(hdc, client, COLOR_BACKGROUND);
    let layout = layout(m, dpi);
    let dy = -m.scroll;
    let at = |rect: RECT| RECT {
        top: rect.top + dy,
        bottom: rect.bottom + dy,
        ..rect
    };
    let left = DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS;
    let config = m.config();
    let capturing = m.capturing();
    let card_radius = scale(10, dpi);

    text(
        hdc,
        "AutoClicker",
        at(layout.title),
        COLOR_TEXT,
        left,
        fonts.title(),
    );
    let (status, status_color) = status_text(m);
    let status_rect = at(layout.status);
    dot(
        hdc,
        status_rect.left + scale(4, dpi),
        status_rect,
        scale(3, dpi),
        status_color,
    );
    let status_text_rect = RECT {
        left: status_rect.left + scale(14, dpi),
        ..status_rect
    };
    text(
        hdc,
        &status,
        status_text_rect,
        status_color,
        left,
        fonts.small(),
    );

    if let (Some(rect), Some(banner)) = (layout.banner, m.banner()) {
        let rect = at(rect);
        fill_round(hdc, rect, card_radius, COLOR_CARD);
        let mut body = inset(rect, scale(14, dpi), scale(8, dpi));
        if banner.button.is_some() {
            body.right -= scale(76, dpi);
        }
        let color = if banner.error {
            COLOR_ERROR
        } else {
            COLOR_TEXT_SECONDARY
        };
        text(
            hdc,
            &banner.text,
            body,
            color,
            DT_LEFT | DT_WORDBREAK,
            fonts.small(),
        );
    }

    let caption = format!("ACTIONS   {}/{MAX_ACTIONS}", config.actions.len());
    text(
        hdc,
        &caption,
        at(layout.actions_caption),
        COLOR_TEXT_MUTED,
        left,
        fonts.caption(),
    );

    let editing = m.edit.is_some();
    for (index, action) in config.actions.iter().enumerate() {
        let card = at(layout.cards[index]);
        fill_round(hdc, card, card_radius, COLOR_CARD);
        let rate = format!("{}/s", action.rate);
        if editing {
            text(
                hdc,
                &rate,
                at(layout.rates[index]),
                COLOR_TEXT,
                DT_RIGHT | DT_SINGLELINE | DT_VCENTER,
                fonts.body(),
            );
            continue;
        }
        let status_color = match m.snapshot.statuses[index] {
            ActionStatus::Repeating => COLOR_ACCENT_TEXT,
            ActionStatus::AwaitRelease => COLOR_WAIT,
            ActionStatus::Ready => COLOR_TEXT_MUTED,
            ActionStatus::Inactive => COLOR_TRACK,
        };
        dot(
            hdc,
            card.left + scale(18, dpi),
            card,
            scale(3, dpi),
            status_color,
        );
        let label = RECT {
            left: card.left + scale(32, dpi),
            right: card.left + scale(200, dpi),
            ..card
        };
        text(
            hdc,
            action.input.label(),
            label,
            COLOR_TEXT,
            left,
            fonts.body(),
        );
        let mode = RECT {
            left: card.left + scale(204, dpi),
            right: card.right - scale(84, dpi),
            ..card
        };
        text(
            hdc,
            action.mode.label(),
            mode,
            COLOR_TEXT_MUTED,
            left,
            fonts.small(),
        );
        text(
            hdc,
            &rate,
            at(layout.rates[index]),
            COLOR_TEXT_SECONDARY,
            DT_RIGHT | DT_SINGLELINE | DT_VCENTER,
            fonts.body(),
        );
    }

    if let (Some(rect), Some(error)) = (
        layout.error,
        m.edit.as_ref().and_then(|edit| edit.error.as_deref()),
    ) {
        text(hdc, error, at(rect), COLOR_ERROR, left, fonts.small());
    }

    text(
        hdc,
        "SHORTCUTS",
        at(layout.shortcuts_caption),
        COLOR_TEXT_MUTED,
        left,
        fonts.caption(),
    );
    let shortcuts = at(layout.shortcuts);
    fill_round(hdc, shortcuts, card_radius, COLOR_CARD);
    let divider = RECT {
        left: shortcuts.left + scale(14, dpi),
        top: shortcuts.top + scale(46, dpi),
        right: shortcuts.right - scale(14, dpi),
        bottom: shortcuts.top + scale(46, dpi) + 1,
    };
    fill(hdc, divider, COLOR_BACKGROUND);
    text(
        hdc,
        "Toggle",
        at(layout.toggle_label),
        COLOR_TEXT,
        left,
        fonts.body(),
    );
    text(
        hdc,
        "Emergency stop",
        at(layout.emergency_label),
        COLOR_TEXT,
        left,
        fonts.body(),
    );
    text(
        hdc,
        &helper_text(m),
        at(layout.helper),
        COLOR_TEXT_MUTED,
        DT_LEFT | DT_WORDBREAK,
        fonts.small(),
    );

    for (widget, rect) in &layout.items {
        let rect = at(*rect);
        let enabled = m.enabled(*widget);
        let pressed = m.pressed == Some(*widget);
        let focused = m.show_focus && m.focus == Some(*widget) && enabled;
        let capture_label = |slot: Slot| (capturing == Some(slot)).then_some("Press…");
        let solid = |accent: bool| Style::solid(enabled, pressed, accent);
        let keycap = |accent: bool| {
            if !editing {
                Style::Keycap
            } else {
                solid(accent)
            }
        };
        let ghost = Style::ghost(enabled, pressed);
        match *widget {
            Widget::Enable => draw_switch(hdc, rect, m.running(), pressed, enabled, dpi),
            Widget::Rate(index) => {
                draw_slider(
                    hdc,
                    slider_track(rect, dpi),
                    config.actions[index].rate,
                    enabled,
                    focused || pressed,
                    dpi,
                );
                continue;
            }
            Widget::Edit => button(hdc, rect, "Edit", ghost, fonts, dpi),
            Widget::Cancel => button(hdc, rect, "Cancel", ghost, fonts, dpi),
            Widget::Save => button(hdc, rect, "Save", solid(true), fonts, dpi),
            Widget::Remove(_) => button(hdc, rect, "×", ghost, fonts, dpi),
            Widget::Add => {
                let label = capture_label(Slot::NewAction).unwrap_or("+  Add action");
                let style = if capturing == Some(Slot::NewAction) {
                    Style::Accent
                } else {
                    Style::Card(enabled, pressed)
                };
                button(hdc, rect, label, style, fonts, dpi);
            }
            Widget::Banner => {
                let label = m
                    .banner()
                    .and_then(|banner| banner.button)
                    .map_or("", |(label, _)| label);
                button(hdc, rect, label, solid(false), fonts, dpi);
            }
            Widget::Input(index) => {
                let label = capture_label(Slot::Action(index))
                    .unwrap_or_else(|| config.actions[index].input.label());
                button(
                    hdc,
                    rect,
                    label,
                    solid(capturing == Some(Slot::Action(index))),
                    fonts,
                    dpi,
                );
            }
            Widget::Mode(index) => {
                let label = config.actions[index].mode.label();
                button(hdc, rect, label, solid(false), fonts, dpi);
            }
            Widget::Toggle => {
                let label = capture_label(Slot::Toggle).unwrap_or_else(|| config.toggle.label());
                button(
                    hdc,
                    rect,
                    label,
                    keycap(capturing == Some(Slot::Toggle)),
                    fonts,
                    dpi,
                );
            }
            Widget::Emergency => {
                let label =
                    capture_label(Slot::Emergency).unwrap_or_else(|| config.emergency.label());
                button(
                    hdc,
                    rect,
                    label,
                    keycap(capturing == Some(Slot::Emergency)),
                    fonts,
                    dpi,
                );
            }
        }
        if focused {
            let ring = inset(rect, -scale(3, dpi), -scale(3, dpi));
            let radius = if *widget == Widget::Enable {
                (ring.bottom - ring.top) / 2
            } else {
                scale(10, dpi)
            };
            frame_round(hdc, ring, radius, COLOR_ACCENT_TEXT, scale(1, dpi).max(1));
        }
    }

    if layout.height > client.bottom && layout.height > 0 {
        let track = client.bottom;
        let thumb = (track * track / layout.height).max(scale(24, dpi));
        let top = m.scroll * (track - thumb) / (layout.height - track).max(1);
        let bar = RECT {
            left: client.right - scale(5, dpi),
            top,
            right: client.right - scale(2, dpi),
            bottom: top + thumb,
        };
        fill_round(hdc, bar, scale(2, dpi), COLOR_SWITCH_OFF);
    }
}

#[derive(Clone, Copy)]
enum Style {
    Solid,
    Pressed,
    Accent,
    Disabled,
    Keycap,
    Ghost(bool, bool),
    Card(bool, bool),
}

impl Style {
    fn solid(enabled: bool, pressed: bool, accent: bool) -> Self {
        match (enabled, pressed, accent) {
            (_, _, true) => Self::Accent,
            (false, _, _) => Self::Disabled,
            (true, true, _) => Self::Pressed,
            (true, false, false) => Self::Solid,
        }
    }

    fn ghost(enabled: bool, pressed: bool) -> Self {
        Self::Ghost(enabled, pressed)
    }
}

fn button(hdc: HDC, rect: RECT, label: &str, style: Style, fonts: &Fonts, dpi: u32) {
    let (background, color) = match style {
        Style::Solid => (Some(COLOR_CONTROL), COLOR_TEXT),
        Style::Pressed => (Some(COLOR_CONTROL_PRESSED), COLOR_TEXT),
        Style::Accent => (Some(COLOR_ACCENT), COLOR_TEXT),
        Style::Disabled => (Some(COLOR_CONTROL_DISABLED), COLOR_TEXT_MUTED),
        Style::Keycap => (Some(COLOR_CONTROL_DISABLED), COLOR_TEXT_SECONDARY),
        Style::Ghost(false, _) => (None, COLOR_TEXT_MUTED),
        Style::Ghost(true, pressed) => (pressed.then_some(COLOR_CONTROL), COLOR_TEXT_SECONDARY),
        Style::Card(false, _) => (Some(COLOR_CARD), COLOR_TEXT_MUTED),
        Style::Card(true, pressed) => (
            Some(if pressed { COLOR_CONTROL } else { COLOR_CARD }),
            COLOR_TEXT_SECONDARY,
        ),
    };
    let radius = match style {
        Style::Card(..) => scale(10, dpi),
        _ => scale(8, dpi),
    };
    if let Some(background) = background {
        fill_round(hdc, rect, radius, background);
    }
    text(
        hdc,
        label,
        inset(rect, scale(6, dpi), 0),
        color,
        DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
        fonts.body(),
    );
}

fn draw_slider(hdc: HDC, track: RECT, rate: u32, enabled: bool, focused: bool, dpi: u32) {
    fill_round(hdc, track, scale(2, dpi), COLOR_TRACK);
    let width = i64::from(track.right - track.left);
    let span = i64::from(MAX_RATE - MIN_RATE);
    let progress = (i64::from(rate.clamp(MIN_RATE, MAX_RATE) - MIN_RATE) * width / span) as i32;
    let fill_color = if enabled {
        COLOR_ACCENT
    } else {
        COLOR_TEXT_MUTED
    };
    if progress > 0 {
        let done = RECT {
            right: track.left + progress,
            ..track
        };
        fill_round(hdc, done, scale(2, dpi), fill_color);
    }
    let center_x = track.left + progress;
    let center_y = (track.top + track.bottom) / 2;
    if focused {
        let halo = scale(11, dpi);
        fill_ellipse(hdc, square(center_x, center_y, halo), COLOR_ACCENT_PRESSED);
    }
    let radius = scale(7, dpi);
    fill_ellipse(
        hdc,
        square(center_x, center_y, radius),
        if enabled {
            COLOR_THUMB
        } else {
            COLOR_TEXT_MUTED
        },
    );
}

fn draw_switch(hdc: HDC, rect: RECT, on: bool, pressed: bool, enabled: bool, dpi: u32) {
    let track = match (enabled, on, pressed) {
        (false, _, _) => COLOR_CONTROL_DISABLED,
        (true, true, true) => COLOR_ACCENT_PRESSED,
        (true, true, false) => COLOR_ACCENT,
        (true, false, true) => COLOR_CONTROL_PRESSED,
        (true, false, false) => COLOR_SWITCH_OFF,
    };
    fill_round(hdc, rect, (rect.bottom - rect.top) / 2, track);
    let gap = scale(3, dpi);
    let diameter = rect.bottom - rect.top - 2 * gap;
    let left = if on {
        rect.right - gap - diameter
    } else {
        rect.left + gap
    };
    let thumb = RECT {
        left,
        top: rect.top + gap,
        right: left + diameter,
        bottom: rect.top + gap + diameter,
    };
    fill_ellipse(
        hdc,
        thumb,
        if enabled {
            COLOR_THUMB
        } else {
            COLOR_TEXT_MUTED
        },
    );
}

fn dot(hdc: HDC, center_x: i32, row: RECT, radius: i32, color: u32) {
    let center_y = (row.top + row.bottom) / 2;
    fill_ellipse(hdc, square(center_x, center_y, radius), color);
}

fn square(center_x: i32, center_y: i32, radius: i32) -> RECT {
    RECT {
        left: center_x - radius,
        top: center_y - radius,
        right: center_x + radius,
        bottom: center_y + radius,
    }
}

pub fn scale(value: i32, dpi: u32) -> i32 {
    ((i64::from(value) * i64::from(dpi) + 48) / 96) as i32
}

fn inset(rect: RECT, dx: i32, dy: i32) -> RECT {
    RECT {
        left: rect.left + dx,
        top: rect.top + dy,
        right: rect.right - dx,
        bottom: rect.bottom - dy,
    }
}

const fn rgb(red: u8, green: u8, blue: u8) -> u32 {
    (red as u32) | ((green as u32) << 8) | ((blue as u32) << 16)
}

fn create_font(pixel_height: i32, weight: i32) -> HFONT {
    let face: Vec<u16> = "Segoe UI"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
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

fn font_or_stock(font: HFONT) -> HFONT {
    if font.is_null() {
        unsafe { GetStockObject(DEFAULT_GUI_FONT) }
    } else {
        font
    }
}

fn delete_object(object: *mut core::ffi::c_void) {
    if !object.is_null() {
        unsafe {
            DeleteObject(object);
        }
    }
}

fn fill(hdc: HDC, rect: RECT, color: u32) {
    let brush = unsafe { CreateSolidBrush(color) };
    if brush.is_null() {
        return;
    }
    unsafe {
        FillRect(hdc, &rect, brush);
        DeleteObject(brush);
    }
}

fn round_region(rect: RECT, radius: i32) -> *mut core::ffi::c_void {
    let diameter = (radius * 2).max(1);
    unsafe {
        CreateRoundRectRgn(
            rect.left,
            rect.top,
            rect.right + 1,
            rect.bottom + 1,
            diameter,
            diameter,
        )
    }
}

fn fill_round(hdc: HDC, rect: RECT, radius: i32, color: u32) {
    with_region(round_region(rect, radius), color, |region, brush| unsafe {
        FillRgn(hdc, region, brush);
    });
}

fn frame_round(hdc: HDC, rect: RECT, radius: i32, color: u32, width: i32) {
    with_region(round_region(rect, radius), color, |region, brush| unsafe {
        FrameRgn(hdc, region, brush, width, width);
    });
}

fn fill_ellipse(hdc: HDC, rect: RECT, color: u32) {
    let region = unsafe { CreateEllipticRgn(rect.left, rect.top, rect.right + 1, rect.bottom + 1) };
    with_region(region, color, |region, brush| unsafe {
        FillRgn(hdc, region, brush);
    });
}

fn with_region(
    region: *mut core::ffi::c_void,
    color: u32,
    paint: impl FnOnce(*mut core::ffi::c_void, *mut core::ffi::c_void),
) {
    if region.is_null() {
        return;
    }
    let brush = unsafe { CreateSolidBrush(color) };
    if !brush.is_null() {
        paint(region, brush);
        unsafe {
            DeleteObject(brush);
        }
    }
    unsafe {
        DeleteObject(region);
    }
}

fn text(hdc: HDC, value: &str, mut rect: RECT, color: u32, format: u32, font: HFONT) {
    let wide: Vec<u16> = value.encode_utf16().collect();
    unsafe {
        SetTextColor(hdc, color);
        let previous = SelectObject(hdc, font);
        DrawTextW(hdc, wide.as_ptr(), wide.len() as i32, &mut rect, format);
        if !previous.is_null() {
            SelectObject(hdc, previous);
        }
    }
}
