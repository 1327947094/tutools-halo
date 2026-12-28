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

/// 连续不可用时退避间隔的上限（秒）。
///
/// 播放器没开时每 0.2~0.75 s 做一次全量进程枚举 / HTTP 探测纯属空转，
/// 退避后最慢 5 s 探一次；用户打开播放器后最多晚约 5 s 被发现，
/// 控制命令走 `invalidate()` 可立即清零，不受退避影响。
pub const MAX_UNAVAILABLE_INTERVAL_SECONDS: f64 = 5.0;

struct State<T> {
    snapshot: Option<T>,
    captured_at: f64,
    force_due: bool,
    /// 连续 `store_unavailable` 的次数；成功采样 / invalidate / clear 清零。
    unavailable_streak: u32,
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
                unavailable_streak: 0,
            }),
        }
    }

    /// 现在该不该真读一次。
    pub fn due(&self) -> bool {
        let state = self.state.lock();
        if state.snapshot.is_none() || state.force_due {
            return true;
        }
        (self.clock)() - state.captured_at >= self.effective_interval(&state)
    }

    /// 当前实际生效的间隔：连续不可用时逐步拉长（见 `store_unavailable`）。
    fn effective_interval(&self, state: &State<T>) -> f64 {
        if state.unavailable_streak == 0 {
            return self.interval;
        }
        // 第 1 次不可用仍用原间隔（容忍瞬时失败），之后每次翻倍：
        // interval → 2× → 4× → …，封顶 MAX_UNAVAILABLE_INTERVAL_SECONDS，
        // 且永不短于配置间隔本身（间隔本就大于上限时不被退避「加速」）。
        let exponent = (state.unavailable_streak - 1).min(16) as i32;
        let backed_off = self.interval * 2f64.powi(exponent);
        backed_off
            .min(MAX_UNAVAILABLE_INTERVAL_SECONDS)
            .max(self.interval)
    }

    /// 记下一次成功采样，并把时钟推到「现在」；同时清零不可用退避。
    pub fn store(&self, snapshot: T) {
        let now = (self.clock)();
        let mut state = self.state.lock();
        state.snapshot = Some(snapshot);
        state.captured_at = now;
        state.force_due = false;
        state.unavailable_streak = 0;
    }

    /// 记下一次「播放器不可用」的采样，并累积退避。
    ///
    /// 与 `store` 的唯一差别是下一次 `due()` 的等待时长：连续不可用时
    /// 有效间隔翻倍增长、封顶 [`MAX_UNAVAILABLE_INTERVAL_SECONDS`]；
    /// 一旦恢复可用（`store`）或有人 `invalidate()`，立刻回到原间隔。
    pub fn store_unavailable(&self, snapshot: T) {
        let now = (self.clock)();
        let mut state = self.state.lock();
        state.snapshot = Some(snapshot);
        state.captured_at = now;
        state.force_due = false;
        state.unavailable_streak = state.unavailable_streak.saturating_add(1);
    }

    /// 上一份样本（可能还没有）。
    pub fn current(&self) -> Option<T> {
        self.state.lock().snapshot.clone()
    }

    /// 下一次 `due()` 必须为真（失败重试、换播放器、从暂停恢复时用）。
    ///
    /// 同时清零不可用退避：控制命令发出后不该还被退避拖住下一轮采样。
    pub fn invalidate(&self) {
        let mut state = self.state.lock();
        state.force_due = true;
        state.unavailable_streak = 0;
    }

    /// 丢掉缓存样本（适配器关闭时用）。
    pub fn clear(&self) {
        let mut state = self.state.lock();
        state.snapshot = None;
        state.force_due = true;
        state.unavailable_streak = 0;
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

    #[test]
    fn unavailable_backoff_doubles_until_the_cap() {
        let (clock, millis) = fake_clock();
        let throttle = PollThrottle::<u8>::new(0.5, clock);
        // 第 1 次不可用：仍是原间隔 0.5 s（容忍瞬时失败）。
        throttle.store_unavailable(0);
        advance(&millis, 499);
        assert!(!throttle.due());
        advance(&millis, 1);
        assert!(throttle.due());
        // 第 2 次：1 s；第 3 次：2 s；第 4 次：4 s。
        for wait_ms in [1_000, 2_000, 4_000] {
            throttle.store_unavailable(0);
            advance(&millis, wait_ms - 1);
            assert!(!throttle.due(), "退避 {wait_ms} ms 未到点不该 due");
            advance(&millis, 1);
            assert!(throttle.due(), "退避 {wait_ms} ms 到点应 due");
        }
        // 再往后封顶 5 s，不再翻倍。
        for _ in 0..3 {
            throttle.store_unavailable(0);
            advance(&millis, 4_999);
            assert!(!throttle.due());
            advance(&millis, 1);
            assert!(throttle.due());
        }
        // 退避期间样本仍可读（UI 要展示「未找到播放器」）。
        assert_eq!(throttle.current(), Some(0));
    }

    #[test]
    fn successful_store_resets_unavailable_backoff() {
        let (clock, millis) = fake_clock();
        let throttle = PollThrottle::<u8>::new(0.5, clock);
        for _ in 0..4 {
            throttle.store_unavailable(0);
            advance(&millis, 5_000);
            assert!(throttle.due());
        }
        // 恢复可用：立刻回到 0.5 s 原间隔。
        throttle.store(1);
        advance(&millis, 499);
        assert!(!throttle.due());
        advance(&millis, 1);
        assert!(throttle.due());
        // 恢复后再不可用，退避从头算（第 1 次仍是原间隔）。
        throttle.store_unavailable(0);
        advance(&millis, 500);
        assert!(throttle.due());
    }

    #[test]
    fn invalidate_clears_unavailable_backoff() {
        let (clock, millis) = fake_clock();
        let throttle = PollThrottle::<u8>::new(0.5, clock);
        for _ in 0..4 {
            throttle.store_unavailable(0);
            advance(&millis, 5_000);
        }
        throttle.store_unavailable(0);
        assert!(!throttle.due());
        // 控制命令路径：invalidate 后立即 due，且退避清零——
        // 下一次不可用只等原间隔，而不是继续封顶的 5 s。
        throttle.invalidate();
        assert!(throttle.due());
        throttle.store_unavailable(0);
        advance(&millis, 500);
        assert!(throttle.due());
    }

    #[test]
    fn backoff_never_shortens_a_long_configured_interval() {
        let (clock, millis) = fake_clock();
        // 配置间隔本就大于退避上限时，退避不能把它「加速」到 5 s。
        let throttle = PollThrottle::<u8>::new(10.0, clock);
        throttle.store_unavailable(0);
        throttle.store_unavailable(0);
        advance(&millis, 9_999);
        assert!(!throttle.due());
        advance(&millis, 1);
        assert!(throttle.due());
    }
}
