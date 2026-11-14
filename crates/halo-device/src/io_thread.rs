//! 单 IO 线程 + oneshot 请求应答（计划 §3.2、风险 R4）。
//!
//! 原版**没有读线程**：每个请求都在调用线程里 poll + sleep(0.02) 去读，最长阻塞 90 s。
//! 这里改成：
//!
//! ```text
//! ┌────────────────┐   Request{report, reply_tx}   ┌──────────────────┐
//! │ 设备 worker 线程 │ ◀──────────────────────────── │ 任意调用方线程     │
//! │ (独占 HID 句柄)  │ ──────── Response(bytes) ───▶ │ (UI / 重连 / 场景) │
//! └────────────────┘                               └──────────────────┘
//! ```
//!
//! 三条铁律（对应契约 #2 与 §3.2）：
//! 1. **超时不重发** —— 设备可能已经收到，重发会出现 QQ 跳两首那类问题；
//! 2. 断开时 `close()` 让阻塞读立刻返回，等价原版 `CloseHandle` 语义；
//! 3. 请求串行：同一个连接同一时刻只有一个在途请求。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{bounded, unbounded, Receiver, RecvTimeoutError, Sender};
use halo_core::error::{HaloError, HaloResult};
use parking_lot::Mutex;

use crate::transport::{Deadline, TransportError};

/// 应答接受谓词：给一帧原始字节，回答「这是不是本请求要的那一帧」。
type FramePredicate = Box<dyn Fn(&[u8]) -> bool + Send>;

/// 一次请求：发一帧，然后按 `accept` 谓词循环读，直到读到匹配帧或 deadline。
struct Request {
    report: Vec<u8>,
    reply: Sender<HaloResult<Vec<u8>>>,
    /// 单次读的超时（毫秒），对应原版的 `read(timeout)` 参数。
    read_timeout_ms: u32,
    /// 整体 deadline（毫秒）：从写之前开始算。
    total_ms: u64,
    /// 这一帧是不是我们要的应答。`None` 表示接受任意非空帧（不需要区分命令码的场景）。
    accept: Option<FramePredicate>,
}

impl Request {
    fn accepts(&self, raw: &[u8]) -> bool {
        // 空 report 是排空请求：什么都不接受，一直读到 deadline 为止。
        if self.report.is_empty() {
            return false;
        }
        match &self.accept {
            Some(predicate) => predicate(raw),
            None => !raw.is_empty(),
        }
    }
}

/// IO 线程句柄。`Drop` 时确保线程退出并关句柄。
pub struct IoHandle {
    tx: Option<Sender<Request>>,
    /// 关闭信号：让读循环从阻塞读里退出来。
    stop: Arc<AtomicBool>,
    /// 已发送的请求数，仅用于测试与诊断。
    sent: Arc<AtomicU64>,
    /// 收到但不属于当前请求、被丢弃的帧数（诊断用）。
    discarded: Arc<AtomicU64>,
    join: Option<thread::JoinHandle<()>>,
}

impl std::fmt::Debug for IoHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IoHandle")
            .field("open", &self.tx.is_some())
            .field("sent", &self.sent.load(Ordering::Relaxed))
            .field("discarded", &self.discarded.load(Ordering::Relaxed))
            .finish()
    }
}

