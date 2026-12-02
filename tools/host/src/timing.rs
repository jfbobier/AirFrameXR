//! Precise waits for the clock thread and the pipeline's wake-ups (and the threads' priority): a high-resolution waitable timer for the bulk of the wait, then a short spin for the
//! last stretch. Windows' own timer slack decides the spin margin (the timer wakes up to ~0.5 ms late at worst); the old sleep-then-spin spun
//! 1-1.5 ms per tick, a large share of a core at 100 Hz. `AIRFRAMEXR_SPIN_US` overrides the margin (default 600).
use std::time::{Duration, Instant};

#[cfg(windows)]
mod sys {
    use std::ffi::c_void;
    extern "system" {
        pub fn CreateWaitableTimerExW(attrs: *mut c_void, name: *const u16, flags: u32, access: u32) -> *mut c_void;
        pub fn SetWaitableTimer(timer: *mut c_void, due: *const i64, period: i32, cb: *mut c_void, arg: *mut c_void, resume: i32) -> i32;
        pub fn WaitForSingleObject(h: *mut c_void, ms: u32) -> u32;
    }
    pub const HIGH_RESOLUTION: u32 = 0x2;
    pub const TIMER_ALL_ACCESS: u32 = 0x1F0003;
}

fn spin_margin() -> Duration {
    static M: std::sync::OnceLock<Duration> = std::sync::OnceLock::new();
    *M.get_or_init(|| Duration::from_micros(std::env::var("AIRFRAMEXR_SPIN_US").ok().and_then(|v| v.parse().ok()).unwrap_or(600)))
}

/// The calling thread's high-resolution waitable timer (created on first use); None when the OS has none (before Windows 10 1803).
#[cfg(windows)]
fn thread_timer() -> Option<*mut std::ffi::c_void> {
    use std::cell::Cell;
    thread_local! { static TIMER: Cell<usize> = Cell::new(0); }
    TIMER.with(|c| {
        if c.get() == 0 {
            let h = unsafe { sys::CreateWaitableTimerExW(std::ptr::null_mut(), std::ptr::null(), sys::HIGH_RESOLUTION, sys::TIMER_ALL_ACCESS) };
            c.set(h as usize); // stays 0 when the OS has no high-resolution timers
        }
        let h = c.get() as *mut std::ffi::c_void;
        (!h.is_null()).then_some(h)
    })
}

#[cfg(windows)]
fn timer_wait(d: Duration) -> bool {
    let Some(h) = thread_timer() else { return false };
    let due = -((d.as_nanos() / 100) as i64).max(1); // relative, 100 ns units
    unsafe { sys::SetWaitableTimer(h, &due, 0, std::ptr::null_mut(), std::ptr::null_mut(), 0) != 0 && sys::WaitForSingleObject(h, 1000) == 0 }
}

#[cfg(not(windows))]
fn timer_wait(d: Duration) -> bool {
    std::thread::sleep(d);
    true
}

/// The wait of the packet pacing (lab switch AIRFRAMEXR_PACKET_PACE_MS; installed in ALVR's video send thread, which has no precise wait of
/// its own): until `t` by the high-resolution timer alone when the wait is long enough for it (it wakes up to ~0.5 ms late at worst: packets
/// need no better, and the thread burns no CPU), a spin only for a wait under 300 us (half the spin margin).
pub fn pace_until(t: Instant) {
    let left = t.saturating_duration_since(Instant::now());
    if left >= Duration::from_micros(300) {
        if !timer_wait(left) {
            std::thread::sleep(left); // no high-resolution timer
        }
        return;
    }
    while Instant::now() < t {
        std::hint::spin_loop();
    }
}

/// The packet pacing window in ms from AIRFRAMEXR_PACKET_PACE_MS: 0 (off) when unset, not a number or not above 0; 4 at most.
pub fn packet_pace_ms(v: Option<&str>) -> f64 {
    match v.and_then(|v| v.trim().parse::<f64>().ok()) {
        Some(ms) if ms.is_finite() && ms > 0.0 => ms.min(4.0),
        _ => 0.0,
    }
}

/// Waits until `t`: the timer for all but the last `spin_margin`, a spin for the rest; gives up early when `stop` says so (checked once after
/// the timer wait and every spin round). Returns at once when `t` has passed.
pub fn sleep_until_or(t: Instant, stop: &std::sync::atomic::AtomicBool) {
    let margin = spin_margin();
    let left = t.saturating_duration_since(Instant::now());
    if left > margin + Duration::from_micros(100) && !timer_wait(left - margin) {
        std::thread::sleep(left - margin - Duration::from_micros(400));
    }
    while Instant::now() < t && !stop.load(std::sync::atomic::Ordering::Relaxed) {
        std::hint::spin_loop();
    }
}

