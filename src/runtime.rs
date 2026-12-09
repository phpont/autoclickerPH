use crate::config::{Action, Config, ConfigError, MAX_ACTIONS, Mode};
use crate::input::{self, Input, Role, VK_ESCAPE};
use crate::queue::RawEvent;
use crate::timing::Scheduler;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Foreground {
    Own,
    External,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PulseOutcome {
    Sent,
    Failed {
        accepted: u32,
        error: u32,
        stuck_possible: bool,
    },
}

pub trait Platform {
    fn now(&mut self) -> Result<i64, u32>;
    fn current_seq(&self) -> u64;
    fn stop_seq(&self) -> u64;
    fn foreground(&mut self) -> Foreground;
    fn own_window_at(&mut self, point: Option<(i32, i32)>) -> Result<bool, u32>;
    fn async_down(&mut self, vk: u8) -> bool;
    fn mouse_buttons_swapped(&mut self) -> bool;
    fn send_pulse(&mut self, input: Input) -> PulseOutcome;
    fn arm_timer(&mut self, now: i64, deadline: i64) -> Result<(), u32>;
    fn cancel_timer(&mut self);
    fn publish_mask(&mut self, mask: &KeyMask, emergency: Input);
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct KeyMask([u64; 4]);

impl KeyMask {
    pub fn insert(&mut self, vk: u8) {
        self.0[usize::from(vk >> 6)] |= 1 << (vk & 63);
    }

    pub fn contains(&self, vk: u8) -> bool {
        self.0[usize::from(vk >> 6)] & (1 << (vk & 63)) != 0
    }

    pub fn words(&self) -> [u64; 4] {
        self.0
    }

    fn iter(&self) -> impl Iterator<Item = u8> + '_ {
        (0..=255u8).filter(|vk| self.contains(*vk))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EngineState {
    Disabled,
    AwaitTarget,
    Armed,
    Configuring,
    Faulted,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ActionStatus {
    #[default]
    Inactive,
    AwaitRelease,
    Ready,
    Repeating,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FaultKind {
    HookLost,
    QueueOverflow,
    WakeFailed,
    Timer,
    Clock,
    Wait,
    SendInput,
    StuckInput,
    SwappedButtons,
    SessionMonitor,
    UiNotify,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Fault {
    pub kind: FaultKind,
    pub win32: Option<u32>,
    pub fatal: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StopReason {
    OwnWindowFocused,
    SessionChanged,
    SessionUnavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CaptureKind {
    Action,
    Control,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CaptureStatus {
    #[default]
    Idle,
    Active {
        request: u32,
    },
    Captured {
        request: u32,
        input: Input,
    },
    Cancelled {
        request: u32,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ApplyError {
    NotEditing,
    Invalid(ConfigError),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Command {
    Enable,
    BeginConfigure,
    ApplyConfig { request: u32, config: Config },
    EndConfigure,
    StartCapture { request: u32, kind: CaptureKind },
    CancelCapture,
    ForegroundChanged { own: bool },
    Session { available: bool },
    SessionMonitor { available: bool },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Request {
    pub seq: u64,
    pub command: Command,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub state: EngineState,
    pub fault: Option<Fault>,
    pub stop_reason: Option<StopReason>,
    pub statuses: [ActionStatus; MAX_ACTIONS],
    pub capture: CaptureStatus,
    pub apply: Option<(u32, Result<(), ApplyError>)>,
    pub session_available: bool,
    pub timer_fallback: bool,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            state: EngineState::Disabled,
            fault: None,
            stop_reason: None,
            statuses: [ActionStatus::Inactive; MAX_ACTIONS],
            capture: CaptureStatus::Idle,
            apply: None,
            session_available: true,
            timer_fallback: false,
        }
    }
}

struct Slot {
    action: Action,
    status: ActionStatus,
    scheduler: Scheduler,
}

#[derive(Clone, Copy)]
struct ActiveCapture {
    request: u32,
    kind: CaptureKind,
    seq: u64,
}

enum Guard {
    Emit,
    Skip,
    Fault(FaultKind),
}

pub struct Runtime {
    frequency: i64,
    config: Config,
    slots: Vec<Slot>,
    mask: KeyMask,
    held: [bool; 256],
    state: EngineState,
    fault: Option<Fault>,
    stop_reason: Option<StopReason>,
    barrier: u64,
    session_available: bool,
    session_monitor: bool,
    capture: Option<ActiveCapture>,
    capture_status: CaptureStatus,
    apply_result: Option<(u32, Result<(), ApplyError>)>,
    timer_deadline: Option<i64>,
}

impl Runtime {
    pub fn new(frequency: i64, config: Config, platform: &mut dyn Platform) -> Self {
        let mut runtime = Self {
            frequency,
            slots: Vec::new(),
            config: config.clone(),
            mask: KeyMask::default(),
            held: [false; 256],
            state: EngineState::Disabled,
            fault: None,
            stop_reason: None,
            barrier: 0,
            session_available: true,
            session_monitor: false,
            capture: None,
            capture_status: CaptureStatus::Idle,
            apply_result: None,
            timer_deadline: None,
        };
        runtime.install_config(config, platform);
        runtime
    }

    #[cfg(test)]
    pub fn state(&self) -> EngineState {
        self.state
    }

    pub fn snapshot(&self) -> Snapshot {
        let mut statuses = [ActionStatus::Inactive; MAX_ACTIONS];
        for (status, slot) in statuses.iter_mut().zip(&self.slots) {
            *status = slot.status;
        }
        Snapshot {
            state: self.state,
            fault: self.fault,
            stop_reason: self.stop_reason,
            statuses,
            capture: self.capture_status,
            apply: self.apply_result,
            session_available: self.session_available,
            timer_fallback: false,
        }
    }

    pub fn sync_stop_latch(&mut self, platform: &mut dyn Platform) {
        let stop = platform.stop_seq();
        if stop <= self.barrier {
            return;
        }
        self.barrier = stop;
        if matches!(self.state, EngineState::AwaitTarget | EngineState::Armed) {
            self.halt(EngineState::Disabled, None, stop, platform);
        }
    }

    pub fn on_timer_fired(&mut self) {
        self.timer_deadline = None;
    }

    pub fn handle_event(&mut self, event: RawEvent, platform: &mut dyn Platform) {
        let vk = event.vk;
        if !self.mask.contains(vk) {
            return;
        }
        let fresh_down = event.down && !self.held[usize::from(vk)];
        self.held[usize::from(vk)] = event.down;

        if let Some(capture) = self.capture {
            if fresh_down && event.seq > capture.seq {
                self.on_capture_press(capture, vk, platform);
            }
            return;
        }

        let Some(input) = Input::from_vk(u32::from(vk)) else {
            return;
        };
        if input == self.config.toggle {
            if fresh_down {
                self.on_toggle(event.seq, platform);
            }
            return;
        }
        if self.state != EngineState::Armed {
            return;
        }
        let Some(index) = self.slots.iter().position(|s| s.action.input == input) else {
            return;
        };

        let slot = &self.slots[index];
        match (slot.action.mode, slot.status, event.down) {
            (Mode::Hold, ActionStatus::Ready, true) if fresh_down => {
                if input.is_mouse() && !matches!(platform.own_window_at(event.point), Ok(false)) {
                    self.slots[index].status = ActionStatus::AwaitRelease;
                    return;
                }
                let Some(now) = self.now(platform) else {
                    return;
                };
                let slot = &mut self.slots[index];
                slot.scheduler.start_now(now);
                slot.status = ActionStatus::Repeating;
                if self.fire_slot(index, now, platform) {
                    self.rearm_timer(now, platform);
                }
            }
            (Mode::Hold, ActionStatus::Repeating | ActionStatus::AwaitRelease, false) => {
                self.slots[index].status = ActionStatus::Ready;
            }
            (Mode::Continuous, ActionStatus::Repeating, true) => {
                self.slots[index].status = ActionStatus::AwaitRelease;
            }
            (Mode::Continuous, ActionStatus::AwaitRelease, false) => {
                let Some(now) = self.now(platform) else {
                    return;
                };
                let slot = &mut self.slots[index];
                slot.scheduler.start_after(now);
                slot.status = ActionStatus::Repeating;
            }
            _ => {}
        }
    }

    pub fn handle_request(&mut self, request: Request, platform: &mut dyn Platform) {
        let seq = request.seq;
        match request.command {
            Command::Enable => self.enable(seq, platform),
            Command::BeginConfigure => {
                if self.is_fatal() || self.state == EngineState::Configuring {
                    return;
                }
                self.fault = None;
                self.stop_reason = None;
                self.apply_result = None;
                self.halt(EngineState::Configuring, None, seq, platform);
            }
            Command::ApplyConfig { request, config } => {
                let result = if self.state != EngineState::Configuring || self.capture.is_some() {
                    Err(ApplyError::NotEditing)
                } else {
                    config.validate().map_err(ApplyError::Invalid)
                };
                if result.is_ok() {
                    self.install_config(config, platform);
                    self.state = EngineState::Disabled;
                }
                self.apply_result = Some((request, result));
            }
            Command::EndConfigure => {
                if self.state == EngineState::Configuring {
                    self.cancel_capture(platform);
                    self.state = EngineState::Disabled;
                }
            }
            Command::StartCapture { request, kind } => {
                if self.state != EngineState::Configuring || self.capture.is_some() {
                    self.capture_status = CaptureStatus::Cancelled { request };
                    return;
                }
                self.capture = Some(ActiveCapture { request, kind, seq });
                self.capture_status = CaptureStatus::Active { request };
                self.update_mask(platform);
            }
            Command::CancelCapture => self.cancel_capture(platform),
            Command::ForegroundChanged { own } => match self.state {
                EngineState::AwaitTarget if !own => self.arm(platform),
                EngineState::Armed if own => {
                    self.halt(
                        EngineState::Disabled,
                        Some(StopReason::OwnWindowFocused),
                        seq,
                        platform,
                    );
                }
                _ => {}
            },
            Command::Session { available } => {
                self.session_available = available;
                if available {
                    self.resync_held(platform);
                    return;
                }
                match self.state {
                    EngineState::AwaitTarget | EngineState::Armed | EngineState::Configuring => {
                        self.cancel_capture(platform);
                        self.halt(
                            EngineState::Disabled,
                            Some(StopReason::SessionChanged),
                            seq,
                            platform,
                        );
                    }
                    EngineState::Disabled | EngineState::Faulted => {}
                }
            }
            Command::SessionMonitor { available } => {
                self.session_monitor = available;
                if !available {
                    self.fail(FaultKind::SessionMonitor, None, true, platform);
                }
            }
        }
    }

    pub fn fail(
        &mut self,
        kind: FaultKind,
        win32: Option<u32>,
        fatal: bool,
        platform: &mut dyn Platform,
    ) {
        if self.is_fatal() && !fatal {
            return;
        }
        self.cancel_capture(platform);
        let seq = platform.current_seq();
        self.halt(EngineState::Faulted, None, seq, platform);
        self.fault = Some(Fault { kind, win32, fatal });
    }

    pub fn resync_held(&mut self, platform: &mut dyn Platform) {
        for vk in self.mask.iter() {
            self.held[usize::from(vk)] = platform.async_down(vk);
        }
    }

    pub fn service(&mut self, platform: &mut dyn Platform) {
        if self.state != EngineState::Armed {
            self.cancel_timer(platform);
            return;
        }
        let Some(now) = self.now(platform) else {
            return;
        };
        for index in 0..self.slots.len() {
            let slot = &self.slots[index];
            if slot.status == ActionStatus::Repeating
                && slot.scheduler.next_deadline() <= now
                && !self.fire_slot(index, now, platform)
            {
                return;
            }
        }
        self.rearm_timer(now, platform);
    }

    pub fn is_emitting_state(&self) -> bool {
        matches!(self.state, EngineState::AwaitTarget | EngineState::Armed)
    }

    fn is_fatal(&self) -> bool {
        self.fault.is_some_and(|fault| fault.fatal)
    }

    fn now(&mut self, platform: &mut dyn Platform) -> Option<i64> {
        match platform.now() {
            Ok(now) => Some(now),
            Err(error) => {
                self.fail(FaultKind::Clock, Some(error), true, platform);
                None
            }
        }
    }

    fn fire_slot(&mut self, index: usize, now: i64, platform: &mut dyn Platform) -> bool {
        let stop = platform.stop_seq();
        if stop > self.barrier {
            self.barrier = stop;
            self.halt(EngineState::Disabled, None, stop, platform);
            return false;
        }
        let input = self.slots[index].action.input;
        match self.guard(input, platform) {
            Guard::Emit => match platform.send_pulse(input) {
                PulseOutcome::Sent => {}
                PulseOutcome::Failed {
                    error,
                    stuck_possible,
                    ..
                } => {
                    let kind = if stuck_possible {
                        FaultKind::StuckInput
                    } else {
                        FaultKind::SendInput
                    };
                    self.fail(kind, Some(error), stuck_possible, platform);
                    return false;
                }
            },
            Guard::Skip => {}
            Guard::Fault(kind) => {
                self.fail(kind, None, false, platform);
                return false;
            }
        }
        self.slots[index].scheduler.advance_after_fire(now);
        true
    }

    fn guard(&self, input: Input, platform: &mut dyn Platform) -> Guard {
        if platform.foreground() != Foreground::External {
            return Guard::Skip;
        }
        if input.is_mouse() {
            if input.is_swappable_mouse_button() && platform.mouse_buttons_swapped() {
                return Guard::Fault(FaultKind::SwappedButtons);
            }
            if !matches!(platform.own_window_at(None), Ok(false)) {
                return Guard::Skip;
            }
        }
        Guard::Emit
    }

    fn rearm_timer(&mut self, now: i64, platform: &mut dyn Platform) {
        let next = self
            .slots
            .iter()
            .filter(|slot| slot.status == ActionStatus::Repeating)
            .map(|slot| slot.scheduler.next_deadline())
            .min();
        let Some(deadline) = next else {
            self.cancel_timer(platform);
            return;
        };
        if self.timer_deadline == Some(deadline) {
            return;
        }
        match platform.arm_timer(now, deadline) {
            Ok(()) => self.timer_deadline = Some(deadline),
            Err(error) => self.fail(FaultKind::Timer, Some(error), false, platform),
        }
    }

    fn cancel_timer(&mut self, platform: &mut dyn Platform) {
        if self.timer_deadline.take().is_some() {
            platform.cancel_timer();
        }
    }

    fn enable(&mut self, seq: u64, platform: &mut dyn Platform) {
        if seq <= self.barrier {
            return;
        }
        match self.state {
            EngineState::Disabled => {}
            EngineState::Faulted if !self.is_fatal() => {}
            _ => return,
        }
        if !self.session_available || !self.session_monitor {
            self.stop_reason = Some(StopReason::SessionUnavailable);
            return;
        }
        if self.config.uses_swappable_mouse_button() && platform.mouse_buttons_swapped() {
            self.fail(FaultKind::SwappedButtons, None, false, platform);
            return;
        }
        self.fault = None;
        self.stop_reason = None;
        if platform.foreground() == Foreground::Own {
            self.state = EngineState::AwaitTarget;
        } else {
            self.arm(platform);
        }
    }

    fn arm(&mut self, platform: &mut dyn Platform) {
        let Some(now) = self.now(platform) else {
            return;
        };
        for slot in &mut self.slots {
            let vk = slot.action.input.vk();
            let pressed = self.held[usize::from(vk)] || platform.async_down(vk);
            self.held[usize::from(vk)] = pressed;
            slot.status = match (slot.action.mode, pressed) {
                (_, true) => ActionStatus::AwaitRelease,
                (Mode::Hold, false) => ActionStatus::Ready,
                (Mode::Continuous, false) => {
                    slot.scheduler.start_now(now);
                    ActionStatus::Repeating
                }
            };
        }
        self.state = EngineState::Armed;
    }

    fn on_toggle(&mut self, seq: u64, platform: &mut dyn Platform) {
        match self.state {
            EngineState::Disabled | EngineState::Faulted => self.enable(seq, platform),
            EngineState::AwaitTarget | EngineState::Armed => {
                self.halt(EngineState::Disabled, None, seq, platform);
            }
            EngineState::Configuring => {}
        }
    }

    fn on_capture_press(&mut self, capture: ActiveCapture, vk: u8, platform: &mut dyn Platform) {
        let request = capture.request;
        let role = match capture.kind {
            CaptureKind::Action => Role::Action,
            CaptureKind::Control => Role::Control,
        };
        let status = if vk == VK_ESCAPE {
            CaptureStatus::Cancelled { request }
        } else {
            match Input::from_vk(u32::from(vk)) {
                Some(input) if input.allowed_for(role) => {
                    CaptureStatus::Captured { request, input }
                }
                _ => return,
            }
        };
        self.capture = None;
        self.capture_status = status;
        self.update_mask(platform);
    }

    fn cancel_capture(&mut self, platform: &mut dyn Platform) {
        if let Some(capture) = self.capture.take() {
            self.capture_status = CaptureStatus::Cancelled {
                request: capture.request,
            };
            self.update_mask(platform);
        }
    }

    fn halt(
        &mut self,
        next: EngineState,
        reason: Option<StopReason>,
        barrier: u64,
        platform: &mut dyn Platform,
    ) {
        for slot in &mut self.slots {
            slot.status = ActionStatus::Inactive;
        }
        self.barrier = self.barrier.max(barrier);
        self.state = next;
        if reason.is_some() {
            self.stop_reason = reason;
        }
        self.cancel_timer(platform);
    }

    fn install_config(&mut self, config: Config, platform: &mut dyn Platform) {
        self.slots = config
            .actions
            .iter()
            .map(|action| Slot {
                action: *action,
                status: ActionStatus::Inactive,
                scheduler: Scheduler::new(self.frequency, action.rate),
            })
            .collect();
        self.config = config;
        self.update_mask(platform);
    }

    fn update_mask(&mut self, platform: &mut dyn Platform) {
        let mut mask = KeyMask::default();
        for action in &self.config.actions {
            mask.insert(action.input.vk());
        }
        mask.insert(self.config.toggle.vk());
        if let Some(capture) = self.capture {
            let role = match capture.kind {
                CaptureKind::Action => Role::Action,
                CaptureKind::Control => Role::Control,
            };
            for input in input::catalog().filter(|input| input.allowed_for(role)) {
                mask.insert(input.vk());
            }
            mask.insert(VK_ESCAPE);
        }

        let previous = self.mask;
        platform.publish_mask(&mask, self.config.emergency);
        self.mask = mask;
        for vk in 0..=255u8 {
            match (previous.contains(vk), mask.contains(vk)) {
                (true, false) => self.held[usize::from(vk)] = false,
                (false, true) => self.held[usize::from(vk)] = platform.async_down(vk),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    const FREQ: i64 = 10_000_000;
    const SECOND: i64 = FREQ;

    fn key(token: &str) -> Input {
        Input::from_token(token).unwrap()
    }

    struct Fake {
        now: i64,
        seq: u64,
        stop: u64,
        foreground: Foreground,
        over_own: bool,
        async_down: [bool; 256],
        swapped: bool,
        sent: Vec<(i64, Input)>,
        outcomes: VecDeque<PulseOutcome>,
        timer: Option<i64>,
        timer_error: bool,
        clock_error: bool,
        mask: KeyMask,
        emergency: Option<Input>,
        stop_after_pulses: Option<usize>,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                now: 1_000,
                seq: 0,
                stop: 0,
                foreground: Foreground::External,
                over_own: false,
                async_down: [false; 256],
                swapped: false,
                sent: Vec::new(),
                outcomes: VecDeque::new(),
                timer: None,
                timer_error: false,
                clock_error: false,
                mask: KeyMask::default(),
                emergency: None,
                stop_after_pulses: None,
            }
        }

        fn next_seq(&mut self) -> u64 {
            self.seq += 1;
            self.seq
        }

        fn latch_stop(&mut self) {
            self.stop = self.next_seq();
        }

        fn count(&self, input: Input) -> usize {
            self.sent.iter().filter(|(_, i)| *i == input).count()
        }
    }

    impl Platform for Fake {
        fn now(&mut self) -> Result<i64, u32> {
            if self.clock_error {
                Err(87)
            } else {
                Ok(self.now)
            }
        }
        fn current_seq(&self) -> u64 {
            self.seq
        }
        fn stop_seq(&self) -> u64 {
            self.stop
        }
        fn foreground(&mut self) -> Foreground {
            self.foreground
        }
        fn own_window_at(&mut self, point: Option<(i32, i32)>) -> Result<bool, u32> {
            match point {
                Some((x, _)) => Ok(x < 0),
                None => Ok(self.over_own),
            }
        }
        fn async_down(&mut self, vk: u8) -> bool {
            self.async_down[usize::from(vk)]
        }
        fn mouse_buttons_swapped(&mut self) -> bool {
            self.swapped
        }
        fn send_pulse(&mut self, input: Input) -> PulseOutcome {
            let outcome = self.outcomes.pop_front().unwrap_or(PulseOutcome::Sent);
            if outcome == PulseOutcome::Sent {
                self.sent.push((self.now, input));
                if self.stop_after_pulses == Some(self.sent.len()) {
                    self.latch_stop();
                }
            }
            outcome
        }
        fn arm_timer(&mut self, _now: i64, deadline: i64) -> Result<(), u32> {
            if self.timer_error {
                return Err(5);
            }
            self.timer = Some(deadline);
            Ok(())
        }
        fn cancel_timer(&mut self) {
            self.timer = None;
        }
        fn publish_mask(&mut self, mask: &KeyMask, emergency: Input) {
            self.mask = *mask;
            self.emergency = Some(emergency);
        }
    }

    struct Harness {
        rt: Runtime,
        p: Fake,
    }

    impl Harness {
        fn new(config: Config) -> Self {
            let mut p = Fake::new();
            let mut rt = Runtime::new(FREQ, config, &mut p);
            rt.handle_request(
                Request {
                    seq: 0,
                    command: Command::SessionMonitor { available: true },
                },
                &mut p,
            );
            Self { rt, p }
        }

        fn command(&mut self, command: Command) {
            let seq = self.p.next_seq();
            self.rt
                .handle_request(Request { seq, command }, &mut self.p);
            self.rt.service(&mut self.p);
        }

        fn enable(&mut self) {
            self.command(Command::Enable);
        }

        fn edge(&mut self, input: Input, down: bool) {
            self.edge_at(input, down, None);
        }

        fn edge_at(&mut self, input: Input, down: bool, point: Option<(i32, i32)>) {
            let seq = self.p.next_seq();
            self.raw(RawEvent {
                seq,
                vk: input.vk(),
                down,
                point,
            });
        }

        fn raw(&mut self, event: RawEvent) {
            self.rt.handle_event(event, &mut self.p);
            self.rt.service(&mut self.p);
        }

        fn tap(&mut self, input: Input) {
            self.edge(input, true);
            self.edge(input, false);
        }

        fn wake(&mut self) {
            self.rt.sync_stop_latch(&mut self.p);
            self.rt.service(&mut self.p);
        }

        fn run_until(&mut self, end: i64) {
            while let Some(deadline) = self.p.timer {
                if deadline > end {
                    break;
                }
                self.p.now = self.p.now.max(deadline);
                self.p.timer = None;
                self.rt.on_timer_fired();
                self.wake();
            }
            self.p.now = self.p.now.max(end);
        }

        fn status(&self, index: usize) -> ActionStatus {
            self.rt.snapshot().statuses[index]
        }
    }

    fn rfc_config() -> Config {
        Config {
            actions: vec![
                Action {
                    input: Input::LEFT_MOUSE,
                    mode: Mode::Hold,
                    rate: 20,
                },
                Action {
                    input: Input::RIGHT_MOUSE,
                    mode: Mode::Continuous,
                    rate: 10,
                },
                Action {
                    input: key("keyboard.space"),
                    mode: Mode::Continuous,
                    rate: 5,
                },
            ],
            toggle: key("keyboard.f8"),
            emergency: key("keyboard.f12"),
        }
    }

    #[test]
    fn default_hold_needs_fresh_press_and_release_cancels() {
        let mut h = Harness::new(Config::default());
        assert_eq!(h.rt.state(), EngineState::Disabled);
        h.enable();
        assert_eq!(h.rt.state(), EngineState::Armed);
        assert_eq!(h.status(0), ActionStatus::Ready);
        h.run_until(h.p.now + SECOND);
        assert!(h.p.sent.is_empty(), "no pulse before a new press");

        let start = h.p.now;
        h.edge(Input::LEFT_MOUSE, true);
        assert_eq!(
            h.p.sent,
            vec![(start, Input::LEFT_MOUSE)],
            "immediate pulse"
        );
        h.run_until(start + SECOND - 1);
        assert_eq!(h.p.count(Input::LEFT_MOUSE), 20);

        h.edge(Input::LEFT_MOUSE, false);
        assert_eq!(h.status(0), ActionStatus::Ready);
        assert_eq!(h.p.timer, None, "no timer without eligible work");
        h.run_until(h.p.now + SECOND);
        assert_eq!(h.p.count(Input::LEFT_MOUSE), 20);

        h.tap(Input::KEY_V);
        assert_eq!(h.rt.state(), EngineState::Disabled);
        h.edge(Input::LEFT_MOUSE, true);
        assert_eq!(h.p.count(Input::LEFT_MOUSE), 20);
    }

    #[test]
    fn independent_rates_and_global_stop() {
        let mut h = Harness::new(rfc_config());
        let space = key("keyboard.space");
        let f8 = key("keyboard.f8");
        let start = h.p.now;
        h.tap(f8);
        assert_eq!(h.rt.state(), EngineState::Armed);
        h.edge(Input::LEFT_MOUSE, true);
        h.run_until(start + SECOND - 1);
        assert_eq!(h.p.count(Input::LEFT_MOUSE), 20);
        assert_eq!(h.p.count(Input::RIGHT_MOUSE), 10);
        assert_eq!(h.p.count(space), 5);

        h.edge(Input::LEFT_MOUSE, false);
        h.run_until(start + 2 * SECOND - 1);
        assert_eq!(h.p.count(Input::LEFT_MOUSE), 20, "released hold stopped");
        assert_eq!(h.p.count(Input::RIGHT_MOUSE), 20, "others unaffected");
        assert_eq!(h.p.count(space), 10);

        h.p.latch_stop();
        h.wake();
        assert_eq!(h.rt.state(), EngineState::Disabled);
        let total = h.p.sent.len();
        h.run_until(start + 5 * SECOND);
        assert_eq!(h.p.sent.len(), total);
        assert_eq!(h.p.timer, None);
    }

    #[test]
    fn multiple_holds_follow_their_own_presses() {
        let mut config = Config::default();
        let e = key("keyboard.e");
        config.actions.push(Action {
            input: e,
            mode: Mode::Hold,
            rate: 10,
        });
        let mut h = Harness::new(config);
        h.enable();
        let start = h.p.now;
        h.edge(Input::LEFT_MOUSE, true);
        h.run_until(start + SECOND / 2);
        h.edge(e, true);
        let e_start = h.p.now;
        h.run_until(start + SECOND - 1);
        h.edge(Input::LEFT_MOUSE, false);
        h.run_until(e_start + SECOND - 1);
        assert_eq!(h.p.count(Input::LEFT_MOUSE), 20);
        assert_eq!(h.p.count(e), 10, "phase of E unaffected by left release");
        h.edge(e, false);
        assert_eq!(h.status(1), ActionStatus::Ready);
    }

    #[test]
    fn rapid_edges_autorepeat_and_held_at_arm() {
        let mut config = Config::default();
        let space = key("keyboard.space");
        config.actions[0].input = space;
        let mut h = Harness::new(config);
        h.enable();

        let a = h.p.next_seq();
        let b = h.p.next_seq();
        h.rt.handle_event(
            RawEvent {
                seq: a,
                vk: space.vk(),
                down: true,
                point: None,
            },
            &mut h.p,
        );
        h.rt.handle_event(
            RawEvent {
                seq: b,
                vk: space.vk(),
                down: false,
                point: None,
            },
            &mut h.p,
        );
        h.rt.service(&mut h.p);
        assert_eq!(h.p.count(space), 1);
        assert_eq!(h.status(0), ActionStatus::Ready);

        let start = h.p.now;
        h.edge(space, true);
        let deadline = h.p.timer.unwrap();
        for _ in 0..5 {
            h.edge(space, true);
        }
        assert_eq!(h.p.timer, Some(deadline));
        assert_eq!(h.p.count(space), 2);
        h.run_until(start + SECOND - 1);
        assert_eq!(h.p.count(space), 21);
        h.edge(space, false);
        h.edge(space, false);
        assert_eq!(h.status(0), ActionStatus::Ready);

        h.edge(Input::KEY_V, true);
        h.edge(Input::KEY_V, true);
        h.edge(Input::KEY_V, true);
        assert_eq!(h.rt.state(), EngineState::Disabled);
        h.edge(Input::KEY_V, false);

        h.p.async_down[usize::from(space.vk())] = true;
        h.enable();
        assert_eq!(h.status(0), ActionStatus::AwaitRelease);
        h.edge(space, true);
        assert_eq!(h.p.count(space), 21);
        h.p.async_down[usize::from(space.vk())] = false;
        h.edge(space, false);
        assert_eq!(h.status(0), ActionStatus::Ready);
        h.edge(space, true);
        assert_eq!(h.p.count(space), 22);
    }

    #[test]
    fn stop_latch_beats_older_enable_and_requires_new_enable() {
        let mut h = Harness::new(rfc_config());
        let enable_seq = h.p.next_seq();
        h.p.latch_stop();
        h.rt.sync_stop_latch(&mut h.p);
        h.rt.handle_request(
            Request {
                seq: enable_seq,
                command: Command::Enable,
            },
            &mut h.p,
        );
        h.rt.service(&mut h.p);
        assert_eq!(h.rt.state(), EngineState::Disabled, "stale enable dropped");
        assert!(h.p.sent.is_empty());

        let stale_toggle = h.p.next_seq();
        h.p.latch_stop();
        h.rt.sync_stop_latch(&mut h.p);
        h.raw(RawEvent {
            seq: stale_toggle,
            vk: key("keyboard.f8").vk(),
            down: true,
            point: None,
        });
        assert_eq!(h.rt.state(), EngineState::Disabled);
        h.edge(key("keyboard.f8"), false);

        h.enable();
        assert_eq!(h.rt.state(), EngineState::Armed);
        assert_eq!(h.p.sent.len(), 2, "continuous actions pulse immediately");
    }

    #[test]
    fn no_down_after_stop_acknowledged_mid_batch() {
        let mut h = Harness::new(rfc_config());
        h.p.stop_after_pulses = Some(1);
        h.enable();
        assert_eq!(h.p.sent.len(), 1);
        assert_eq!(h.rt.state(), EngineState::Disabled);
        h.run_until(h.p.now + SECOND);
        assert_eq!(h.p.sent.len(), 1);

        let f8 = key("keyboard.f8");
        let mut h = Harness::new(rfc_config());
        for round in 0..6 {
            h.tap(f8);
            let expected = if round % 2 == 0 {
                EngineState::Armed
            } else {
                EngineState::Disabled
            };
            assert_eq!(h.rt.state(), expected);
        }
    }

    #[test]
    fn overflow_fault_stops_and_recovers_only_explicitly() {
        let mut h = Harness::new(rfc_config());
        h.enable();
        let sent = h.p.sent.len();
        h.rt.fail(FaultKind::QueueOverflow, None, false, &mut h.p);
        h.rt.resync_held(&mut h.p);
        assert_eq!(h.rt.state(), EngineState::Faulted);
        h.run_until(h.p.now + SECOND);
        assert_eq!(h.p.sent.len(), sent);
        h.enable();
        assert_eq!(h.rt.state(), EngineState::Armed);
        assert_eq!(h.rt.snapshot().fault, None);
    }

    #[test]
    fn capture_disarms_filters_stale_events_and_needs_release() {
        let mut h = Harness::new(rfc_config());
        let f8 = key("keyboard.f8");
        h.tap(f8);
        assert_eq!(h.rt.state(), EngineState::Armed);

        h.command(Command::BeginConfigure);
        assert_eq!(h.rt.state(), EngineState::Configuring);
        let sent = h.p.sent.len();
        h.run_until(h.p.now + SECOND);
        assert_eq!(h.p.sent.len(), sent, "nothing emitted while configuring");
        h.tap(f8);
        assert_eq!(h.rt.state(), EngineState::Configuring, "toggle inert");

        let stale = h.p.next_seq();
        let g = key("keyboard.g");
        h.p.async_down[usize::from(key("keyboard.enter").vk())] = true;
        h.command(Command::StartCapture {
            request: 7,
            kind: CaptureKind::Control,
        });
        assert!(h.p.mask.contains(VK_ESCAPE));
        h.raw(RawEvent {
            seq: stale,
            vk: g.vk(),
            down: true,
            point: None,
        });
        assert_eq!(
            h.rt.snapshot().capture,
            CaptureStatus::Active { request: 7 }
        );
        h.edge(g, false);

        h.edge(key("keyboard.enter"), true);
        assert_eq!(
            h.rt.snapshot().capture,
            CaptureStatus::Active { request: 7 }
        );
        h.edge(key("keyboard.enter"), false);
        h.edge(Input::LEFT_MOUSE, true);
        assert_eq!(
            h.rt.snapshot().capture,
            CaptureStatus::Active { request: 7 }
        );

        h.edge(key("keyboard.f9"), true);
        assert_eq!(
            h.rt.snapshot().capture,
            CaptureStatus::Captured {
                request: 7,
                input: key("keyboard.f9")
            }
        );
        assert!(!h.p.mask.contains(VK_ESCAPE), "capture mask removed");

        h.command(Command::StartCapture {
            request: 8,
            kind: CaptureKind::Action,
        });
        h.edge_raw_vk(VK_ESCAPE, true);
        assert_eq!(
            h.rt.snapshot().capture,
            CaptureStatus::Cancelled { request: 8 }
        );
        h.command(Command::EndConfigure);
        assert_eq!(h.rt.state(), EngineState::Disabled);
        h.tap(f8);
        assert_eq!(h.rt.state(), EngineState::Armed, "previous config intact");
    }

    impl Harness {
        fn edge_raw_vk(&mut self, vk: u8, down: bool) {
            let seq = self.p.next_seq();
            self.raw(RawEvent {
                seq,
                vk,
                down,
                point: None,
            });
        }
    }

    #[test]
    fn applied_toggle_needs_release_before_use() {
        let mut h = Harness::new(Config::default());
        h.command(Command::BeginConfigure);
        let f9 = key("keyboard.f9");
        let config = Config {
            toggle: f9,
            ..Config::default()
        };
        h.p.async_down[usize::from(f9.vk())] = true;
        h.command(Command::ApplyConfig { request: 1, config });
        assert_eq!(h.rt.snapshot().apply, Some((1, Ok(()))));
        assert_eq!(h.rt.state(), EngineState::Disabled);
        h.edge(f9, true);
        assert_eq!(h.rt.state(), EngineState::Disabled);
        h.edge(f9, false);
        h.edge(f9, true);
        assert_eq!(h.rt.state(), EngineState::Armed);
    }

    #[test]
    fn invalid_config_is_rejected_and_previous_kept() {
        let mut h = Harness::new(Config::default());
        let mut bad = Config::default();
        bad.actions[0].rate = 0;
        h.command(Command::ApplyConfig {
            request: 1,
            config: bad.clone(),
        });
        assert_eq!(
            h.rt.snapshot().apply,
            Some((1, Err(ApplyError::NotEditing)))
        );

        h.command(Command::BeginConfigure);
        h.command(Command::ApplyConfig {
            request: 2,
            config: bad,
        });
        assert_eq!(
            h.rt.snapshot().apply,
            Some((
                2,
                Err(ApplyError::Invalid(ConfigError::RateOutOfRange(
                    Input::LEFT_MOUSE
                )))
            ))
        );
        assert_eq!(h.rt.state(), EngineState::Configuring);
        h.command(Command::EndConfigure);
        h.enable();
        h.edge(Input::LEFT_MOUSE, true);
        let start = h.p.now;
        h.run_until(start + SECOND - 1);
        assert_eq!(h.p.count(Input::LEFT_MOUSE), 20, "old rate still applied");
    }

    #[test]
    fn coincident_and_late_deadlines_fire_once_per_action() {
        let mut config = rfc_config();
        config.actions[1].rate = 5;
        let mut h = Harness::new(config);
        h.enable();
        assert_eq!(h.p.sent.len(), 2);
        assert_eq!(
            h.p.sent.iter().map(|(_, i)| *i).collect::<Vec<_>>(),
            vec![Input::RIGHT_MOUSE, key("keyboard.space")],
            "stable order by action index"
        );
        h.p.now += SECOND * 7 / 10;
        h.rt.on_timer_fired();
        h.wake();
        assert_eq!(h.p.sent.len(), 4);
        let next = h.p.timer.unwrap();
        assert!(next > h.p.now);
        assert!(next - h.p.now <= SECOND / 5);

        let before = h.p.sent.len();
        h.rt.on_timer_fired();
        h.wake();
        assert_eq!(h.p.sent.len(), before);
        assert_eq!(h.p.timer, Some(next), "re-armed for the same deadline");
    }

    #[test]
    fn send_input_failures_fault_with_correct_severity() {
        let failure = |accepted, stuck_possible| PulseOutcome::Failed {
            accepted,
            error: 5,
            stuck_possible,
        };

        let mut h = Harness::new(rfc_config());
        h.p.outcomes.push_back(failure(0, false));
        h.enable();
        let fault = h.rt.snapshot().fault.unwrap();
        assert_eq!(fault.kind, FaultKind::SendInput);
        assert!(!fault.fatal);
        assert_eq!(h.rt.state(), EngineState::Faulted);
        assert!(h.p.sent.is_empty());
        h.enable();
        assert_eq!(h.rt.state(), EngineState::Armed, "recoverable by enable");

        let mut h = Harness::new(rfc_config());
        h.p.outcomes.push_back(failure(1, false));
        h.enable();
        assert!(!h.rt.snapshot().fault.unwrap().fatal);

        let mut h = Harness::new(rfc_config());
        h.p.outcomes.push_back(failure(1, true));
        h.enable();
        let fault = h.rt.snapshot().fault.unwrap();
        assert_eq!(fault.kind, FaultKind::StuckInput);
        assert!(fault.fatal);
        h.enable();
        assert_eq!(h.rt.state(), EngineState::Faulted, "blocking until restart");
        h.command(Command::BeginConfigure);
        assert_eq!(h.rt.state(), EngineState::Faulted);
    }

    #[test]
    fn critical_failures_disarm_observably() {
        let mut h = Harness::new(rfc_config());
        h.enable();
        h.rt.fail(FaultKind::HookLost, None, true, &mut h.p);
        assert_eq!(h.rt.state(), EngineState::Faulted);
        assert_eq!(h.p.timer, None);
        h.rt.fail(FaultKind::QueueOverflow, None, false, &mut h.p);
        assert_eq!(h.rt.snapshot().fault.unwrap().kind, FaultKind::HookLost);
        h.tap(key("keyboard.f8"));
        assert_eq!(h.rt.state(), EngineState::Faulted);

        let mut h = Harness::new(rfc_config());
        h.p.timer_error = true;
        h.enable();
        assert_eq!(h.rt.snapshot().fault.unwrap().kind, FaultKind::Timer);

        let mut h = Harness::new(rfc_config());
        h.p.clock_error = true;
        h.enable();
        let fault = h.rt.snapshot().fault.unwrap();
        assert_eq!((fault.kind, fault.fatal), (FaultKind::Clock, true));
        assert!(h.p.sent.is_empty());
    }

    #[test]
    fn session_loss_stops_and_never_resumes() {
        let mut h = Harness::new(rfc_config());
        h.enable();
        h.command(Command::Session { available: false });
        assert_eq!(h.rt.state(), EngineState::Disabled);
        assert_eq!(
            h.rt.snapshot().stop_reason,
            Some(StopReason::SessionChanged)
        );
        let sent = h.p.sent.len();
        h.enable();
        assert_eq!(h.rt.state(), EngineState::Disabled, "refused while locked");
        assert_eq!(
            h.rt.snapshot().stop_reason,
            Some(StopReason::SessionUnavailable)
        );
        h.command(Command::Session { available: true });
        assert_eq!(
            h.rt.state(),
            EngineState::Disabled,
            "unlock does not resume"
        );
        h.run_until(h.p.now + SECOND);
        assert_eq!(h.p.sent.len(), sent);
        h.enable();
        assert_eq!(h.rt.state(), EngineState::Armed);

        h.command(Command::BeginConfigure);
        h.command(Command::StartCapture {
            request: 3,
            kind: CaptureKind::Action,
        });
        h.command(Command::Session { available: false });
        assert_eq!(h.rt.state(), EngineState::Disabled);
        assert_eq!(
            h.rt.snapshot().capture,
            CaptureStatus::Cancelled { request: 3 }
        );

        let mut h = Harness::new(rfc_config());
        h.command(Command::SessionMonitor { available: false });
        h.enable();
        assert_eq!(h.rt.state(), EngineState::Faulted);
        assert_eq!(
            h.rt.snapshot().fault.unwrap().kind,
            FaultKind::SessionMonitor
        );

        let mut p = Fake::new();
        let mut rt = Runtime::new(FREQ, rfc_config(), &mut p);
        rt.handle_request(
            Request {
                seq: 1,
                command: Command::Enable,
            },
            &mut p,
        );
        assert_eq!(rt.state(), EngineState::Disabled);
    }

    #[test]
    fn own_window_focus_and_cursor_guards() {
        let mut h = Harness::new(rfc_config());
        h.p.foreground = Foreground::Own;
        h.enable();
        assert_eq!(h.rt.state(), EngineState::AwaitTarget);
        h.run_until(h.p.now + SECOND);
        assert!(h.p.sent.is_empty(), "never types into AutoClicker");

        h.p.async_down[usize::from(key("keyboard.space").vk())] = true;
        h.p.foreground = Foreground::External;
        h.command(Command::ForegroundChanged { own: false });
        assert_eq!(h.rt.state(), EngineState::Armed);
        assert_eq!(h.status(2), ActionStatus::AwaitRelease);
        assert_eq!(h.p.count(Input::RIGHT_MOUSE), 1);

        h.p.over_own = true;
        let start = h.p.now;
        h.run_until(start + SECOND);
        assert_eq!(h.p.count(Input::RIGHT_MOUSE), 1);
        h.p.over_own = false;
        h.run_until(start + SECOND + SECOND / 10);
        assert_eq!(h.p.count(Input::RIGHT_MOUSE), 2, "no retroactive burst");

        h.edge_at(Input::LEFT_MOUSE, true, Some((-5, 5)));
        assert_eq!(h.status(0), ActionStatus::AwaitRelease);
        assert_eq!(h.p.count(Input::LEFT_MOUSE), 0);
        h.edge_at(Input::LEFT_MOUSE, false, Some((-5, 5)));
        h.edge_at(Input::LEFT_MOUSE, true, Some((50, 5)));
        assert_eq!(h.p.count(Input::LEFT_MOUSE), 1);

        h.p.foreground = Foreground::Own;
        h.command(Command::ForegroundChanged { own: true });
        assert_eq!(h.rt.state(), EngineState::Disabled);
        assert_eq!(
            h.rt.snapshot().stop_reason,
            Some(StopReason::OwnWindowFocused)
        );

        let mut h = Harness::new(rfc_config());
        h.enable();
        let sent = h.p.sent.len();
        h.p.foreground = Foreground::Own;
        h.run_until(h.p.now + SECOND);
        h.p.foreground = Foreground::Unknown;
        h.run_until(h.p.now + SECOND);
        assert_eq!(h.p.sent.len(), sent, "never injects into AutoClicker");
        assert_eq!(h.rt.state(), EngineState::Armed);
    }

    #[test]
    fn swapped_buttons_block_mouse_configurations() {
        let mut h = Harness::new(rfc_config());
        h.p.swapped = true;
        h.enable();
        assert_eq!(
            h.rt.snapshot().fault.unwrap().kind,
            FaultKind::SwappedButtons
        );
        assert!(h.p.sent.is_empty());

        let mut keyboard_only = Config::default();
        keyboard_only.actions[0].input = key("keyboard.space");
        let mut h = Harness::new(keyboard_only);
        h.p.swapped = true;
        h.enable();
        assert_eq!(h.rt.state(), EngineState::Armed);
    }

    #[test]
    fn continuous_target_held_suspends_only_that_action() {
        let mut h = Harness::new(rfc_config());
        let space = key("keyboard.space");
        h.enable();
        let start = h.p.now;
        h.edge(Input::RIGHT_MOUSE, true);
        assert_eq!(h.status(1), ActionStatus::AwaitRelease);
        h.run_until(start + SECOND - 1);
        assert_eq!(h.p.count(Input::RIGHT_MOUSE), 1);
        assert_eq!(h.p.count(space), 5, "others continue");

        let release = h.p.now;
        h.edge(Input::RIGHT_MOUSE, false);
        assert_eq!(h.status(1), ActionStatus::Repeating);
        assert_eq!(h.p.count(Input::RIGHT_MOUSE), 1, "no immediate catch-up");
        h.run_until(release + SECOND / 10);
        assert_eq!(
            h.p.count(Input::RIGHT_MOUSE),
            2,
            "new phase, one period later"
        );
    }

    #[test]
    fn mask_tracks_config_and_emergency_is_published() {
        let h = Harness::new(rfc_config());
        for token in ["mouse.left", "mouse.right", "keyboard.space", "keyboard.f8"] {
            assert!(h.p.mask.contains(key(token).vk()), "{token}");
        }
        assert!(!h.p.mask.contains(key("keyboard.a").vk()));
        assert_eq!(h.p.emergency, Some(key("keyboard.f12")));
    }
}