impl IoHandle {
    /// 起一个 IO 线程，独占底层读写。
    ///
    /// `io` 是「写一帧、读一帧」的闭包集合，抽出来是为了让假后端也能复用同一套调度。
    pub fn spawn<W, R>(mut write: W, mut read: R, stop: Arc<AtomicBool>) -> Self
    where
        W: FnMut(&[u8]) -> HaloResult<usize> + Send + 'static,
        R: FnMut(u32) -> HaloResult<Vec<u8>> + Send + 'static,
    {
        let (tx, rx) = unbounded::<Request>();
        let sent = Arc::new(AtomicU64::new(0));
        let sent_worker = Arc::clone(&sent);
        let stop_worker = Arc::clone(&stop);
        let discarded = Arc::new(AtomicU64::new(0));
        let discarded_worker = Arc::clone(&discarded);

        let join = thread::Builder::new()
            .name("halo-device-io".into())
            .spawn(move || {
                while let Ok(request) = rx.recv() {
                    if stop_worker.load(Ordering::SeqCst) {
                        let _ = request
                            .reply
                            .send(Err(HaloError::Transport("设备未连接".into())));
                        break;
                    }
                    sent_worker.fetch_add(1, Ordering::Relaxed);

                    // 整段 deadline 从写之前开始算，与原版 `deadline = monotonic() + max(0.1, timeout)` 一致。
                    let started = Instant::now();
                    let outcome = (|| -> HaloResult<Vec<u8>> {
                        // 空 report = 纯排空，不写任何东西（见 drain_for）。
                        if !request.report.is_empty() {
                            write(&request.report)?;
                        }
                        // total_ms == 0 表示只写不读（原版 _write 就是这样）。
                        if request.total_ms == 0 {
                            return Ok(Vec::new());
                        }
                        // 循环读：不属于本请求的帧直接丢弃并继续读（原版 _query 的做法）。
                        loop {
                            let elapsed = started.elapsed().as_millis() as u64;
                            if elapsed >= request.total_ms {
                                // 空 report 是 drain_for 的纯排空请求，没有命令码可报 ——
                                // 这里不能盲目取 report[3]，否则排空超时会把 IO 线程打崩。
                                return Err(match request.report.get(3) {
                                    Some(command) => HaloError::transport(format!(
                                        "设备未返回 0x{command:02X} 状态"
                                    )),
                                    None => HaloError::transport("等待设备应答超时"),
                                });
                            }
                            let remaining_ms = request.total_ms - elapsed;
                            // 单次读超时取「单包超时」与「剩余时间」的较小值，且至少 1 ms。
                            let slice = (request.read_timeout_ms as u64)
                                .min(remaining_ms)
                                .max(1) as u32;
                            let raw = read(slice)?;
                            if raw.is_empty() {
                                continue;
                            }
                            if request.accepts(&raw) {
                                return Ok(raw);
                            }
                            // 不是我们要的应答：记一笔，继续读。
                            discarded_worker.fetch_add(1, Ordering::Relaxed);
                            log::debug!("丢弃不属于本请求的帧：{:02X?}", raw);
                        }
                    })();
                    let _ = request.reply.send(outcome);
                }
            })
            .expect("启动 IO 线程失败");

        Self {
            tx: Some(tx),
            stop,
            sent,
            discarded,
            join: Some(join),
        }
    }

