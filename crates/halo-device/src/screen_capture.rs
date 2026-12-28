//! 屏幕状态捕获与恢复（计划 §4 M3、spec_device_assets §3.1~§3.2）。
//!
//! 原版把首屏捕获写成 `capture_initial_screen_state`：一次性抓设备当前完整的
//! `ScreenState`，之后「停止歌词同步」时用它把屏幕还原成用户原来的样子。
//!
//! 并发语义（原版用 `threading.Event`，这里用等价的 `Condvar`）：
//! - 第一次调用者负责真正查询，并写 `initial_screen_state` + `complete`；
//! - 并发的第二次调用者等待 **1.5 s**，超时也返回（此时可能仍是 `None`）；
//! - 查询报错时**仍然**置 `complete` 并唤醒等待者，否则另一个等待者会永久阻塞。

use std::time::Duration;

use halo_core::error::{HaloError, HaloResult};
use halo_core::protocol::commands::ScreenState;
use parking_lot::{Condvar, Mutex};

/// 等待首屏捕获完成的超时（原版 `event.wait(1.5)`）。
pub const SCREEN_CAPTURE_WAIT: Duration = Duration::from_millis(1500);

/// 串行化「谁去真正执行捕获」的闸门。
///
/// 对应原版 `_screen_capture_lock` + `_initial_screen_capture_started`：
/// 只有一个调用者会拿到 `Capture`，其余拿到 `Wait` 并去等 `Condvar`。
/// 用 parking_lot 的 Mutex/Condvar 而不是 std 的：std 锁一旦有线程持锁 panic
/// 就会毒化，之后每个调用方 `expect` 连环 panic；parking_lot 无毒化语义，
/// 捕获线程出问题也不该把等待者一起打崩。
#[derive(Debug)]
pub struct CaptureGate {
    inner: Mutex<CaptureInner>,
    done: Condvar,
}

impl Default for CaptureGate {
    fn default() -> Self {
        Self {
            inner: Mutex::default(),
            done: Condvar::new(),
        }
    }
}

#[derive(Debug, Default)]
struct CaptureInner {
    started: bool,
    complete: bool,
}

/// 本次调用应该做什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureRole {
    /// 由本线程真正去查询设备。
    Capture,
    /// 别人已经在查，等它完成（或超时）。
    Wait,
}

impl CaptureGate {
    /// 已经完成时直接返回 `None`（原版第一步的早退）。
    pub fn begin(&self) -> Option<CaptureRole> {
        let mut inner = self.inner.lock();
        if inner.complete {
            return None;
        }
        if inner.started {
            Some(CaptureRole::Wait)
        } else {
            inner.started = true;
            Some(CaptureRole::Capture)
        }
    }

    /// 等待完成；超时返回 `false`，不视为错误。
    pub fn wait(&self, timeout: Duration) -> bool {
        let mut inner = self.inner.lock();
        // parking_lot 的 wait_while_for 以 &mut guard 原地等待，条件已满足时立刻返回。
        self.done
            .wait_while_for(&mut inner, |state| !state.complete, timeout);
        inner.complete
    }

    /// 标记完成并唤醒所有等待者。
    ///
    /// **无论成功还是失败都必须调用**（原版在 `OSError` / `ProtocolError` 分支里同样 `event.set()`），
    /// 否则并发等待者会卡满 1.5 s 才超时返回。
    pub fn finish(&self) {
        let mut inner = self.inner.lock();
        inner.complete = true;
        inner.started = true;
        self.done.notify_all();
    }

    pub fn is_complete(&self) -> bool {
        self.inner.lock().complete
    }
}

/// 首屏捕获的纯逻辑部分：给定设备上下文的四个字段，决定本次该「查」还是「等」。
///
/// 抽成纯函数是为了能在无设备的情况下把原版的并发语义钉死在测试里。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureDecision {
    /// 已完成，直接返回缓存值。
    Cached,
    /// 由本线程查询。
    Capture,
    /// 等别人，超时上限 `SCREEN_CAPTURE_WAIT`。
    Wait,
}

pub fn decide_capture(complete: bool, started: bool) -> CaptureDecision {
    if complete {
        CaptureDecision::Cached
    } else if started {
        CaptureDecision::Wait
    } else {
        CaptureDecision::Capture
    }
}

