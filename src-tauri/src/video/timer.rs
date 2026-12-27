//! A timer that is right to about a millisecond. Tokio's (like most on Windows) can be 15 ms late,
//! and a picture leaves in several timed steps, so that would add up to a visible delay. Raising
//! the whole system's timer rate isn't dependable for an app that sits in the tray.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::Notify;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::{
    CreateWaitableTimerExW, SetWaitableTimer, WaitForSingleObject,
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, INFINITE, TIMER_ALL_ACCESS,
};

struct Shared {
    timer: HANDLE,
    fired: Notify,
    stopped: AtomicBool,
}

// A timer handle may be used from any thread.
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}

impl Shared {
    fn arm(&self, at: Instant) {
        // Negative means "from now", in units of 100 ns; 0 would be a date.
        let from_now = at.saturating_duration_since(Instant::now()).as_nanos() / 100;
        let due = -(from_now.clamp(1, i64::MAX as u128) as i64);
        unsafe {
            let _ = SetWaitableTimer(self.timer, &due, 0, None, None, false);
        }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.timer);
        }
    }
}

pub struct PreciseTimer(Arc<Shared>);

impl PreciseTimer {
    pub fn new() -> std::io::Result<Self> {
        let timer = unsafe {
            CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0)?
        };
        let shared = Arc::new(Shared { timer, fired: Notify::new(), stopped: AtomicBool::new(false) });
        let waiter = Arc::clone(&shared);
        std::thread::Builder::new().name("video-timer".into()).spawn(move || {
            while unsafe { WaitForSingleObject(waiter.timer, INFINITE) }.0 == 0 {
                if waiter.stopped.load(Ordering::SeqCst) {
                    break;
                }
                waiter.fired.notify_one();
            }
        })?;
        Ok(Self(shared))
    }

    /// Wait until `at`. It may return early now and then, when an earlier wait was given up.
    pub async fn wait_until(&self, at: Instant) {
        self.0.arm(at);
        self.0.fired.notified().await;
    }
}

impl Drop for PreciseTimer {
    fn drop(&mut self) {
        self.0.stopped.store(true, Ordering::SeqCst);
        self.0.arm(Instant::now()); // wakes the thread so it can end
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn short_waits_are_short() {
        let timer = PreciseTimer::new().unwrap();
        let started = Instant::now();
        for _ in 0..50 {
            timer.wait_until(Instant::now() + Duration::from_millis(1)).await;
        }
        let average = started.elapsed() / 50;
        // Ordinary timers average 15 ms here; leave room for a busy machine.
        assert!(average >= Duration::from_millis(1) && average < Duration::from_millis(10), "{average:?}");
    }

    #[tokio::test]
    async fn an_abandoned_wait_does_not_hold_up_the_next() {
        let timer = PreciseTimer::new().unwrap();
        let far = Instant::now() + Duration::from_secs(60);
        tokio::select! {
            () = timer.wait_until(far) => panic!("too early"),
            () = tokio::time::sleep(Duration::from_millis(5)) => {}
        }
        let started = Instant::now();
        timer.wait_until(started + Duration::from_millis(3)).await;
        assert!(started.elapsed() < Duration::from_millis(500));
    }
}
