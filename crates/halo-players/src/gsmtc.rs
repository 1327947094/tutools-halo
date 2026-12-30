//! GSMTC（Windows 媒体会话）适配器 —— 原版 `players/windows_media.py` 的移植。
//!
//! 三条硬约束来自 `reports/spec_players.md` §4.1 与风险 R-4：
//!
//! 1. **WinRT 对象不是 `Send`**：会话与管理器只能在创建它们的 apartment 里使用。
//!    因此这里用「一条专属线程 + 请求/应答通道」的 actor 形态：适配器自己只持有
//!    通道端点，所有 COM 调用都在那条线程上串行发生。这也是原版
//!    `_operation_lock` + 单 event loop 的等价物。
//! 2. **调用方必须有超时**：WinRT 卡住时不能把 100 ms 的采样节拍拖死，
//!    所以每次请求都带 deadline，超时就当作「这次拿不到」而不是等下去（fail-closed）。
//! 3. **会话对象不可外传**：`PlayerSnapshot` 是纯数据，跨线程只传它。
//!
//! 另外两条细节照抄原版：manager 重建限频 1 s（否则每个 tick 都在分配 WinRT 对象），
//! 以及 `TimeSpan` 是 100 ns tick，换算毫秒要除以 10_000。
//!
//! 第四条约束是**会话归属**：`GetCurrentSession()` 拿到的是「系统认为当前」的那个会话，
//! 实测在 QQ 音乐播放时会借到浏览器里的 B 站会话。按播放器取数因此必须走 AUMID 过滤
//! （`GsmtcPlayer::for_aumid`）：枚举 `GetSessions()` 再按 `SourceAppUserModelId()`
//! 精确匹配。匹配不到的含义是「这个播放器没在放」——返回空快照，而不是报错。

/// 从一组会话 AUMID 里挑出要用的下标。
///
/// 匹配规则：去掉首尾空白后大小写不敏感的**精确**匹配（AUMID 既可能是
/// `QQMusic.exe` 这样的可执行文件名，也可能是 `com.netease.cloudmusic` 这样的
/// 包名，所以不能只按 .exe 结尾判断）。重复项取第一个；空列表或空目标都返回 `None`。
///
/// 之所以抽成纯函数：WinRT 会话对象不能跨线程，但 AUMID 是纯数据，
/// 「选哪个会话」的判定因此可以脱离 COM 单测。
pub fn select_session_index(aumids: &[String], want: &str) -> Option<usize> {
    let want = want.trim();
    if want.is_empty() {
        return None;
    }
    aumids
        .iter()
        .position(|aumid| aumid.trim().eq_ignore_ascii_case(want))
}

/// 依次尝试多个候选 AUMID，返回第一个命中的下标。
///
/// 网易云的 AUMID 有两三种写法（见 `netease::AUMID_CANDIDATES`），按候选顺序优先，
/// 避免引入「枚举 + 打分」这种没有依据的启发式。
pub fn select_first_session_index(aumids: &[String], wants: &[String]) -> Option<usize> {
    wants
        .iter()
        .find_map(|want| select_session_index(aumids, want))
}

#[cfg(windows)]
mod imp {
    use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
    use std::sync::Arc;
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    use crate::base::{PlaybackStatus, PlayerAdapter, PlayerSnapshot, TrackInfo};
    use crate::throttle::{monotonic_clock, ClockFn, PollThrottle};

    use super::select_first_session_index;