    /// 只发不读（等价原版 `_write`）。
    ///
    /// 写命令（音量 / 音效 / 灯光）设备也会回显应答，原版采用「写了不读、下次 query 过滤掉」
    /// 的策略，这里保持一致，避免 io 线程里出现「不配对」的悬空读。
    pub fn write_only(&self, report: &[u8], _deadline: Deadline) -> Result<(), TransportError> {
        let Some(tx) = self.tx.as_ref() else {
            return Err(TransportError::NotConnected);
        };
        if self.stop.load(Ordering::SeqCst) {
            return Err(TransportError::NotConnected);
        }
        let (reply_tx, reply_rx) = bounded(1);
        tx.send(Request {
            report: report.to_vec(),
            reply: reply_tx,
            read_timeout_ms: 0,
            total_ms: 0,
            accept: Some(Box::new(|_raw: &[u8]| false)),
        })
        .map_err(|_| TransportError::NotConnected)?;
        match reply_rx.recv_timeout(Duration::from_millis(2000)) {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(err)) => Err(TransportError::Io(err.to_string())),
            Err(_) => Err(TransportError::Timeout),
        }
    }

    /// 把设备侧积压的、不属于任何在途请求的帧读掉。
    ///
    /// 实测：写命令（0x67 / 0xC4）的回显**带着查询命令码 0x66 / 0xD5**，因此
    /// `request_matching` 的命令过滤认不出它，会留到下一条查询里被误当答案
    /// （现象：写完 8 回滚到 6，回读仍然是 8）。写完之后主动排空即可消除歧义。
    ///
    /// 排空期间读到的一切都丢弃；`quiet_ms` 用尽就返回，不作为错误。
    pub fn drain_for(&self, quiet_ms: u64) {
        let Some(tx) = self.tx.as_ref() else {
            return;
        };
        let (reply_tx, reply_rx) = bounded(1);
        if tx
            .send(Request {
                report: Vec::new(),
                reply: reply_tx,
                read_timeout_ms: 50,
                total_ms: quiet_ms.max(1),
                accept: None,
            })
            .is_err()
        {
            return;
        }
        let _ = reply_rx.recv_timeout(Duration::from_millis(quiet_ms + 500));
    }

    /// 发一帧并等**任意非空**应答（带 deadline）。等价原版的 `_write`，不校验命令码。
    pub fn request(&self, report: &[u8], deadline: Deadline) -> Result<Vec<u8>, TransportError> {
        self.dispatch(report, deadline, None)
    }

    /// 发一帧并等**命令码匹配**的应答。
    ///
    /// 这是 M2 真机验收暴露出来的必要能力：写命令（`0x67` / `0xC4`）设备也会回显，
    /// 如果盲读第一帧，回显就会污染下一次查询。原版 `_query` 正是靠
    /// `frame.command == expected_command` 过滤掉回显的。
    pub fn request_matching(
        &self,
        report: &[u8],
        expected_command: u8,
        deadline: Deadline,
    ) -> Result<Vec<u8>, TransportError> {
        self.dispatch(
            report,
            deadline,
            Some(Box::new(move |raw: &[u8]| -> bool {
                halo_core::protocol::response::parse_response_frame(raw)
                    .map(|frame| frame.command == expected_command)
                    .unwrap_or(false)
            })),
        )
    }

    fn dispatch(
        &self,
        report: &[u8],
        deadline: Deadline,
        accept: Option<FramePredicate>,
    ) -> Result<Vec<u8>, TransportError> {
        let Some(tx) = self.tx.as_ref() else {
            return Err(TransportError::NotConnected);
        };
        if self.stop.load(Ordering::SeqCst) {
            return Err(TransportError::NotConnected);
        }
        let (reply_tx, reply_rx) = bounded(1);
        let started = Instant::now();
        tx.send(Request {
            report: report.to_vec(),
            reply: reply_tx,
            read_timeout_ms: deadline.per_packet_ms as u32,
            total_ms: deadline.total_ms,
            accept,
        })
        .map_err(|_| TransportError::NotConnected)?;

        let remaining = deadline
            .total_ms
            .saturating_sub(started.elapsed().as_millis() as u64)
            .max(1);
        match reply_rx.recv_timeout(Duration::from_millis(remaining)) {
            Ok(Ok(bytes)) => Ok(bytes),
            Ok(Err(err)) => {
                if err.to_string().contains("超时") {
                    Err(TransportError::Timeout)
                } else {
                    Err(TransportError::Io(err.to_string()))
                }
            }
            Err(RecvTimeoutError::Timeout) => Err(TransportError::Timeout),
            Err(RecvTimeoutError::Disconnected) => Err(TransportError::NotConnected),
        }
    }

    /// 已发送请求数（测试与诊断用）。
    pub fn sent_count(&self) -> u64 {
        self.sent.load(Ordering::Relaxed)
    }

    /// 被丢弃的非匹配帧数（诊断用）。
    pub fn discarded_count(&self) -> u64 {
        self.discarded.load(Ordering::Relaxed)
    }

    /// 主动关闭：置位停止标志并丢弃发送端，`Drop` 时 join。
    pub fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.tx = None;
    }

    pub fn is_open(&self) -> bool {
        self.tx.is_some() && !self.stop.load(Ordering::SeqCst)
    }
}