/// 三条恢复路径的选择（spec_device_assets §3.2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestorePath {
    /// `restore_screen_state(state)`：按 9 字节写组逐条重放。
    ByState,
    /// `restore_initial_screen_state()` 在无 state 时的退化路径：
    /// 先恢复音乐歌词、再恢复自定义文字，并返回 `false`。
    DegradeToText,
    /// `restore_last_screen_state()`：重放上次场景。
    ByLastScene,
}

/// 决定走哪条恢复路径。`has_state` 是首屏捕获结果是否存在。
pub fn decide_restore(has_state: bool) -> RestorePath {
    if has_state {
        RestorePath::ByState
    } else {
        RestorePath::DegradeToText
    }
}

/// 把一条 9 字节写组重新解析成 `ScreenState` 做回验（原版的「拼回 canonical 再 parse」）。
///
/// 任一字节不合法都返回错误 —— 调用方据此拒绝把坏数据写到设备上。
pub fn verify_screen_before_restore(settings: &[[u8; 9]]) -> HaloResult<ScreenState> {
    if settings.is_empty() {
        return Err(HaloError::protocol(
            "screen state has no settings to restore",
        ));
    }
    let mut canonical = Vec::with_capacity(settings.len() * 9);
    for setting in settings {
        if setting[0] != 1 {
            return Err(HaloError::protocol(
                "screen restore setting must start with 1",
            ));
        }
        canonical.extend_from_slice(setting);
    }
    halo_core::protocol::commands::parse_screen_state(&canonical)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn first_caller_captures_and_second_waits() {
        assert_eq!(decide_capture(false, false), CaptureDecision::Capture);
        assert_eq!(decide_capture(false, true), CaptureDecision::Wait);
        assert_eq!(decide_capture(true, true), CaptureDecision::Cached);
        // complete 优先于 started（原版第一步就 return 缓存）。
        assert_eq!(decide_capture(true, false), CaptureDecision::Cached);
    }

    #[test]
    fn restore_degrades_when_state_missing() {
        assert_eq!(decide_restore(true), RestorePath::ByState);
        assert_eq!(decide_restore(false), RestorePath::DegradeToText);
    }

    #[test]
    fn gate_hands_out_single_capture_role() {
        let gate = CaptureGate::default();
        assert_eq!(gate.begin(), Some(CaptureRole::Capture));
        // 第二次必须等待，不能重复查询设备。
        assert_eq!(gate.begin(), Some(CaptureRole::Wait));
        gate.finish();
        // 完成后一律走缓存。
        assert_eq!(gate.begin(), None);
    }

    #[test]
    fn waiter_is_woken_by_finish() {
        let gate = Arc::new(CaptureGate::default());
        assert_eq!(gate.begin(), Some(CaptureRole::Capture));

        let waiter = {
            let gate = Arc::clone(&gate);
            std::thread::spawn(move || {
                assert_eq!(gate.begin(), Some(CaptureRole::Wait));
                gate.wait(SCREEN_CAPTURE_WAIT)
            })
        };
        // 给等待者一点时间真正进入 wait。
        std::thread::sleep(Duration::from_millis(50));
        gate.finish();
        assert!(waiter.join().unwrap(), "finish 必须唤醒等待者");
    }

    #[test]
    fn wait_times_out_without_finish() {
        let gate = CaptureGate::default();
        assert_eq!(gate.begin(), Some(CaptureRole::Capture));
        let started = std::time::Instant::now();
        // 超时返回 false，而不是永久阻塞 —— 原版「超时也返回，可能为 None」。
        assert!(!gate.wait(Duration::from_millis(80)));
        assert!(started.elapsed() >= Duration::from_millis(70));
    }

    #[test]
    fn finish_is_idempotent_and_releases_late_waiters() {
        let gate = CaptureGate::default();
        gate.finish();
        gate.finish();
        assert!(gate.is_complete());
        // 已完成后再来等待，立刻返回 true。
        assert!(gate.wait(Duration::from_millis(10)));
        assert_eq!(gate.begin(), None);
    }

    #[test]
    fn verify_rejects_bad_prefix_and_empty() {
        assert!(verify_screen_before_restore(&[]).is_err());
        let mut bad = [1u8; 9];
        bad[0] = 2;
        assert!(verify_screen_before_restore(&[bad]).is_err());
    }
}
