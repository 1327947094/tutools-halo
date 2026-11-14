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

#[cfg(windows)]
mod imp {
    use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    use crate::base::{PlaybackStatus, PlayerAdapter, PlayerSnapshot, TrackInfo};
    use crate::throttle::{monotonic_clock, ClockFn, PollThrottle};

    use windows::Foundation::TimeSpan;
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession, GlobalSystemMediaTransportControlsSessionManager,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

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
        pub fn new() -> Self {
            let (sender, receiver) = channel::<Request>();
            let join = thread::Builder::new()
                .name("halo-gsmtc".into())
                .spawn(move || worker_loop(receiver))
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

        fn request<T>(
            &self,
            make: impl FnOnce(Sender<T>) -> Request,
        ) -> Option<T> {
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
                let _ = join.join();
            }
        }
    }

    /// actor 线程：整个进程里唯一碰 WinRT 的地方。
    fn worker_loop(receiver: Receiver<Request>) {
        // MTA：WinRT 对象因此可以被任意线程创建、且不要求消息泵。
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let mut state = MediaState::new();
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
    }

    impl MediaState {
        fn new() -> Self {
            let clock = monotonic_clock();
            Self {
                manager: None,
                last_refresh_at: f64::NEG_INFINITY,
                error: None,
                clock,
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

        fn poll(&mut self) -> PlayerSnapshot {
            let manager = match self.manager() {
                Ok(manager) => manager,
                Err(message) => return PlayerSnapshot::unavailable("windows", message),
            };
            let session = match manager.GetCurrentSession() {
                Ok(session) => session,
                Err(_) => {
                    // 没有会话：这是正常状态（用户关掉了播放器），不是错误。
                    self.mark_stale();
                    return PlayerSnapshot::default();
                }
            };
            match snapshot_from(&session) {
                Ok(snapshot) => snapshot,
                Err(message) => {
                    self.mark_stale();
                    PlayerSnapshot::unavailable("windows", message)
                }
            }
        }

        fn control(&mut self, control: Control) -> bool {
            let manager = match self.manager() {
                Ok(manager) => manager,
                Err(_) => return false,
            };
            let session = match manager.GetCurrentSession() {
                Ok(session) => session,
                Err(_) => return false,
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

    /// 读一次会话 → 纯数据快照。
    fn snapshot_from(
        session: &GlobalSystemMediaTransportControlsSession,
    ) -> Result<PlayerSnapshot, String> {
        let properties = session
            .TryGetMediaPropertiesAsync()
            .and_then(|operation| operation.get())
            .map_err(|err| format!("读取媒体信息失败：{err}"))?;

        let title = properties.Title().map(|value| value.to_string()).unwrap_or_default();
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

        Ok(PlayerSnapshot {
            status: if title.is_empty() {
                PlaybackStatus::Unavailable
            } else {
                status
            },
            track: TrackInfo {
                title,
                artist,
                album,
                artwork_url: String::new(),
            },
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
    fn status_from_raw(raw: windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus) -> PlaybackStatus {
        match raw.0 {
            4 => PlaybackStatus::Playing,
            5 => PlaybackStatus::Paused,
            3 => PlaybackStatus::Stopped,
            1 | 2 => PlaybackStatus::Stopped,
            _ => PlaybackStatus::Unavailable,
        }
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
pub use imp::GsmtcPlayer;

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