/// A wake-up with a precise time bound, for one waiting thread (the encoder thread's two frame-generation waits, pipeline.rs): the waiter
/// sleeps until `notify` or the deadline instead of polling in 200-250 us slices (the sample wait spun a core for its whole 3 ms). On Windows
/// an auto-reset event and the thread's high-resolution timer (a condition variable's timeout follows the system timer: up to 15.6 ms late in
/// a process that did not raise it); the last `spin_margin` before the deadline is spun, polling, as `sleep_until_or` does, so the bound is exact.
/// `notify` costs one atomic read while nobody waits.
pub struct Waker {
    waiting: std::sync::atomic::AtomicBool,
    #[cfg(windows)]
    event: usize,
    #[cfg(not(windows))]
    signal: (std::sync::Mutex<bool>, std::sync::Condvar),
}

#[cfg(windows)]
mod waker_sys {
    use std::ffi::c_void;
    extern "system" {
        pub fn CreateEventW(attrs: *mut c_void, manual_reset: i32, initial: i32, name: *const u16) -> *mut c_void;
        pub fn SetEvent(h: *mut c_void) -> i32;
        pub fn CloseHandle(h: *mut c_void) -> i32;
        pub fn WaitForMultipleObjects(n: u32, handles: *const *mut c_void, wait_all: i32, ms: u32) -> u32;
    }
}

impl Default for Waker {
    fn default() -> Self {
        Waker {
            waiting: std::sync::atomic::AtomicBool::new(false),
            #[cfg(windows)]
            event: unsafe { waker_sys::CreateEventW(std::ptr::null_mut(), 0, 0, std::ptr::null()) } as usize,
            #[cfg(not(windows))]
            signal: Default::default(),
        }
    }
}

#[cfg(windows)]
impl Drop for Waker {
    fn drop(&mut self) {
        if self.event != 0 {
            unsafe { waker_sys::CloseHandle(self.event as *mut std::ffi::c_void) };
        }
    }
}

impl Waker {
    /// Wakes the waiter, if there is one. Call it after the change the waiter polls for is visible to `poll`.
    pub fn notify(&self) {
        if !self.waiting.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        #[cfg(windows)]
        unsafe {
            waker_sys::SetEvent(self.event as *mut std::ffi::c_void);
        }
        #[cfg(not(windows))]
        {
            *self.signal.0.lock().unwrap() = true;
            self.signal.1.notify_one();
        }
    }

    /// Returns what `poll` yields, called now and again after every `notify`, or None at `deadline` (after one last poll). A change made
    /// before this call or between two polls is never missed: `waiting` is set before the first poll (the notifier reads it after its
    /// change) and the signal stays set until it is waited on.
    pub fn wait_until<T>(&self, deadline: Instant, mut poll: impl FnMut() -> Option<T>) -> Option<T> {
        use std::sync::atomic::Ordering::SeqCst;
        self.waiting.store(true, SeqCst);
        let r = loop {
            if let Some(v) = poll() {
                break Some(v);
            }
            if !self.wait_signal(deadline) {
                break poll();
            }
        };
        self.waiting.store(false, SeqCst);
        r
    }

    /// Waits for the signal: true when it came, false at the deadline.
    #[cfg(windows)]
    fn wait_signal(&self, deadline: Instant) -> bool {
        use std::ffi::c_void;
        let event = self.event as *mut c_void;
        let signaled = |ms: u32| unsafe { sys::WaitForSingleObject(event, ms) } == 0;
        if event.is_null() {
            // no event object (never seen): the old polling
            std::thread::sleep(Duration::from_micros(200).min(deadline.saturating_duration_since(Instant::now())));
            return Instant::now() < deadline;
        }
        let margin = spin_margin();
        let left = deadline.saturating_duration_since(Instant::now());
        if left > margin + Duration::from_micros(100) {
            // the event or the thread's high-resolution timer, whichever comes first
            match thread_timer() {
                Some(timer) => {
                    let due = -(((left - margin).as_nanos() / 100) as i64).max(1); // relative, 100 ns units
                    let handles = [event, timer];
                    let r = unsafe {
                        if sys::SetWaitableTimer(timer, &due, 0, std::ptr::null_mut(), std::ptr::null_mut(), 0) == 0 {
                            1
                        } else {
                            waker_sys::WaitForMultipleObjects(2, handles.as_ptr(), 0, 1000)
                        }
                    };
                    if r == 0 {
                        return true;
                    }
                }
                None => {
                    // no high-resolution timer (before Windows 10 1803): the event with a millisecond timeout
                    if signaled(((left - margin).as_millis() as u32).max(1)) {
                        return true;
                    }
                }
            }
        }
        while Instant::now() < deadline {
            if signaled(0) {
                return true;
            }
            std::hint::spin_loop();
        }
        false
    }

