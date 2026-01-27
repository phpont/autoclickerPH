use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use enigo::{Button, Coordinate, Direction, Enigo, Mouse, Settings};
use parking_lot::Mutex;

use crate::error::{ClickerError, Result};
use crate::input;

pub struct Clicker {
    running: Arc<AtomicBool>,
    cps: Arc<AtomicU32>,
    thread_handle: Option<JoinHandle<()>>,
    enigo: Arc<Mutex<Enigo>>,
}

impl Clicker {
    pub fn new() -> Result<Self> {
        let enigo = Enigo::new(&Settings::default())
            .map_err(|e| ClickerError::EnigoInit(e.to_string()))?;

        Ok(Self {
            running: Arc::new(AtomicBool::new(false)),
            cps: Arc::new(AtomicU32::new(10)),
            thread_handle: None,
            enigo: Arc::new(Mutex::new(enigo)),
        })
    }

    pub fn set_cps(&self, cps: u32) {
        self.cps.store(cps.clamp(1, 100), Ordering::Relaxed);
    }

    #[cfg(test)]
    pub fn get_cps(&self) -> u32 {
        self.cps.load(Ordering::Relaxed)
    }

    pub fn start(&mut self) {
        if self.running.load(Ordering::SeqCst) {
            return;
        }

        self.running.store(true, Ordering::SeqCst);

        let running = self.running.clone();
        let cps = self.cps.clone();
        let enigo = self.enigo.clone();

        self.thread_handle = Some(thread::spawn(move || {
            while running.load(Ordering::SeqCst) {
                let current_cps = cps.load(Ordering::Relaxed);
                let interval = Duration::from_secs_f64(1.0 / current_cps as f64);
                let start = Instant::now();

                if input::is_left_held() {
                    let mut e = enigo.lock();
                    // move by 0,0 to ensure we're clicking at current position
                    let _ = e.move_mouse(0, 0, Coordinate::Rel);
                    let _ = e.button(Button::Left, Direction::Click);
                }

                let elapsed = start.elapsed();
                if elapsed < interval {
                    thread::sleep(interval - elapsed);
                }
            }
        }));
    }

    pub fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(handle) = self.thread_handle.take() {
            let _ = handle.join();
        }
    }

}

impl Drop for Clicker {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cps_clamping() {
        let clicker = Clicker::new().unwrap();

        clicker.set_cps(0);
        assert_eq!(clicker.get_cps(), 1);

        clicker.set_cps(150);
        assert_eq!(clicker.get_cps(), 100);

        clicker.set_cps(50);
        assert_eq!(clicker.get_cps(), 50);
    }

    #[test]
    fn test_interval_calculation() {
        for cps in [1, 10, 50, 100] {
            let interval = Duration::from_secs_f64(1.0 / cps as f64);
            let expected_ms = 1000.0 / cps as f64;
            let actual_ms = interval.as_secs_f64() * 1000.0;
            assert!((actual_ms - expected_ms).abs() < 0.001);
        }
    }
}
