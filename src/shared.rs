use std::collections::VecDeque;
use std::ptr::null;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, HWND};
use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::queue::{EventRing, RawEvent};
use crate::runtime::{Command, KeyMask, Request, Snapshot};

pub const WM_APP_STATE_CHANGED: u32 = WM_APP + 1;
const COMMAND_CAPACITY: usize = 64;
const NO_HOOK_FAILURE: u64 = u64::MAX;

struct Event(usize);

impl Event {
    fn new() -> Result<Self, u32> {
        let handle = unsafe { CreateEventW(null(), 0, 0, null()) };
        if handle.is_null() {
            Err(unsafe { GetLastError() })
        } else {
            Ok(Self(handle as usize))
        }
    }

    fn handle(&self) -> HANDLE {
        self.0 as HANDLE
    }

    fn set(&self) -> bool {
        unsafe { SetEvent(self.handle()) != 0 }
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.handle());
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PushError {
    Full,
    Signal,
}

pub struct Shared {
    control: Event,
    input: Event,
    shutdown: Event,
    seq: AtomicU64,
    stop_seq: AtomicU64,
    pub ring: EventRing,
    overflow: AtomicBool,
    wake_failed: AtomicBool,
    hook_failure: AtomicU64,
    mask: [AtomicU64; 4],
    emergency_vk: AtomicU32,
    commands: Mutex<VecDeque<Request>>,
    snapshot: Mutex<Snapshot>,
    ui_hwnd: AtomicUsize,
    ui_thread_id: AtomicU32,
    ui_notify_posted: AtomicBool,
    pub hook_thread_id: AtomicU32,
}

impl Shared {
    pub fn new() -> Result<Self, u32> {
        Ok(Self {
            control: Event::new()?,
            input: Event::new()?,
            shutdown: Event::new()?,
            seq: AtomicU64::new(0),
            stop_seq: AtomicU64::new(0),
            ring: EventRing::new(),
            overflow: AtomicBool::new(false),
            wake_failed: AtomicBool::new(false),
            hook_failure: AtomicU64::new(NO_HOOK_FAILURE),
            mask: Default::default(),
            emergency_vk: AtomicU32::new(0),
            commands: Mutex::new(VecDeque::with_capacity(COMMAND_CAPACITY)),
            snapshot: Mutex::new(Snapshot::default()),
            ui_hwnd: AtomicUsize::new(0),
            ui_thread_id: AtomicU32::new(0),
            ui_notify_posted: AtomicBool::new(false),
            hook_thread_id: AtomicU32::new(0),
        })
    }

    pub fn wait_handles(&self) -> [HANDLE; 3] {
        [
            self.shutdown.handle(),
            self.control.handle(),
            self.input.handle(),
        ]
    }