    use windows::Foundation::Collections::IVectorView;
    use windows::Foundation::TimeSpan;
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession,
        GlobalSystemMediaTransportControlsSessionManager,
        GlobalSystemMediaTransportControlsSessionMediaProperties,
    };
    use windows::Storage::Streams::DataReader;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    /// 缩略图上限（原版 `MAX_MEDIA_ARTWORK_BYTES`）：超过就当没有，绝不为封面拉大块内存。
    const MAX_MEDIA_ARTWORK_BYTES: u64 = 2 * 1024 * 1024;

    /// 媒体信息（标题/歌手/时长）的采样间隔。播放状态另算，因此这里可以粗一些。
    pub const POLL_INTERVAL_SECONDS: f64 = 0.3;
    /// 会话管理器重建限频（原版 `_SESSION_MANAGER_REFRESH_SECONDS = 1`）。
    pub const MANAGER_REFRESH_SECONDS: f64 = 1.0;
    /// 单次请求的超时。
    pub const REQUEST_TIMEOUT: Duration = Duration::from_millis(1_500);
    /// `TimeSpan` 的 100 ns tick → 毫秒。
    const TICKS_PER_MS: i64 = 10_000;

    enum Request {
        Poll(Sender<PlayerSnapshot>),
        Control(Control, Sender<bool>),
        Shutdown,
    }

    #[derive(Debug, Clone, Copy)]
    enum Control {
        TogglePlayPause,
        Pause,
        Next,
        Previous,
        Seek(i64),
    }

    /// 适配器：所有 WinRT 调用都转发给 `worker` 线程。
    pub struct GsmtcPlayer {
        requests: Option<Sender<Request>>,
        join: Option<JoinHandle<()>>,
        throttle: PollThrottle<PlayerSnapshot>,
        last: PlayerSnapshot,
        closed: bool,
    }

    impl std::fmt::Debug for GsmtcPlayer {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter
                .debug_struct("GsmtcPlayer")
                .field("closed", &self.closed)
                .finish()
        }
    }

    impl GsmtcPlayer {
        /// 通用 Windows 播放器：读系统当前会话（`GetCurrentSession`）。
        pub fn new() -> Self {
            Self::spawn(None)
        }

        /// 只认 AUMID 与 `aumid` 相同的会话（大小写不敏感，忽略首尾空白）。
        ///
        /// 命中 → 读它、控制它；不命中 → 快照是「没有活动会话」
        /// （`PlayerSnapshot::default()`）、控制返回 `false`。
        /// 这样就不会把浏览器/别的播放器的会话当成这个播放器。
        pub fn for_aumid(aumid: &str) -> Self {
            Self::spawn(Some(vec![aumid.to_string()]))
        }

        /// 多候选 AUMID：按顺序取第一个命中的会话（网易云用）。
        ///
        /// 传空列表等价于「永远没有会话」；调用方应至少给一个候选。
        pub fn for_aumids(aumids: &[&str]) -> Self {
            Self::spawn(Some(aumids.iter().map(|aumid| aumid.to_string()).collect()))
        }

        /// 起一条 actor 线程；`filter` 只留在 worker 线程里。
        fn spawn(filter: Option<Vec<String>>) -> Self {
            let (sender, receiver) = channel::<Request>();
            let join = thread::Builder::new()
                .name("halo-gsmtc".into())
                .spawn(move || worker_loop(receiver, filter))
                .ok();
            let clock = monotonic_clock();
            let throttle = PollThrottle::new(POLL_INTERVAL_SECONDS, clock.clone());
            Self {
                requests: Some(sender),
                join,
                throttle,
                last: PlayerSnapshot::default(),
                closed: false,
            }
        }

        fn request<T>(&self, make: impl FnOnce(Sender<T>) -> Request) -> Option<T> {
            let sender = self.requests.as_ref()?;
            let (reply_tx, reply_rx) = channel::<T>();
            sender.send(make(reply_tx)).ok()?;
            match reply_rx.recv_timeout(REQUEST_TIMEOUT) {
                Ok(value) => Some(value),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => None,
            }
        }

        fn control(&self, control: Control) -> bool {
            if self.closed {
                return false;
            }
            self.request(|reply| Request::Control(control, reply))
                .unwrap_or(false)
        }
    }

    impl Default for GsmtcPlayer {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Drop for GsmtcPlayer {
        fn drop(&mut self) {
            self.close();
        }
    }

    impl PlayerAdapter for GsmtcPlayer {
        fn id(&self) -> &'static str {
            "windows"
        }

        fn poll(&mut self) -> PlayerSnapshot {
            if self.closed {
                return PlayerSnapshot::unavailable("windows", "Windows 媒体会话适配器已关闭");
            }
            if !self.throttle.due() {
                if let Some(snapshot) = self.throttle.current() {
                    self.last = snapshot;
                }
                return self.last.clone();
            }
            let snapshot = match self.request(Request::Poll) {
                Some(snapshot) => snapshot,
                None => PlayerSnapshot::unavailable("windows", "Windows 媒体会话响应超时"),
            };
            self.throttle.store(snapshot.clone());
            self.last = snapshot.clone();
            snapshot
        }

        fn play_pause(&mut self) -> bool {
            // toggle 只允许出现在这里（契约 #1 的另一面）。
            self.control(Control::TogglePlayPause)
        }

        /// 契约 #1：暂停绝不走 toggle。
        fn pause(&mut self) -> bool {
            self.control(Control::Pause)
        }

        fn previous(&mut self) -> bool {
            self.control(Control::Previous)
        }

        fn next(&mut self) -> bool {
            self.control(Control::Next)
        }

        fn seek(&mut self, position_ms: u64) -> bool {
            self.control(Control::Seek(position_ms as i64))
        }

        fn close(&mut self) {
            if self.closed {
                return;
            }
            self.closed = true;
            self.throttle.clear();
            if let Some(sender) = self.requests.take() {
                let _ = sender.send(Request::Shutdown);
            }
            if let Some(join) = self.join.take() {
                halo_core::shutdown::finish_worker(join, Duration::from_millis(150));
            }
        }
    }

    /// actor 线程：整个进程里唯一碰 WinRT 的地方。
    fn worker_loop(receiver: Receiver<Request>, filter: Option<Vec<String>>) {
        // MTA：WinRT 对象因此可以被任意线程创建、且不要求消息泵。
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let mut state = MediaState::new(filter);
        while let Ok(request) = receiver.recv() {
            match request {
                Request::Poll(reply) => {
                    let _ = reply.send(state.poll());
                }
                Request::Control(control, reply) => {
                    let _ = reply.send(state.control(control));
                }
                Request::Shutdown => break,
            }
        }
        state.close();
        unsafe { CoUninitialize() };
    }

    struct MediaState {
        manager: Option<GlobalSystemMediaTransportControlsSessionManager>,
        last_refresh_at: f64,
        error: Option<String>,
        clock: ClockFn,
        /// `None` = 读当前会话；`Some` = 只认这些 AUMID（按顺序）。
        filter: Option<Vec<String>>,
        /// 当前曲目的缩略图（每首歌只读一次）。
        artwork: ArtworkSlot,
    }

    /// 一首歌读一次缩略图：键变了才重读，读失败也记下来，避免每拍重试。
    #[derive(Default)]
    struct ArtworkSlot {
        key: String,
        bytes: Option<Arc<[u8]>>,
        tried: bool,
    }

    impl ArtworkSlot {
        fn get(
            &mut self,
            key: &str,
            properties: &GlobalSystemMediaTransportControlsSessionMediaProperties,
        ) -> Option<Arc<[u8]>> {
            if self.key != key {
                self.key = key.to_string();
                self.bytes = None;
                self.tried = false;
            }
            if !self.tried {
                self.tried = true;
                self.bytes = read_thumbnail(properties);
                match &self.bytes {
                    Some(bytes) => log::debug!("gsmtc 缩略图 {} 字节", bytes.len()),
                    None => log::debug!("gsmtc 当前曲目没有可用缩略图"),
                }
            }
            self.bytes.clone()
        }
    }

    /// 读 Windows 媒体会话的缩略图（有界：先看 Size，超过 2 MiB 直接放弃）。
    fn read_thumbnail(
        properties: &GlobalSystemMediaTransportControlsSessionMediaProperties,
    ) -> Option<Arc<[u8]>> {
        let reference = properties.Thumbnail().ok()?;
        let stream = reference.OpenReadAsync().ok()?.get().ok()?;
        let size = stream.Size().ok()?;
        if size == 0 || size > MAX_MEDIA_ARTWORK_BYTES {
            return None;
        }
        let reader = DataReader::CreateDataReader(&stream).ok()?;
        let loaded = reader.LoadAsync(size as u32).ok()?.get().ok()?;
        if u64::from(loaded) < size {
            return None;
        }
        let mut buffer = vec![0u8; size as usize];
        reader.ReadBytes(&mut buffer).ok()?;
        Some(buffer.into())
    }

    impl MediaState {
        fn new(filter: Option<Vec<String>>) -> Self {
            let clock = monotonic_clock();
            Self {
                manager: None,
                last_refresh_at: f64::NEG_INFINITY,
                error: None,
                clock,
                filter,
                artwork: ArtworkSlot::default(),
            }
        }

        /// 拿管理器；重建限频 1 s（原版语义：不要每个 tick 都 RequestAsync）。
        fn manager(&mut self) -> Result<GlobalSystemMediaTransportControlsSessionManager, String> {
            if let Some(manager) = &self.manager {
                return Ok(manager.clone());
            }
            let now = (self.clock)();
            if now - self.last_refresh_at < MANAGER_REFRESH_SECONDS {
                return Err(self
                    .error
                    .clone()
                    .unwrap_or_else(|| "Windows 媒体会话尚未就绪".to_string()));
            }
            self.last_refresh_at = now;
            match GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                .and_then(|operation| operation.get())
            {
                Ok(manager) => {
                    self.manager = Some(manager.clone());
                    self.error = None;
                    Ok(manager)
                }
                Err(err) => {
                    let message = format!("获取媒体会话管理器失败：{err}");
                    self.error = Some(message.clone());
                    Err(message)
                }
            }
        }

        fn mark_stale(&mut self) {
            self.manager = None;
        }

        /// 选本次要用的会话。`Ok(None)` = 没有可用会话（正常状态，不是错误）。
        ///
        /// 未过滤时读 `GetCurrentSession`；过滤时枚举 `GetSessions` 再按 AUMID 匹配。
        /// 管理器重建限频、超时与 `mark_stale` 语义保持原样。
        fn session(&mut self) -> Result<Option<GlobalSystemMediaTransportControlsSession>, String> {
            let manager = self.manager()?;
            if self.filter.is_none() {
                return match manager.GetCurrentSession() {
                    Ok(session) => Ok(Some(session)),
                    Err(_) => {
                        // 没有当前会话：用户关掉了播放器，不是故障。
                        self.mark_stale();
                        Ok(None)
                    }
                };
            }
            let sessions = manager
                .GetSessions()
                .map_err(|err| format!("枚举媒体会话失败：{err}"))?;
            let aumids = session_aumids(&sessions);
            let wants = self.filter.as_deref().unwrap_or(&[]);
            log::debug!("gsmtc 会话 aumid={aumids:?} 目标={wants:?}");
            match select_first_session_index(&aumids, wants) {
                Some(index) => sessions
                    .GetAt(index as u32)
                    .map(Some)
                    .map_err(|err| format!("读取媒体会话失败：{err}")),
                // 没命中 = 这个播放器没在放：不是错误，也不重建管理器。
                None => Ok(None),
            }
        }

        fn poll(&mut self) -> PlayerSnapshot {
            let session = match self.session() {
                Ok(session) => session,
                Err(message) => return PlayerSnapshot::unavailable("windows", message),
            };
            let Some(session) = session else {
                // 没有可用的媒体会话也要带上 player_id：上层靠它区分「哪个播放器
                // 不可用」，空 id 会被当成未知来源。
                return PlayerSnapshot::unavailable("windows", "当前没有可用的媒体会话");
            };
            match snapshot_from(self, &session) {
                Ok(snapshot) => snapshot,
                Err(message) => {
                    self.mark_stale();
                    PlayerSnapshot::unavailable("windows", message)
                }
            }
        }

        fn control(&mut self, control: Control) -> bool {
            let Ok(Some(session)) = self.session() else {
                return false;
            };
            let result = match control {
                Control::TogglePlayPause => session
                    .TryTogglePlayPauseAsync()
                    .and_then(|operation| operation.get()),
                Control::Pause => session
                    .TryPauseAsync()
                    .and_then(|operation| operation.get()),
                Control::Next => session
                    .TrySkipNextAsync()
                    .and_then(|operation| operation.get()),
                Control::Previous => session
                    .TrySkipPreviousAsync()
                    .and_then(|operation| operation.get()),
                Control::Seek(position_ms) => session
                    .TryChangePlaybackPositionAsync(position_ms.max(0) * TICKS_PER_MS)
                    .and_then(|operation| operation.get()),
            };
            result.unwrap_or(false)
        }

        fn close(&mut self) {
            self.manager = None;
        }
    }

    /// 枚举所有会话的 AUMID（读不到就填空串，让选择逻辑自然跳过）。
    fn session_aumids(
        sessions: &IVectorView<GlobalSystemMediaTransportControlsSession>,
    ) -> Vec<String> {
        let count = sessions.Size().unwrap_or(0);
        (0..count)
            .filter_map(|index| sessions.GetAt(index).ok())
            .map(|session| {
                session
                    .SourceAppUserModelId()
                    .map(|aumid| aumid.to_string())
                    .unwrap_or_default()
            })
            .collect()
    }

    /// 读一次会话 → 纯数据快照。
    fn snapshot_from(
        state: &mut MediaState,
        session: &GlobalSystemMediaTransportControlsSession,
    ) -> Result<PlayerSnapshot, String> {
        let properties = session
            .TryGetMediaPropertiesAsync()
            .and_then(|operation| operation.get())
            .map_err(|err| format!("读取媒体信息失败：{err}"))?;

        let title = properties
            .Title()
            .map(|value| value.to_string())
            .unwrap_or_default();
        let mut artist = properties
            .Artist()
            .map(|value| value.to_string())
            .unwrap_or_default();
        if artist.is_empty() {
            artist = properties
                .AlbumArtist()
                .map(|value| value.to_string())
                .unwrap_or_default();
        }
        let album = properties
            .AlbumTitle()
            .map(|value| value.to_string())
            .unwrap_or_default();

        let (position_ms, duration_ms) = match session.GetTimelineProperties() {
            Ok(timeline) => {
                let position = timeline.Position().map(ticks_to_ms).unwrap_or(0);
                let end = timeline.EndTime().map(ticks_to_ms).unwrap_or(0);
                let start = timeline.StartTime().map(ticks_to_ms).unwrap_or(0);
                ((position - start).max(0), end.max(0))
            }
            Err(_) => (0, 0),
        };

        let (status, rate) = match session.GetPlaybackInfo() {
            Ok(info) => {
                let status = info
                    .PlaybackStatus()
                    .map(status_from_raw)
                    .unwrap_or(PlaybackStatus::Stopped);
                let rate = info
                    .PlaybackRate()
                    .ok()
                    .and_then(|reference| reference.Value().ok())
                    .filter(|value| value.is_finite() && *value > 0.0)
                    .unwrap_or(1.0);
                (status, rate)
            }
            Err(_) => (PlaybackStatus::Stopped, 1.0),
        };

        let mut track = TrackInfo {
            title,
            artist,
            album,
            artwork_url: String::new(),
            artwork: None,
        };
        // 缩略图每首歌读一次：键不变就用缓存，键变了（换歌）才重新打开流。
        let key = track.key();
        track.artwork = state.artwork.get(&key, &properties);

        Ok(PlayerSnapshot {
            status: if track.title.is_empty() {
                PlaybackStatus::Unavailable
            } else {
                status
            },
            track,
            position_ms,
            duration_ms,
            rate,
            lrc_text: String::new(),
            lyric_line: String::new(),
            lrc_invalidated: false,
            player_id: "windows".to_string(),
            error: None,
        })
    }

    fn ticks_to_ms(span: TimeSpan) -> i64 {
        span.Duration / TICKS_PER_MS
    }

    /// WinRT 枚举：`Closed=0 Opened=1 Changing=2 Stopped=3 Playing=4 Paused=5`。
    fn status_from_raw(
        raw: windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus,
    ) -> PlaybackStatus {
        match raw.0 {
            4 => PlaybackStatus::Playing,
            5 => PlaybackStatus::Paused,
            3 => PlaybackStatus::Stopped,
            1 | 2 => PlaybackStatus::Stopped,
            _ => PlaybackStatus::Unavailable,
        }
    }

    /// 诊断用：列出本机所有媒体会话（不按 AUMID 过滤）。
    ///
    /// 单独起一条 MTA 线程（WinRT 对象不能跨线程），3 秒内拿不到就返回超时提示。
    /// 只读：不调任何 `Try*Async` 控制接口。
    pub fn session_summary() -> Vec<String> {
        let (sender, receiver) = channel::<Vec<String>>();
        let spawned = thread::Builder::new()
            .name("halo-gsmtc-probe".into())
            .spawn(move || {
                let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                let mut lines = Vec::new();
                match GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                    .and_then(|operation| operation.get())
                {
                    Ok(manager) => match manager.GetSessions() {
                        Ok(sessions) => {
                            for index in 0..sessions.Size().unwrap_or(0) {
                                let Ok(session) = sessions.GetAt(index) else {
                                    continue;
                                };
                                let aumid = session
                                    .SourceAppUserModelId()
                                    .map(|value| value.to_string())
                                    .unwrap_or_default();
                                let mut state = MediaState::new(None);
                                match snapshot_from(&mut state, &session) {
                                    Ok(snapshot) => lines.push(format!(
                                        "{aumid} | {:?} | {}ms | {} — {}",
                                        snapshot.status,
                                        snapshot.position_ms,
                                        snapshot.track.title,
                                        snapshot.track.artist
                                    )),
                                    Err(message) => {
                                        lines.push(format!("{aumid} | 读不到：{message}"))
                                    }
                                }
                            }
                        }
                        Err(err) => lines.push(format!("枚举媒体会话失败：{err}")),
                    },
                    Err(err) => lines.push(format!("获取媒体会话管理器失败：{err}")),
                }
                let _ = sender.send(lines);
            });
        if spawned.is_err() {
            return vec!["（探测线程没起来）".to_string()];
        }
        receiver
            .recv_timeout(Duration::from_secs(3))
            .unwrap_or_else(|_| vec!["（探测超时）".to_string()])
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// 冒烟：创建 actor、轮询一次、关闭。没有媒体会话时也必须是「不可用」而不是 panic。
        #[test]
        fn polling_without_a_media_session_is_not_a_panic() {
            let mut player = GsmtcPlayer::new();
            let snapshot = player.poll();
            assert!(!snapshot.player_id.is_empty());
            if snapshot.status == PlaybackStatus::Unavailable {
                assert!(
                    snapshot.error.is_some() || snapshot.track.title.is_empty(),
                    "不可用时要么带一条可读错误，要么明确是「没有曲目」"
                );
            }
            player.close();
        }

        #[test]
        fn closed_adapter_reports_closed_and_rejects_controls() {
            let mut player = GsmtcPlayer::new();
            player.close();
            assert!(!player.pause());
            assert!(!player.play_pause());
            let snapshot = player.poll();
            assert_eq!(snapshot.status, PlaybackStatus::Unavailable);
            assert!(snapshot
                .error
                .as_deref()
                .unwrap_or_default()
                .contains("已关闭"));
        }

        /// 真机取证：打印 GSMTC 的会话列表（aumid / 状态 / 位置 / 曲目）。
        ///
        /// 只读：不调用任何 `Try*Async` 控制接口，也不会让任何播放器开始播放。
        #[test]
        #[ignore = "需要本机存在媒体会话，用于真机取证（只读）"]
        fn real_machine_lists_media_sessions() {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                .and_then(|operation| operation.get())
                .expect("媒体会话管理器应可用");
            let sessions = manager.GetSessions().expect("应能枚举会话");
            let aumids = session_aumids(&sessions);
            println!("gsmtc sessions={}", aumids.len());
            for (index, aumid) in aumids.iter().enumerate() {
                let Ok(session) = sessions.GetAt(index as u32) else {
                    continue;
                };
                let raw_status = session
                    .GetPlaybackInfo()
                    .ok()
                    .and_then(|info| info.PlaybackStatus().ok())
                    .map(|status| status.0)
                    .unwrap_or(-1);
                let mut state = MediaState::new(None);
                match snapshot_from(&mut state, &session) {
                    Ok(snapshot) => println!(
                        "gsmtc #{index} aumid={aumid:?} raw_status={raw_status} \
                         status={:?} pos={}ms dur={}ms title={:?} artist={:?} album={:?} art={}B magic={}",
                        snapshot.status,
                        snapshot.position_ms,
                        snapshot.duration_ms,
                        snapshot.track.title,
                        snapshot.track.artist,
                        snapshot.track.album,
                        snapshot
                            .track
                            .artwork
                            .as_ref()
                            .map(|bytes| bytes.len())
                            .unwrap_or(0),
                        snapshot
                            .track
                            .artwork
                            .as_ref()
                            .map(|bytes| format!("{:02x?}", &bytes[..bytes.len().min(4)]))
                            .unwrap_or_else(|| "-".to_string())
                    ),
                    Err(message) => {
                        println!("gsmtc #{index} aumid={aumid:?} raw_status={raw_status} error={message:?}");
                    }
                }
            }
            unsafe { CoUninitialize() }
        }

        #[test]
        fn status_mapping_covers_every_winrt_value() {
            use windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus as Raw;
            assert_eq!(status_from_raw(Raw(4)), PlaybackStatus::Playing);
            assert_eq!(status_from_raw(Raw(5)), PlaybackStatus::Paused);
            assert_eq!(status_from_raw(Raw(3)), PlaybackStatus::Stopped);
            assert_eq!(status_from_raw(Raw(0)), PlaybackStatus::Unavailable);
        }
    }
}

