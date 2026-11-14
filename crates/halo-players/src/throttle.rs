//! 轮询节流（对照原版 `players/desktop.py::PollThrottle`）。
//!
//! 存在的理由（原版 docstring）：某些适配器读一次很贵（UIA 遍历、HTTP、共享内存），
//! 但播放时钟必须继续走。所以 `due()` 决定「这次要不要真读」，`current()` 让调用方
//! 在两次真读之间复用上一份样本并自己外推位置。

use std::sync::Arc;

use parking_lot::Mutex;

/// 可注入的单调时钟，单位秒（与 `std::time::Instant` 无关，便于单测直接推到未来）。
pub type ClockFn = Arc<dyn Fn() -> f64 + Send + Sync>;

/// 真实单调时钟。
pub fn monotonic_clock() -> ClockFn {
    let origin = std::time::Instant::now();
    Arc::new(move || origin.elapsed().as_secs_f64())
}

/// 节流间隔下限 0.1 s（原版 `max(0.1, interval)`）。
pub const MIN_INTERVAL_SECONDS: f64 = 0.1;

struct State<T> {
    snapshot: Option<T>,
    captured_at: f64,
    force_due: bool,
}

/// 带节流与「上一份样本」缓存的轮询器。
pub struct PollThrottle<T> {
    interval: f64,
    clock: ClockFn,
    state: Mutex<State<T>>,
}

impl<T: Clone> PollThrottle<T> {
    pub fn new(interval: f64, clock: ClockFn) -> Self {
        Self {
            interval: normalize_interval(interval),
            clock,
            state: Mutex::new(State {
                snapshot: None,
                captured_at: 0.0,
                force_due: false,
            }),
        }
    }

    /// 现在该不该真读一次。
    pub fn due(&self) -> bool {
        let state = self.state.lock();
        if state.snapshot.is_none() || state.force_due {
            return true;
        }
        (self.clock)() - state.captured_at >= self.interval
    }

    /// 记下一次成功采样，并把时钟推到「现在」。
    pub fn store(&self, snapshot: T) {
        let now = (self.clock)();
        let mut state = self.state.lock();
        state.snapshot = Some(snapshot);
        state.captured_at = now;
        state.force_due = false;
    }

    /// 上一份样本（可能还没有）。
    pub fn current(&self) -> Option<T> {
        self.state.lock().snapshot.clone()
    }

    /// 下一次 `due()` 必须为真（失败重试、换播放器、从暂停恢复时用）。
    pub fn invalidate(&self) {
        let mut state = self.state.lock();
        state.force_due = true;
    }

    /// 丢掉缓存样本（适配器关闭时用）。
    pub fn clear(&self) {
        let mut state = self.state.lock();
        state.snapshot = None;
        state.force_due = true;
    }

    pub fn interval(&self) -> f64 {
        self.interval
    }
}

fn normalize_interval(interval: f64) -> f64 {
    if !interval.is_finite() || interval < MIN_INTERVAL_SECONDS {
        MIN_INTERVAL_SECONDS
    } else {
        interval
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// 可手动推进的假时钟（毫秒精度存 u64，避免浮点累积误差）。
    fn fake_clock() -> (ClockFn, Arc<AtomicU64>) {
        let millis = Arc::new(AtomicU64::new(0));
        let handle = Arc::clone(&millis);
        let clock: ClockFn = Arc::new(move || handle.load(Ordering::SeqCst) as f64 / 1000.0);
        (clock, millis)
    }

    fn advance(millis: &Arc<AtomicU64>, by_ms: u64) {
        millis.fetch_add(by_ms, Ordering::SeqCst);
    }

    #[test]
    fn first_call_is_always_due() {
        let (clock, _) = fake_clock();
        let throttle = PollThrottle::<u8>::new(0.2, clock);
        assert!(throttle.due());
        assert_eq!(throttle.current(), None);
    }

    #[test]
    fn stays_not_due_until_interval_elapses() {
        let (clock, millis) = fake_clock();
        let throttle = PollThrottle::<u8>::new(0.2, clock);
        throttle.store(7);
        assert!(!throttle.due());
        advance(&millis, 199);
        assert!(!throttle.due());
        advance(&millis, 1);
        assert!(throttle.due());
    }

    #[test]
    fn interval_below_floor_is_clamped() {
        let (clock, _) = fake_clock();
        let throttle = PollThrottle::<u8>::new(0.0, clock);
        assert_eq!(throttle.interval(), MIN_INTERVAL_SECONDS);
    }

    #[test]
    fn nan_interval_falls_back_to_floor() {
        let (clock, _) = fake_clock();
        let throttle = PollThrottle::<u8>::new(f64::NAN, clock);
        assert_eq!(throttle.interval(), MIN_INTERVAL_SECONDS);
    }

    #[test]
    fn invalidate_forces_next_read_without_dropping_sample() {
        let (clock, _) = fake_clock();
        let throttle = PollThrottle::<u8>::new(10.0, clock);
        throttle.store(3);
        assert!(!throttle.due());
        throttle.invalidate();
        assert!(throttle.due());
        assert_eq!(throttle.current(), Some(3));
        throttle.store(4);
        assert!(!throttle.due());
        assert_eq!(throttle.current(), Some(4));
    }

    #[test]
    fn clear_drops_sample_and_forces_read() {
        let (clock, _) = fake_clock();
        let throttle = PollThrottle::<u8>::new(10.0, clock);
        throttle.store(5);
        throttle.clear();
        assert!(throttle.due());
        assert_eq!(throttle.current(), None);
    }
}