    #[cfg(not(windows))]
    fn wait_signal(&self, deadline: Instant) -> bool {
        let mut set = self.signal.0.lock().unwrap();
        loop {
            if std::mem::take(&mut *set) {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            set = self.signal.1.wait_timeout(set, left).unwrap().0;
        }
    }
}

#[cfg(windows)]
extern "system" {
    fn GetCurrentThread() -> *mut std::ffi::c_void;
    fn SetThreadPriority(thread: *mut std::ffi::c_void, priority: i32) -> i32;
}

/// Sets the calling thread's priority (Windows' THREAD_PRIORITY_* values; nothing on another system).
pub fn set_thread_priority(_p: i32) {
    #[cfg(windows)]
    unsafe {
        SetThreadPriority(GetCurrentThread(), _p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{atomic::{AtomicBool, Ordering}, Arc};

    #[test]
    fn a_waker_wakes_on_notify_well_before_its_deadline() {
        let (w, ready) = (Arc::new(Waker::default()), Arc::new(AtomicBool::new(false)));
        let (w2, r2) = (Arc::clone(&w), Arc::clone(&ready));
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            r2.store(true, Ordering::SeqCst);
            w2.notify();
        });
        let t0 = Instant::now();
        let got = w.wait_until(t0 + Duration::from_secs(5), || ready.load(Ordering::SeqCst).then_some(7));
        t.join().unwrap();
        assert_eq!(got, Some(7));
        assert!(t0.elapsed() >= Duration::from_millis(25) && t0.elapsed() < Duration::from_secs(2), "{:?}", t0.elapsed());
    }

    #[test]
    fn a_waker_gives_up_at_its_deadline_and_not_before() {
        let w = Waker::default();
        let t0 = Instant::now();
        let mut polls = 0;
        let got: Option<()> = w.wait_until(t0 + Duration::from_millis(3), || { polls += 1; None });
        assert!(got.is_none());
        // the bound of the frame-generation sample wait: not before 3 ms, and not a system timer tick (15.6 ms) after it
        assert!(t0.elapsed() >= Duration::from_millis(3) && t0.elapsed() < Duration::from_millis(15), "{:?}", t0.elapsed());
        assert!(polls >= 2, "polled before the wait and at the deadline");
        // what is already there is returned without waiting, and a notify with nobody waiting leaves nothing behind
        w.notify();
        assert_eq!(w.wait_until(Instant::now() + Duration::from_secs(5), || Some(1)), Some(1));
        let t1 = Instant::now();
        assert!(w.wait_until(t1 + Duration::from_millis(2), || None::<()>).is_none() && t1.elapsed() >= Duration::from_millis(2));
    }

    #[test]
    fn the_packet_pacing_window_is_off_unless_asked_and_four_milliseconds_at_most() {
        assert_eq!((packet_pace_ms(None), packet_pace_ms(Some("0")), packet_pace_ms(Some("")), packet_pace_ms(Some("on")), packet_pace_ms(Some("-1")), packet_pace_ms(Some("NaN"))), (0.0, 0.0, 0.0, 0.0, 0.0, 0.0));
        assert_eq!((packet_pace_ms(Some("2")), packet_pace_ms(Some(" 0.5 ")), packet_pace_ms(Some("4")), packet_pace_ms(Some("25"))), (2.0, 0.5, 4.0, 4.0));
        // the wait reaches its time, by the timer (2 ms) and by the spin (0.1 ms), and a time already past does not wait
        for us in [2000u64, 100] {
            let t = Instant::now() + Duration::from_micros(us);
            pace_until(t);
            assert!(Instant::now() >= t - Duration::from_micros(50) && t.elapsed() < Duration::from_millis(20), "{us} us: {:?}", t.elapsed());
        }
        let t0 = Instant::now();
        pace_until(t0);
        assert!(t0.elapsed() < Duration::from_millis(5));
    }

    #[test]
    fn a_change_made_before_the_wait_is_seen_without_a_notify() {
        // the notifier found nobody waiting (it ran first): the waiter's first poll sees the change
        let w = Waker::default();
        let ready = AtomicBool::new(true);
        w.notify();
        let t0 = Instant::now();
        assert_eq!(w.wait_until(t0 + Duration::from_secs(5), || ready.load(Ordering::SeqCst).then_some(())), Some(()));
        assert!(t0.elapsed() < Duration::from_secs(1));
    }
}