#[cfg(windows)]
pub use imp::{session_summary, GsmtcPlayer};

#[cfg(not(windows))]
mod fallback {
    use crate::base::{PlayerAdapter, PlayerSnapshot};

    /// 非 Windows 平台：永远是「不可用」，但接口齐全，方便跨平台 CI 链接通过。
    #[derive(Debug, Default)]
    pub struct GsmtcPlayer;

    impl GsmtcPlayer {
        pub fn new() -> Self {
            Self
        }

        /// 非 Windows：接口占位，永远没有会话。
        pub fn for_aumid(_aumid: &str) -> Self {
            Self
        }

        /// 非 Windows：接口占位，永远没有会话。
        pub fn for_aumids(_aumids: &[&str]) -> Self {
            Self
        }
    }

    impl PlayerAdapter for GsmtcPlayer {
        fn id(&self) -> &'static str {
            "windows"
        }

        fn poll(&mut self) -> PlayerSnapshot {
            PlayerSnapshot::unavailable("windows", "当前平台不支持 Windows 媒体会话")
        }

        fn play_pause(&mut self) -> bool {
            false
        }

        fn previous(&mut self) -> bool {
            false
        }

        fn next(&mut self) -> bool {
            false
        }

        fn seek(&mut self, _position_ms: u64) -> bool {
            false
        }

