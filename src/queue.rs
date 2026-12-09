use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

pub const RING_CAPACITY: usize = 256;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RawEvent {
    pub seq: u64,
    pub vk: u8,
    pub down: bool,
    pub point: Option<(i32, i32)>,
}

struct Slot {
    seq: AtomicU64,
    point: AtomicU64,
    meta: AtomicU32,
}

const META_DOWN: u32 = 1 << 8;
const META_POINT: u32 = 1 << 9;

pub struct EventRing {
    slots: Box<[Slot]>,
    head: AtomicUsize,
    tail: AtomicUsize,
}

impl EventRing {
    pub fn new() -> Self {
        let slots = (0..RING_CAPACITY)
            .map(|_| Slot {
                seq: AtomicU64::new(0),
                point: AtomicU64::new(0),
                meta: AtomicU32::new(0),
            })
            .collect();
        Self {
            slots,
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }

    pub fn push(&self, event: RawEvent) -> bool {
        let tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        if tail.wrapping_sub(head) >= self.slots.len() {
            return false;
        }

        let slot = &self.slots[tail % self.slots.len()];
        let (x, y) = event.point.unwrap_or((0, 0));
        let mut meta = u32::from(event.vk);
        if event.down {
            meta |= META_DOWN;
        }
        if event.point.is_some() {
            meta |= META_POINT;
        }
        slot.seq.store(event.seq, Ordering::Relaxed);
        slot.point.store(
            (u64::from(x as u32) << 32) | u64::from(y as u32),
            Ordering::Relaxed,
        );
        slot.meta.store(meta, Ordering::Relaxed);
        self.tail.store(tail.wrapping_add(1), Ordering::Release);
        true
    }

    pub fn pop(&self) -> Option<RawEvent> {
        let head = self.head.load(Ordering::Relaxed);
        let tail = self.tail.load(Ordering::Acquire);
        if head == tail {
            return None;
        }

        let slot = &self.slots[head % self.slots.len()];
        let seq = slot.seq.load(Ordering::Relaxed);
        let point = slot.point.load(Ordering::Relaxed);
        let meta = slot.meta.load(Ordering::Relaxed);
        self.head.store(head.wrapping_add(1), Ordering::Release);

        Some(RawEvent {
            seq,
            vk: (meta & 0xFF) as u8,
            down: meta & META_DOWN != 0,
            point: (meta & META_POINT != 0)
                .then_some(((point >> 32) as u32 as i32, point as u32 as i32)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};
    use std::thread;

    fn event(seq: u64) -> RawEvent {
        RawEvent {
            seq,
            vk: (seq % 251) as u8,
            down: seq.is_multiple_of(2),
            point: seq
                .is_multiple_of(3)
                .then_some((-(seq as i32), i32::MAX - seq as i32)),
        }
    }

    #[test]
    fn preserves_fields_and_order() {
        let ring = EventRing::new();
        for seq in 1..=10 {
            assert!(ring.push(event(seq)));
        }
        for seq in 1..=10 {
            assert_eq!(ring.pop(), Some(event(seq)));
        }
        assert_eq!(ring.pop(), None);
    }

    #[test]
    fn full_ring_rejects_without_overwriting() {
        let ring = EventRing::new();
        for seq in 0..RING_CAPACITY as u64 {
            assert!(ring.push(event(seq)));
        }
        assert!(!ring.push(event(999)));
        assert_eq!(ring.pop(), Some(event(0)));
        assert!(ring.push(event(1_000)));
        for seq in 1..RING_CAPACITY as u64 {
            assert_eq!(ring.pop(), Some(event(seq)));
        }
        assert_eq!(ring.pop(), Some(event(1_000)));
        assert_eq!(ring.pop(), None);
    }

    #[test]
    fn concurrent_producer_and_consumer_lose_nothing() {
        const TOTAL: u64 = 200_000;
        let ring = Arc::new(EventRing::new());
        let start = Arc::new(Barrier::new(2));

        let producer = {
            let ring = Arc::clone(&ring);
            let start = Arc::clone(&start);
            thread::spawn(move || {
                start.wait();
                let mut rejected = 0_u64;
                let mut seq = 1;
                while seq <= TOTAL {
                    if ring.push(event(seq)) {
                        seq += 1;
                    } else {
                        rejected += 1;
                        thread::yield_now();
                    }
                }
                rejected
            })
        };

        start.wait();
        let mut expected = 1;
        while expected <= TOTAL {
            if let Some(received) = ring.pop() {
                assert_eq!(received, event(expected));
                expected += 1;
            } else {
                thread::yield_now();
            }
        }
        producer.join().unwrap();
        assert_eq!(ring.pop(), None);
    }
}
