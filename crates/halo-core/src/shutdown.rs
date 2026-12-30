//! Bounded cleanup for workers that may be waiting on Windows or a device.
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Call after signalling shutdown. A stalled worker must not hold the UI open.
pub fn finish_worker(worker: JoinHandle<()>, budget: Duration) -> bool {
    let start = Instant::now();
    while !worker.is_finished() {
        let remaining = budget.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            log::warn!(
                "退出等待超时 · {}",
                worker.thread().name().unwrap_or("worker")
            );
            return false;
        }
        thread::sleep(remaining.min(Duration::from_millis(5)));
    }
    worker.join().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stalled_worker_cannot_hold_up_exit() {
        let (release, wait) = std::sync::mpsc::channel();
        let worker = thread::spawn(move || {
            let _ = wait.recv_timeout(Duration::from_secs(2));
        });
        assert!(!finish_worker(worker, Duration::from_millis(10)));
        release.send(()).unwrap();
        assert!(finish_worker(thread::spawn(|| {}), Duration::from_secs(1)));
    }
}