        fn close(&mut self) {}
    }
}

#[cfg(not(windows))]
pub use fallback::GsmtcPlayer;

#[cfg(test)]
mod session_selection_tests {
    use super::{select_first_session_index, select_session_index};

    fn aumids(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn aumid_matching_ignores_case() {
        let sessions = aumids(&["QQMusic.exe", "MSEdge"]);
        assert_eq!(select_session_index(&sessions, "qqmusic.EXE"), Some(0));
        assert_eq!(select_session_index(&sessions, "QQMUSIC.EXE"), Some(0));
        assert_eq!(select_session_index(&sessions, "MsEdge"), Some(1));
    }

    #[test]
    fn missing_aumid_selects_nothing() {
        let sessions = aumids(&["MSEdge"]);
        assert_eq!(select_session_index(&sessions, "QQMusic.exe"), None);
        // 不做前缀/子串匹配：只差一个后缀也不算命中。
        assert_eq!(
            select_session_index(&aumids(&["cloudmusic.exe.old"]), "cloudmusic.exe"),
            None
        );
        assert_eq!(
            select_session_index(&aumids(&["cloudmusic"]), "cloudmusic.exe"),
            None
        );
    }

    #[test]
    fn duplicate_aumids_pick_the_first() {
        let sessions = aumids(&["QQMusic.exe", "QQMusic.exe"]);
        assert_eq!(select_session_index(&sessions, "QQMusic.exe"), Some(0));
    }

    #[test]
    fn empty_list_or_blank_target_selects_nothing() {
        assert_eq!(select_session_index(&[], "QQMusic.exe"), None);
        assert_eq!(select_session_index(&aumids(&["QQMusic.exe"]), ""), None);
        assert_eq!(select_session_index(&aumids(&["QQMusic.exe"]), "   "), None);
    }

    #[test]
    fn surrounding_whitespace_is_tolerated_on_both_sides() {
        assert_eq!(
            select_session_index(&aumids(&[" QQMusic.exe "]), "QQMusic.exe"),
            Some(0)
        );
        assert_eq!(
            select_session_index(&aumids(&["QQMusic.exe"]), " qqmusic.exe\t"),
            Some(0)
        );
        assert_eq!(select_session_index(&aumids(&["   "]), "QQMusic.exe"), None);
    }

    #[test]
    fn candidates_are_tried_in_order() {
        let sessions = aumids(&["MSEdge", "com.netease.cloudmusic", "cloudmusic.exe"]);
        // 两个候选都在场时，排在前面（cloudmusic.exe）的优先。
        assert_eq!(
            select_first_session_index(
                &sessions,
                &aumids(&["cloudmusic.exe", "com.netease.cloudmusic"])
            ),
            Some(2)
        );
        assert_eq!(
            select_first_session_index(
                &sessions,
                &aumids(&["com.netease.cloudmusic", "cloudmusic.exe"])
            ),
            Some(1)
        );
        assert_eq!(select_first_session_index(&sessions, &[]), None);
        assert_eq!(
            select_first_session_index(&sessions, &aumids(&["nope"])),
            None
        );
    }
}