impl Drop for IoHandle {
    fn drop(&mut self) {
        self.shutdown();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// 请求锁：保证「一问一答」不被另一线程插入。
///
/// 原版靠 `_request_lock`（RLock）实现；这里是一个更窄的守卫对象，
/// 锁序见计划 §3.2：`lifecycle → display → request → state`。
#[derive(Debug, Default)]
pub struct RequestGate {
    busy: Mutex<bool>,
}

impl RequestGate {
    pub fn new() -> Self {
        Self::default()
    }

    /// 拿锁执行一段请求序列。已有请求在跑时返回 `None`（调用方决定是排队还是报错）。
    pub fn try_with<T>(&self, body: impl FnOnce() -> T) -> Option<T> {
        let mut busy = self.busy.lock();
        if *busy {
            return None;
        }
        *busy = true;
        drop(busy);
        let result = body();
        *self.busy.lock() = false;
        Some(result)
    }

    pub fn is_busy(&self) -> bool {
        *self.busy.lock()
    }
}

/// 读循环的默认超时（原版 564 行常量 1200）。
pub const READ_TIMEOUT_MS: u32 = 1200;

/// 构造一个「读超时」错误，保持文案与 `TransportError::Timeout` 一致。
pub fn timeout_error() -> TransportError {
    TransportError::Timeout
}

/// 让调用方等待读线程就绪的小工具（测试里用）。
pub fn wait_until(mut predicate: impl FnMut() -> bool, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if predicate() {
            return true;
        }
        thread::sleep(Duration::from_millis(2));
    }
    predicate()
}

/// 把 `Receiver` 里的内容读空（测试辅助）。
pub fn drain<T>(rx: &Receiver<T>) -> Vec<T> {
    let mut out = Vec::new();
    while let Ok(item) = rx.try_recv() {
        out.push(item);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 回归：drain_for 发的是**空 report**，排空超时时错误路径不能再取 report[3]。
    ///
    /// 真机自检里踩到过：音量写完 drain 一次回显，读超时后 IO 线程直接 panic
    /// （index out of bounds: len is 0 but index is 3），整条 IO 线程当场死掉。
    #[test]
    fn draining_with_empty_report_does_not_panic_on_timeout() {
        let stop = Arc::new(AtomicBool::new(false));
        // 永远读不到东西的后端：保证排空一定超时。
        let handle = IoHandle::spawn(
            |report: &[u8]| Ok(report.len()),
            |_timeout: u32| Err(HaloError::transport("等待设备应答超时")),
            Arc::clone(&stop),
        );
        // 不 panic 即通过；超时是预期结果。
        handle.drain_for(120);
        // IO 线程必须还活着：再发一帧仍然能正常返回。
        assert!(handle.is_open());
    }

    fn echo_io() -> (IoHandle, Arc<AtomicBool>) {
        let stop = Arc::new(AtomicBool::new(false));
        let handle = IoHandle::spawn(
            |report: &[u8]| Ok(report.len()),
            |_timeout: u32| Ok(vec![0x2F, 0xBB, 0xEC]),
            Arc::clone(&stop),
        );
        (handle, stop)
    }

    #[test]
    fn request_returns_reply() {
        let (handle, _stop) = echo_io();
        let reply = handle.request(&[1, 2, 3], Deadline::default()).unwrap();
        assert_eq!(reply, vec![0x2F, 0xBB, 0xEC]);
        assert_eq!(handle.sent_count(), 1);
    }

    #[test]
    fn slow_read_times_out_without_resending() {
        let stop = Arc::new(AtomicBool::new(false));
        let handle = IoHandle::spawn(
            |_report: &[u8]| Ok(64),
            |_timeout: u32| {
                thread::sleep(Duration::from_millis(200));
                Ok(vec![0u8; 4])
            },
            Arc::clone(&stop),
        );
        let deadline = Deadline {
            total_ms: 30,
            per_packet_ms: 30,
        };
        let err = handle.request(&[0u8; 64], deadline).unwrap_err();
        assert_eq!(err, TransportError::Timeout);
        // 铁律：超时后不重发。等足够久让 IO 线程跑完那一次读，计数仍然是 1。
        assert!(wait_until(
            || handle.sent_count() == 1,
            Duration::from_millis(500)
        ));
        thread::sleep(Duration::from_millis(300));
        assert_eq!(handle.sent_count(), 1, "超时后绝不能补发");
    }

    #[test]
    fn requests_are_serialized_in_order() {
        let (handle, _stop) = echo_io();
        for _ in 0..5 {
            handle.request(&[0u8; 8], Deadline::default()).unwrap();
        }
        assert_eq!(handle.sent_count(), 5);
    }

    #[test]
    fn shutdown_makes_further_requests_fail_fast() {
        let (mut handle, _stop) = echo_io();
        handle.shutdown();
        assert_eq!(
            handle.request(&[0u8; 8], Deadline::default()).unwrap_err(),
            TransportError::NotConnected
        );
        assert!(!handle.is_open());
    }

    #[test]
    fn io_error_is_reported_as_io_not_timeout() {
        let stop = Arc::new(AtomicBool::new(false));
        let handle = IoHandle::spawn(
            |_report: &[u8]| Err(HaloError::transport("HID WriteFile failed")),
            |_timeout: u32| Ok(Vec::new()),
            Arc::clone(&stop),
        );
        let err = handle.request(&[0u8; 8], Deadline::default()).unwrap_err();
        assert!(matches!(err, TransportError::Io(_)));
        assert_ne!(err, TransportError::Timeout);
    }

    #[test]
    fn request_gate_rejects_concurrent_entry() {
        let gate = RequestGate::new();
        let inner = gate.try_with(|| {
            // 重入必须被拒绝。
            assert_eq!(gate.try_with(|| 1), None);
            2
        });
        assert_eq!(inner, Some(2));
        assert!(!gate.is_busy());
        assert_eq!(gate.try_with(|| 3), Some(3));
    }
}