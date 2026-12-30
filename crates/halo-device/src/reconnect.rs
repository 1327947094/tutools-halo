//! 自动重连线程（原版 `start_auto_reconnect` / `monitor`，spec_device_assets §1.5）。
//!
//! 原版：
//! ```python
//! def monitor():
//!     while not _monitor_stop.is_set():
//!         if not connected: connect()
//!         if _monitor_stop.wait(max(0.5, interval)): return
//! ```
//! 即**最小 0.5 s**，即使配置里写 2.0 s 也不会更快；停止时用 `wait` 而不是 `sleep`，
//! 所以 `stop()` 能立刻返回。这里用 `Condvar::wait_timeout` 复刻同一语义。

use std::sync::Arc;
use std::thread;
use std::time::Duration;

use parking_lot::{Condvar, Mutex};

use crate::manager::MIN_RECONNECT_SECONDS;

/// 重连间隔的下限：即使配置成 0 或负数也不小于 0.5 s。
pub fn effective_interval(configured_seconds: f64) -> Duration {
    let seconds = if configured_seconds.is_finite() && configured_seconds > 0.0 {
        configured_seconds
    } else {
        MIN_RECONNECT_SECONDS
    };
    Duration::try_from_secs_f64(seconds.max(MIN_RECONNECT_SECONDS))
        .unwrap_or_else(|_| Duration::from_secs_f64(MIN_RECONNECT_SECONDS))
}

/// 可停止的重连调度器。
#[derive(Debug)]
pub struct ReconnectMonitor {
    stop: Arc<Mutex<bool>>,
    wake: Arc<Condvar>,
    interval: Duration,
    join: Option<thread::JoinHandle<()>>,
    /// 每轮检查次数，测试用。
    ticks: Arc<Mutex<u64>>,
}

impl ReconnectMonitor {
    /// 起一个重连线程。`tick` 每轮调用一次，返回 `true` 表示已连上（仍会继续按间隔检查）。
    pub fn start(configured_seconds: f64, tick: impl Fn() + Send + 'static) -> Self {
        let interval = effective_interval(configured_seconds);
        let stop = Arc::new(Mutex::new(false));
        let wake = Arc::new(Condvar::new());
        let ticks = Arc::new(Mutex::new(0u64));

        let stop_worker = Arc::clone(&stop);
        let wake_worker = Arc::clone(&wake);
        let ticks_worker = Arc::clone(&ticks);
        let join = thread::Builder::new()
            .name("halo-reconnect".into())
            .spawn(move || loop {
                if *stop_worker.lock() {
                    return;
                }
                tick();
                {
                    let mut count = ticks_worker.lock();
                    *count += 1;
                }
                // wait_timeout 返回时自动释放锁；被 notify 唤醒时立刻返回 false。
                let mut flag = stop_worker.lock();
                if !*flag {
                    wake_worker.wait_for(&mut flag, interval);
                }
                if *flag {
                    return;
                }
            })
            .expect("启动重连线程失败");

        Self {
            stop,
            wake,
            interval,
            join: Some(join),
            ticks,
        }
    }

    pub fn interval(&self) -> Duration {
        self.interval
    }

    pub fn tick_count(&self) -> u64 {
        *self.ticks.lock()
    }

    /// 停止并 join；重复调用安全。
    pub fn stop(&mut self) {
        *self.stop.lock() = true;
        self.wake.notify_all();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for ReconnectMonitor {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[test]
    fn interval_never_goes_below_half_a_second() {
        assert_eq!(effective_interval(0.0), Duration::from_millis(500));
        assert_eq!(effective_interval(-3.0), Duration::from_millis(500));
        assert_eq!(effective_interval(2.0), Duration::from_secs(2));
        // 配置比下限还小的时候仍然抬到 0.5 s。
        assert_eq!(effective_interval(0.1), Duration::from_millis(500));
        // NaN / 无穷也必须落到安全值，不能 panic。
        assert_eq!(effective_interval(f64::NAN), Duration::from_millis(500));
        assert_eq!(
            effective_interval(f64::INFINITY),
            Duration::from_millis(500)
        );
        assert_eq!(effective_interval(f64::MAX), Duration::from_millis(500));
    }

    #[test]
    fn monitor_ticks_and_stops_promptly() {
        let counter = Arc::new(AtomicU64::new(0));
        let worker = Arc::clone(&counter);
        let mut monitor = ReconnectMonitor::start(0.5, move || {
            worker.fetch_add(1, Ordering::SeqCst);
        });

        // 等第一轮跑起来。
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while monitor.tick_count() == 0 && std::time::Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(monitor.tick_count() >= 1, "重连线程必须至少跑一轮");

        // stop 必须立刻返回，而不是等满一个间隔。
        let started = std::time::Instant::now();
        monitor.stop();
        assert!(
            started.elapsed() < Duration::from_millis(400),
            "stop 不能等满 500 ms 间隔，实际 {:?}",
            started.elapsed()
        );
        assert!(counter.load(Ordering::SeqCst) >= 1);
    }

    #[test]
    fn drop_stops_the_thread() {
        let monitor = ReconnectMonitor::start(10.0, || {});
        assert_eq!(monitor.interval(), Duration::from_secs(10));
        let started = std::time::Instant::now();
        drop(monitor);
        assert!(started.elapsed() < Duration::from_millis(400));
    }
}