    pub fn next_seq(&self) -> u64 {
        self.seq.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn current_seq(&self) -> u64 {
        self.seq.load(Ordering::Acquire)
    }

    pub fn stop_seq(&self) -> u64 {
        self.stop_seq.load(Ordering::Acquire)
    }

    pub fn request_stop(&self) -> bool {
        let seq = self.next_seq();
        self.stop_seq.fetch_max(seq, Ordering::AcqRel);
        self.control.set()
    }

    pub fn signal_shutdown(&self) -> bool {
        self.shutdown.set()
    }

    pub fn push_command(&self, command: Command) -> Result<(), PushError> {
        {
            let mut queue = lock(&self.commands);
            if queue.len() >= COMMAND_CAPACITY {
                return Err(PushError::Full);
            }
            let seq = self.next_seq();
            queue.push_back(Request { seq, command });
        }
        if self.control.set() {
            Ok(())
        } else {
            Err(PushError::Signal)
        }
    }

    pub fn drain_commands(&self, out: &mut Vec<Request>) {
        out.extend(lock(&self.commands).drain(..));
    }

    pub fn on_physical(&self, vk: u8, down: bool, point: Option<(i32, i32)>) {
        if down && u32::from(vk) == self.emergency_vk.load(Ordering::Acquire) {
            self.request_stop();
        }
        if !self.mask_contains(vk) {
            return;
        }
        let seq = self.next_seq();
        if !self.ring.push(RawEvent {
            seq,
            vk,
            down,
            point,
        }) {
            self.overflow.store(true, Ordering::Release);
            self.request_stop();
            return;
        }
        if !self.input.set() {
            self.wake_failed.store(true, Ordering::Release);
            self.request_stop();
        }
    }

    pub fn set_mask(&self, mask: &KeyMask, emergency_vk: u8) {
        for (slot, word) in self.mask.iter().zip(mask.words()) {
            slot.store(word, Ordering::Release);
        }
        self.emergency_vk
            .store(u32::from(emergency_vk), Ordering::Release);
    }

    fn mask_contains(&self, vk: u8) -> bool {
        self.mask[usize::from(vk >> 6)].load(Ordering::Acquire) & (1 << (vk & 63)) != 0
    }

    pub fn take_overflow(&self) -> bool {
        self.overflow.swap(false, Ordering::AcqRel)
    }

    pub fn wake_failed(&self) -> bool {
        self.wake_failed.load(Ordering::Acquire)
    }

    pub fn set_hook_failure(&self, error: u32) {
        self.hook_failure.store(u64::from(error), Ordering::Release);
        self.request_stop();
    }

    pub fn hook_failure(&self) -> Option<u32> {
        match self.hook_failure.load(Ordering::Acquire) {
            NO_HOOK_FAILURE => None,
            error => Some(error as u32),
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        *lock(&self.snapshot)
    }

    pub fn publish_snapshot(&self, snapshot: Snapshot) -> bool {
        *lock(&self.snapshot) = snapshot;
        self.notify_ui()
    }

    pub fn set_ui_window(&self, hwnd: HWND) {
        self.ui_hwnd.store(hwnd as usize, Ordering::Release);
        if !hwnd.is_null() {
            self.ui_notify_posted.store(false, Ordering::Release);
            self.notify_ui();
        }
    }

    pub fn set_ui_thread(&self, thread_id: u32) {
        self.ui_thread_id.store(thread_id, Ordering::Release);
    }

    pub fn ui_thread(&self) -> u32 {
        self.ui_thread_id.load(Ordering::Acquire)
    }

    pub fn acknowledge_ui_notification(&self) {
        self.ui_notify_posted.store(false, Ordering::Release);
    }

    fn notify_ui(&self) -> bool {
        let hwnd = self.ui_hwnd.load(Ordering::Acquire);
        if hwnd == 0 || self.ui_notify_posted.swap(true, Ordering::AcqRel) {
            return true;
        }
        let posted = unsafe { PostMessageW(hwnd as HWND, WM_APP_STATE_CHANGED, 0, 0) != 0 };
        if !posted {
            self.ui_notify_posted.store(false, Ordering::Release);
        }
        posted
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Input;

    fn shared_with_mask(vks: &[u8], emergency: u8) -> Shared {
        let shared = Shared::new().unwrap();
        let mut mask = KeyMask::default();
        for vk in vks {
            mask.insert(*vk);
        }
        shared.set_mask(&mask, emergency);
        shared
    }

    #[test]
    fn irrelevant_inputs_are_not_forwarded() {
        let shared = shared_with_mask(&[0x56], 0x7B);
        shared.on_physical(0x41, true, None);
        assert_eq!(shared.ring.pop(), None);
        shared.on_physical(0x56, true, None);
        let event = shared.ring.pop().unwrap();
        assert_eq!((event.vk, event.down), (0x56, true));
        assert_eq!(shared.stop_seq(), 0);
    }

    #[test]
    fn emergency_latches_stop_even_when_not_in_mask() {
        let shared = shared_with_mask(&[], Input::KEY_F12.vk());
        shared.on_physical(Input::KEY_F12.vk(), true, None);
        assert!(shared.stop_seq() > 0);
        assert_eq!(shared.ring.pop(), None);
        let before = shared.stop_seq();
        shared.on_physical(Input::KEY_F12.vk(), false, None);
        assert_eq!(shared.stop_seq(), before);
    }

    #[test]
    fn full_ring_sets_overflow_and_stop_newer_than_events() {
        let shared = shared_with_mask(&[0x20], 0x7B);
        for _ in 0..crate::queue::RING_CAPACITY {
            shared.on_physical(0x20, true, None);
        }
        assert!(!shared.take_overflow());
        assert_eq!(shared.stop_seq(), 0);
        shared.on_physical(0x20, false, None);
        assert!(shared.take_overflow());
        assert!(!shared.take_overflow());
        let mut last = 0;
        while let Some(event) = shared.ring.pop() {
            last = event.seq;
        }
        assert!(shared.stop_seq() > last);
    }

    #[test]
    fn command_queue_is_bounded_and_sequenced() {
        let shared = Shared::new().unwrap();
        for _ in 0..COMMAND_CAPACITY {
            shared.push_command(Command::Enable).unwrap();
        }
        assert_eq!(shared.push_command(Command::Enable), Err(PushError::Full));
        let mut drained = Vec::new();
        shared.drain_commands(&mut drained);
        assert_eq!(drained.len(), COMMAND_CAPACITY);
        assert!(drained.windows(2).all(|w| w[0].seq < w[1].seq));
        assert!(shared.request_stop());
        assert!(shared.stop_seq() > drained.last().unwrap().seq);
    }
}
