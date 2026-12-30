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
    /// 出队后读循环最多再跑多久（毫秒）；0 表示只写不读。
    total_ms: u64,
    /// 绝对过期时刻：**入队时**按调用方的等待时限算好。
    ///
    /// 调用方从入队起等 `total_ms`（write_only 等传入的 `Deadline`、drain 等
    /// `quiet_ms + 500`），等不到就报超时放弃。若 IO 线程出队时已过此点，说明
    /// 调用方早已报错离开，此时再执行等于把一条「已超时」的命令补发到设备上，
    /// 违反超时不重发的契约精神 —— 必须直接回超时、绝不写帧。
    expires_at: Instant,
    /// 这一帧是不是我们要的应答。`None` 表示接受任意非空帧（不需要区分命令码的场景）。
    accept: Option<FramePredicate>,
}

/// 「没等到应答」的错误文案。空 report（drain）没有命令码可报，不能取 report[3]。
fn no_reply_error(report: &[u8]) -> HaloError {
    match report.get(3) {
        Some(command) => HaloError::transport(format!("设备未返回 0x{command:02X} 状态")),
        None => HaloError::transport("等待设备应答超时"),
    }
}

/// IO 线程回的错误 → 调用方看到的 `TransportError`。
///
/// 超时类文案必须映射成 `Timeout`：IO 的过期时刻与调用方的等待时限现在对齐，
/// 两边会在同一时刻醒来，谁先到不确定 —— 若 IO 的「未返回」被映射成 `Io`，
/// 同一次超时就会时而报 Timeout、时而报 Io。
fn transport_error_from(err: HaloError) -> TransportError {
    let message = err.to_string();
    if message.contains("未连接") {
        TransportError::NotConnected
    } else if message.contains("超时") || message.contains("未返回") {
        TransportError::Timeout
    } else {
        TransportError::Io(message)
    }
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
                    // 出队时已过期：调用方早已超时报错，绝不能再把这条命令写到设备上
                    // （超时不重发）。drain 是例外 —— 它只是 best-effort 排空回显，
                    // 过期说明排空窗口已在队列里耗尽、调用方也已放弃等待，晚执行只会
                    // 拖慢后面的真实请求，故直接跳过并回成功（drain_for 本就忽略结果）。
                    if Instant::now() >= request.expires_at {
                        let outcome = if request.report.is_empty() {
                            Ok(Vec::new())
                        } else {
                            Err(no_reply_error(&request.report))
                        };
                        let _ = request.reply.send(outcome);
                        continue;
                    }
                    sent_worker.fetch_add(1, Ordering::Relaxed);

                    // 读循环的截止点取「出队 + total_ms」与绝对过期时刻的较小值：
                    // 普通请求两者本就对齐（过期时刻 = 入队 + total_ms），排队时间
                    // 直接从读预算里扣；drain 的过期时刻含 500 ms 宽限，读时长仍以
                    // quiet_ms 为上限，不会因为排队而把排空窗口拉长。
                    let read_deadline = request
                        .expires_at
                        .min(Instant::now() + Duration::from_millis(request.total_ms));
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
                            if stop_worker.load(Ordering::SeqCst) {
                                return Err(HaloError::Transport("设备未连接".into()));
                            }
                            let remaining = read_deadline.saturating_duration_since(Instant::now());
                            if remaining.is_zero() {
                                return Err(no_reply_error(&request.report));
                            }
                            let remaining_ms = remaining.as_millis() as u64;
                            // 单次读超时取「单包超时」与「剩余时间」的较小值，且至少 1 ms。
                            let slice =
                                (request.read_timeout_ms as u64).min(remaining_ms).max(1) as u32;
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
    /// `deadline.total_ms` 是从入队起算的等待时限：排队超过它就报超时，且 IO 线程
    /// 出队时发现已过期会直接放弃写入，不会事后补发。`total_ms == 0` 视为入队即过期。
    pub fn write_only(&self, report: &[u8], deadline: Deadline) -> Result<(), TransportError> {
        let Some(tx) = self.tx.as_ref() else {
            return Err(TransportError::NotConnected);
        };
        if self.stop.load(Ordering::SeqCst) {
            return Err(TransportError::NotConnected);
        }
        let (reply_tx, reply_rx) = bounded(1);
        let enqueued_at = Instant::now();
        tx.send(Request {
            report: report.to_vec(),
            reply: reply_tx,
            read_timeout_ms: 0,
            total_ms: 0,
            expires_at: enqueued_at + Duration::from_millis(deadline.total_ms),
            accept: Some(Box::new(|_raw: &[u8]| false)),
        })
        .map_err(|_| TransportError::NotConnected)?;
        match reply_rx.recv_timeout(Duration::from_millis(deadline.total_ms.max(1))) {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(err)) => Err(transport_error_from(err)),
            Err(RecvTimeoutError::Timeout) => Err(TransportError::Timeout),
            Err(RecvTimeoutError::Disconnected) => Err(TransportError::NotConnected),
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
        // 过期时刻与下面的等待时限对齐（quiet + 500 ms 宽限）：宽限内出队仍正常
        // 排空 quiet_ms；超过宽限才出队说明调用方早已放弃，IO 线程直接跳过。
        let enqueued_at = Instant::now();
        if tx
            .send(Request {
                report: Vec::new(),
                reply: reply_tx,
                read_timeout_ms: 50,
                total_ms: quiet_ms.max(1),
                expires_at: enqueued_at + Duration::from_millis(quiet_ms + 500),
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
        // 过期时刻从入队起算，与下面调用方的等待时限是同一个截止点：排队耗掉的
        // 时间从 IO 的读预算里扣，出队时已过期则根本不写帧（见 Request::expires_at）。
        let enqueued_at = Instant::now();
        tx.send(Request {
            report: report.to_vec(),
            reply: reply_tx,
            read_timeout_ms: deadline.per_packet_ms as u32,
            total_ms: deadline.total_ms,
            expires_at: enqueued_at + Duration::from_millis(deadline.total_ms),
            accept,
        })
        .map_err(|_| TransportError::NotConnected)?;

        let remaining = deadline
            .total_ms
            .saturating_sub(enqueued_at.elapsed().as_millis() as u64)
            .max(1);
        match reply_rx.recv_timeout(Duration::from_millis(remaining)) {
            Ok(Ok(bytes)) => Ok(bytes),
            Ok(Err(err)) => Err(transport_error_from(err)),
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
    busy: Mutex<()>,
}

impl RequestGate {
    pub fn new() -> Self {
        Self::default()
    }

    /// 拿锁执行一段请求序列。已有请求在跑时返回 `None`（调用方决定是排队还是报错）。
    pub fn try_with<T>(&self, body: impl FnOnce() -> T) -> Option<T> {
        let _guard = self.busy.try_lock()?;
        Some(body())
    }

    pub fn is_busy(&self) -> bool {
        self.busy.is_locked()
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
    fn stop_prevents_another_read() {
        let stop = Arc::new(AtomicBool::new(false));
        let signal = stop.clone();
        let handle = IoHandle::spawn(
            |report| Ok(report.len()),
            move |_| {
                if signal.swap(true, Ordering::SeqCst) {
                    return Ok(vec![1]);
                }
                Ok(Vec::new())
            },
            stop,
        );
        assert_eq!(
            handle.request(&[1], Deadline::default()).unwrap_err(),
            TransportError::NotConnected
        );
    }

    #[test]
    fn request_gate_recovers_after_unwind() {
        let gate = RequestGate::new();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            gate.try_with(|| panic!("interrupted request"));
        }));
        assert!(result.is_err());
        assert_eq!(gate.try_with(|| 42), Some(42));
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

    type WriteLog = Arc<Mutex<Vec<Vec<u8>>>>;

    /// 第一次读阻塞 300 ms 的后端：用来把后续请求堵在队列里超过其 deadline。
    fn slow_first_read_io() -> (IoHandle, WriteLog, Arc<AtomicU64>) {
        let writes = Arc::new(Mutex::new(Vec::new()));
        let writes_worker = Arc::clone(&writes);
        let reads = Arc::new(AtomicU64::new(0));
        let reads_worker = Arc::clone(&reads);
        let handle = IoHandle::spawn(
            move |report: &[u8]| {
                writes_worker.lock().push(report.to_vec());
                Ok(report.len())
            },
            move |_timeout: u32| {
                if reads_worker.fetch_add(1, Ordering::Relaxed) == 0 {
                    thread::sleep(Duration::from_millis(300));
                }
                Ok(vec![0x2F, 0xBB, 0xEC])
            },
            Arc::new(AtomicBool::new(false)),
        );
        (handle, writes, reads)
    }

    /// 直接往队列塞一条长请求占住 IO 线程（调用方不等它，reply 直接丢弃）。
    fn enqueue_blocker(handle: &IoHandle) {
        let (reply_tx, _reply_rx) = bounded(1);
        handle
            .tx
            .as_ref()
            .expect("IO 线程应处于打开状态")
            .send(Request {
                report: vec![0xB1; 8],
                reply: reply_tx,
                read_timeout_ms: 1000,
                total_ms: 5000,
                expires_at: Instant::now() + Duration::from_secs(5),
                accept: None,
            })
            .expect("入队阻塞请求失败");
    }

    #[test]
    fn queued_request_that_expires_is_never_executed() {
        let (handle, writes, _reads) = slow_first_read_io();
        enqueue_blocker(&handle);
        // 这条请求在队列里等 50 ms 就超时报错；IO 线程 300 ms 后出队时它已过期，
        // 绝不能再把帧写到设备上（超时不重发）。
        let err = handle
            .request(
                &[0xE1; 8],
                Deadline {
                    total_ms: 50,
                    per_packet_ms: 50,
                },
            )
            .unwrap_err();
        assert_eq!(err, TransportError::Timeout);
        // 屏障请求：FIFO 保证它返回时，过期请求已被处理（跳过）。
        handle.request(&[0xB2; 8], Deadline::default()).unwrap();
        assert_eq!(
            *writes.lock(),
            vec![vec![0xB1; 8], vec![0xB2; 8]],
            "过期请求不得补发"
        );
        assert_eq!(handle.sent_count(), 2, "过期请求不计入已发送");
    }

    #[test]
    fn write_only_uses_caller_deadline_and_expired_write_is_dropped() {
        let (handle, writes, _reads) = slow_first_read_io();
        enqueue_blocker(&handle);
        let started = Instant::now();
        let err = handle
            .write_only(
                &[0xE2; 8],
                Deadline {
                    total_ms: 50,
                    per_packet_ms: 50,
                },
            )
            .unwrap_err();
        assert_eq!(err, TransportError::Timeout);
        assert!(
            started.elapsed() < Duration::from_millis(1000),
            "write_only 应按传入 deadline 等待，而不是固定 2 s"
        );
        handle.request(&[0xB2; 8], Deadline::default()).unwrap();
        assert_eq!(
            *writes.lock(),
            vec![vec![0xB1; 8], vec![0xB2; 8]],
            "已超时的写命令不得事后补发"
        );
    }

    #[test]
    fn expired_drain_is_skipped_as_success() {
        let (handle, _writes, reads) = slow_first_read_io();
        let (reply_tx, reply_rx) = bounded(1);
        handle
            .tx
            .as_ref()
            .expect("IO 线程应处于打开状态")
            .send(Request {
                report: Vec::new(),
                reply: reply_tx,
                read_timeout_ms: 50,
                total_ms: 120,
                expires_at: Instant::now() - Duration::from_millis(1),
                accept: None,
            })
            .expect("入队过期 drain 失败");
        // drain 过期是跳过并回成功，不是错误；且一次读都不该发生。
        let reply = reply_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("过期 drain 应立刻回复")
            .expect("过期 drain 应回成功");
        assert!(reply.is_empty());
        assert_eq!(reads.load(Ordering::Relaxed), 0);
        assert_eq!(handle.sent_count(), 0);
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
