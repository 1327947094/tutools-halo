//! 洛雪音乐适配器：唯一纯 HTTP 的播放器（LX Music 本地 Open API）。
//!
//! 依据 `reports/spec_players.md` §8 逐条移植：
//! - 状态 `GET /status?filter=<field list>`，字段串逐字取自原版常量；
//! - 歌词 `GET /lyric-all` → `dict['lyric']`，**同一首歌也每 2~3 s 重刷**
//!   （洛雪可能在状态事件之后才发布歌词或换源），但**空响应绝不覆盖已有非空歌词**；
//! - 控制全是 GET：`/play` `/pause` `/skip-prev` `/skip-next` `/seek?offset=秒`；
//! - `play_pause` 依「上一次采样是否在播」选端点 —— 这就是契约 #1 在本适配器里的形态：
//!   暂停走 `/pause` 而不是靠 toggle 猜；
//! - 单次采样失败时，在 `failure_retention_seconds` 内保留上一份可用样本。

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::base::{PlaybackStatus, PlayerAdapter, PlayerSnapshot, TrackInfo};
use crate::throttle::{monotonic_clock, ClockFn, PollThrottle};

/// 洛雪音乐默认端口（原版 `settings.lyrics.lxmusic_port` 默认值）。
pub const DEFAULT_PORT: u16 = 23330;

/// `/status` 的字段过滤串，逐字取自原版 `_STATUS_FIELDS`。
pub const STATUS_FIELDS: &str =
    "status,name,singer,albumName,picUrl,duration,progress,playbackRate,lyricLineText";

/// 原版 UA（服务端日志里能认出是哪个客户端）。
pub const USER_AGENT: &str = "Tutools-Halo/1.0";

/// 单次 HTTP 超时。本地环回，0.6 s 已很宽松；超时必须短，否则会拖慢 100 ms 的采样节拍。
pub const DEFAULT_TIMEOUT_SECONDS: f64 = 0.6;
/// 状态采样间隔。洛雪明确不建议高频轮询，所以比 controller 的 100 ms 慢一档。
pub const DEFAULT_POLL_INTERVAL_SECONDS: f64 = 0.5;
/// 歌词重刷间隔（原版 clamp 到 2~3 s）。
pub const DEFAULT_LYRIC_REFRESH_SECONDS: f64 = 2.5;
/// 采样失败时保留上一份可用样本的时长。
pub const DEFAULT_FAILURE_RETENTION_SECONDS: f64 = 3.0;
/// 歌词重刷间隔的下限 / 上限（原版 `max(2, min(3, v))`）。
pub const LYRIC_REFRESH_MIN_SECONDS: f64 = 2.0;
pub const LYRIC_REFRESH_MAX_SECONDS: f64 = 3.0;

/// 适配器参数（设置里的端口 + 四个节奏常量）。
#[derive(Debug, Clone, Copy)]
pub struct LxMusicOptions {
    pub port: u16,
    pub timeout_seconds: f64,
    pub poll_interval_seconds: f64,
    pub lyric_refresh_seconds: f64,
    pub failure_retention_seconds: f64,
}

impl Default for LxMusicOptions {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            timeout_seconds: DEFAULT_TIMEOUT_SECONDS,
            poll_interval_seconds: DEFAULT_POLL_INTERVAL_SECONDS,
            lyric_refresh_seconds: DEFAULT_LYRIC_REFRESH_SECONDS,
            failure_retention_seconds: DEFAULT_FAILURE_RETENTION_SECONDS,
        }
    }
}

pub struct LxMusicPlayer {
    options: LxMusicOptions,
    agent: ureq::Agent,
    clock: ClockFn,
    throttle: PollThrottle<PlayerSnapshot>,
    closed: bool,
    /// 上一次成功采样时的 `track_key`：换歌就丢掉上一首的歌词。
    track_key: String,
    lrc_text: String,
    next_lyric_refresh_at: f64,
    last_success_at: f64,
    last: PlayerSnapshot,
}

impl std::fmt::Debug for LxMusicPlayer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LxMusicPlayer")
            .field("port", &self.options.port)
            .field("closed", &self.closed)
            .finish()
    }
}

impl LxMusicPlayer {
    pub fn new(port: u16) -> Self {
        Self::with_options(
            LxMusicOptions {
                port,
                ..Default::default()
            },
            monotonic_clock(),
        )
    }

    pub fn with_options(options: LxMusicOptions, clock: ClockFn) -> Self {
        let timeout = if options.timeout_seconds.is_finite() && options.timeout_seconds > 0.0 {
            options.timeout_seconds
        } else {
            DEFAULT_TIMEOUT_SECONDS
        };
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs_f64(timeout)))
            .build()
            .into();
        let throttle = PollThrottle::new(options.poll_interval_seconds, Arc::clone(&clock));
        Self {
            options,
            agent,
            clock,
            throttle,
            closed: false,
            track_key: String::new(),
            lrc_text: String::new(),
            next_lyric_refresh_at: 0.0,
            last_success_at: f64::NEG_INFINITY,
            last: PlayerSnapshot::default(),
        }
    }

    pub fn port(&self) -> u16 {
        self.options.port
    }

    /// 连接失败文案：与原版逐字一致（含端口号）。
    pub fn connection_hint(&self) -> String {
        format!(
            "未连接洛雪音乐开放 API：请在洛雪音乐“设置 → 其他 → 开放 API”中启用服务，并确认端口为 {}。",
            self.options.port
        )
    }

    fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.options.port)
    }

    fn lyric_refresh_seconds(&self) -> f64 {
        let value = self.options.lyric_refresh_seconds;
        if !value.is_finite() {
            return DEFAULT_LYRIC_REFRESH_SECONDS;
        }
        value.clamp(LYRIC_REFRESH_MIN_SECONDS, LYRIC_REFRESH_MAX_SECONDS)
    }

    /// 发一次 GET，返回响应体文本。
    fn get_text(&self, path: &str) -> Result<String, String> {
        let url = format!("{}{path}", self.base_url());
        let response = self
            .agent
            .get(&url)
            .header("Accept", "application/json")
            .header("User-Agent", USER_AGENT)
            .call()
            .map_err(|err| match err {
                ureq::Error::StatusCode(code) => format!("HTTP {code}"),
                other => other.to_string(),
            })?;
        let mut response = response;
        response
            .body_mut()
            .read_to_string()
            .map_err(|err| format!("读取响应失败：{err}"))
    }

    fn get_json(&self, path: &str) -> Result<Value, String> {
        let text = self.get_text(path)?;
        serde_json::from_str(&text).map_err(|err| format!("响应不是合法 JSON：{err}"))
    }

    /// 控制命令：任何 2xx 视为接受（洛雪这些端点只回 `{"success":true}`）。
    fn control(&mut self, path: &str) -> bool {
        if self.closed {
            return false;
        }
        self.get_text(path).is_ok()
    }

    fn failure_snapshot(&mut self, detail: &str, now: f64) -> PlayerSnapshot {
        let retained = now - self.last_success_at <= self.options.failure_retention_seconds
            && !self.last.track.title.is_empty();
        if retained {
            return self.last.clone();
        }
        PlayerSnapshot::unavailable("lxmusic", format!("{}（{detail}）", self.connection_hint()))
    }

    fn snapshot_from(&self, data: &Value) -> PlayerSnapshot {
        if !data.is_object() {
            return PlayerSnapshot::unavailable("lxmusic", "洛雪音乐返回的不是 JSON 对象");
        }
        let string_of = |key: &str| -> String {
            data.get(key)
                .and_then(|value| value.as_str())
                .unwrap_or_default()
                .to_string()
        };
        let track = TrackInfo {
            title: string_of("name"),
            artist: string_of("singer"),
            album: string_of("albumName"),
            artwork_url: string_of("picUrl"),
            artwork: None,
        };
        let playing = matches!(data.get("status"), Some(Value::Bool(true)))
            || matches!(
                data.get("status").and_then(|value| value.as_str()),
                Some("playing")
            );
        let rate = data
            .get("playbackRate")
            .and_then(|value| value.as_f64())
            .filter(|value| value.is_finite() && *value > 0.0)
            .unwrap_or(1.0);
        PlayerSnapshot {
            status: if track.title.is_empty() {
                // 没有曲目：不报错（否则 UI 会一直挂一条错误），只是没有可显示的行。
                PlaybackStatus::Unavailable
            } else if playing {
                PlaybackStatus::Playing
            } else {
                PlaybackStatus::Paused
            },
            track,
            position_ms: lx_time_to_ms(data.get("progress").and_then(|value| value.as_f64())),
            duration_ms: lx_time_to_ms(data.get("duration").and_then(|value| value.as_f64())),
            rate,
            lrc_text: self.lrc_text.clone(),
            lyric_line: string_of("lyricLineText"),
            lrc_invalidated: false,
            player_id: "lxmusic".to_string(),
            error: None,
        }
    }

    /// 歌词单独重刷（原版 `_load_lyrics_if_due`）：
    /// 换歌即清空并立刻重取；同一首歌也按 2~3 s 重刷；空响应不覆盖旧歌词。
    fn refresh_lyrics(&mut self, now: f64, snapshot: &PlayerSnapshot) {
        let key = snapshot.track_key();
        if key != self.track_key {
            self.track_key = key;
            self.lrc_text.clear();
            self.next_lyric_refresh_at = 0.0;
        }
        if snapshot.track.title.is_empty() {
            return;
        }
        if now < self.next_lyric_refresh_at {
            return;
        }
        self.next_lyric_refresh_at = now + self.lyric_refresh_seconds();
        if let Ok(data) = self.get_json("/lyric-all") {
            let lyric = data
                .get("lyric")
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            if !lyric.is_empty() {
                self.lrc_text = lyric.to_string();
            }
        }
    }
}

/// 洛雪 `/status` 的 `duration` / `progress` 按**毫秒**处理（spec §8）。
///
/// 单独做成函数而不是到处 `as i64`：本机没有运行洛雪，这一条是「读规格」而不是实测，
/// 万一实测是秒，只改这个函数（改成 `value * 1000.0`）即可，不必翻遍调用点。
fn lx_time_to_ms(value: Option<f64>) -> i64 {
    match value {
        Some(value) if value.is_finite() && value > 0.0 => value as i64,
        _ => 0,
    }
}

impl PlayerAdapter for LxMusicPlayer {
    fn id(&self) -> &'static str {
        "lxmusic"
    }

    fn poll(&mut self) -> PlayerSnapshot {
        if self.closed {
            return PlayerSnapshot::unavailable("lxmusic", "洛雪音乐适配器已关闭");
        }
        // 节流期内沿用上一份样本（播放时钟在外层外推，不必每 100 ms 都打 HTTP）。
        if !self.throttle.due() {
            if let Some(snapshot) = self.throttle.current() {
                self.last = snapshot;
            }
            return self.last.clone();
        }

        let now = (self.clock)();
        let path = format!("/status?filter={STATUS_FIELDS}");
        // HTTP 失败才算「不可用」并退避（洛雪没开时别每 0.5 s 打一次连接）；
        // 请求成功但暂无曲目（snapshot 为 Unavailable）不退避，换歌要能立刻发现。
        // 注意 failure_snapshot 在保留期内会返回上一份可用样本，状态不是
        // Unavailable，所以这里必须按请求成败判定、不能看 snapshot.status。
        let (snapshot, reachable) = match self.get_json(&path) {
            Ok(data) => {
                let mut snapshot = self.snapshot_from(&data);
                self.last_success_at = now;
                self.refresh_lyrics(now, &snapshot);
                snapshot.lrc_text.clone_from(&self.lrc_text);
                (snapshot, true)
            }
            Err(detail) => (self.failure_snapshot(&detail, now), false),
        };
        if reachable {
            self.throttle.store(snapshot.clone());
        } else {
            self.throttle.store_unavailable(snapshot.clone());
        }
        self.last = snapshot.clone();
        snapshot
    }

    /// 依「上一次采样是否在播」选端点：这是本适配器对契约 #1 的兑现方式。
    fn play_pause(&mut self) -> bool {
        let path = if self.last.status.is_playing() {
            "/pause"
        } else {
            "/play"
        };
        self.control(path)
    }

    fn pause(&mut self) -> bool {
        self.control("/pause")
    }

    fn previous(&mut self) -> bool {
        self.control("/skip-prev")
    }

    fn next(&mut self) -> bool {
        self.control("/skip-next")
    }

    fn seek(&mut self, position_ms: u64) -> bool {
        let seconds = position_ms as f64 / 1000.0;
        self.control(&format!("/seek?offset={seconds:.3}"))
    }

    fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.throttle.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
    use std::thread::JoinHandle;

    /// 本地 stub HTTP 服务：按请求路径前缀回复固定 JSON，并记录收到的路径。
    type Routes = Arc<parking_lot::Mutex<Vec<(&'static str, String)>>>;

    struct StubServer {
        port: u16,
        paths: Arc<parking_lot::Mutex<Vec<String>>>,
        routes: Routes,
        stop: Arc<AtomicBool>,
        handle: Option<JoinHandle<()>>,
    }

    impl StubServer {
        fn start(routes: Vec<(&'static str, String)>) -> Self {
            let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind stub server");
            let port = listener.local_addr().unwrap().port();
            listener.set_nonblocking(true).unwrap();
            let paths = Arc::new(parking_lot::Mutex::new(Vec::new()));
            let routes: Routes = Arc::new(parking_lot::Mutex::new(routes));
            let stop = Arc::new(AtomicBool::new(false));

            let worker_paths = Arc::clone(&paths);
            let worker_routes = Arc::clone(&routes);
            let worker_stop = Arc::clone(&stop);
            let handle = std::thread::spawn(move || {
                while !worker_stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => serve_one(stream, &worker_routes, &worker_paths),
                        Err(_) => std::thread::sleep(std::time::Duration::from_millis(2)),
                    }
                }
            });
            Self {
                port,
                paths,
                routes,
                stop,
                handle: Some(handle),
            }
        }

        fn paths(&self) -> Vec<String> {
            self.paths.lock().clone()
        }

        /// 换掉某个前缀的响应体（模拟「换歌 / 歌词晚到 / 歌词变空」）。
        fn set_body(&self, prefix: &'static str, body: String) {
            let mut routes = self.routes.lock();
            if let Some(entry) = routes.iter_mut().find(|(route, _)| *route == prefix) {
                entry.1 = body;
            } else {
                routes.push((prefix, body));
            }
        }
    }

    impl Drop for StubServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            // 踢一下 accept，让非阻塞循环尽快退出。
            let _ = TcpStream::connect(("127.0.0.1", self.port));
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn serve_one(
        mut stream: TcpStream,
        routes: &Routes,
        paths: &Arc<parking_lot::Mutex<Vec<String>>>,
    ) {
        // 监听 socket 是非阻塞的；Windows 上 accept 出来的连接会继承该模式，
        // 请求字节还没到时 read_line 会立刻返回 WouldBlock，测试夹具因此随机失败。
        let _ = stream.set_nonblocking(false);
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut request_line = String::new();
        if reader.read_line(&mut request_line).is_err() {
            return;
        }
        let path = request_line
            .split_whitespace()
            .nth(1)
            .unwrap_or("/")
            .to_string();
        paths.lock().push(path.clone());
        // 读掉请求头
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() || line == "\r\n" || line.is_empty() {
                break;
            }
        }
        let body = routes
            .lock()
            .iter()
            .find(|(prefix, _)| path.starts_with(prefix))
            .map(|(_, body)| body.clone())
            .unwrap_or_else(|| "{}".to_string());
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(response.as_bytes());
        let _ = stream.flush();
    }

    /// 手动推进的假时钟（秒）。
    struct FakeClock(Arc<AtomicI64>);

    impl FakeClock {
        fn new() -> (Arc<Self>, ClockFn) {
            let millis = Arc::new(AtomicI64::new(0));
            let handle = Arc::clone(&millis);
            let clock: ClockFn = Arc::new(move || handle.load(Ordering::SeqCst) as f64 / 1000.0);
            (Arc::new(Self(millis)), clock)
        }

        fn advance_ms(&self, by: i64) {
            self.0.fetch_add(by, Ordering::SeqCst);
        }
    }

    fn status_body(name: &str, playing: bool) -> String {
        format!(
            r#"{{"status":{playing},"name":"{name}","singer":"歌手","albumName":"专辑","picUrl":"http://x/y.png","duration":210000,"progress":5000,"playbackRate":1.0,"lyricLineText":""}}"#
        )
    }

    struct Fixture {
        server: StubServer,
        clock: Arc<FakeClock>,
        player: LxMusicPlayer,
    }

    fn fixture(routes: Vec<(&'static str, String)>) -> Fixture {
        let server = StubServer::start(routes);
        let (clock, clock_fn) = FakeClock::new();
        let player = LxMusicPlayer::with_options(
            LxMusicOptions {
                port: server.port,
                // 仅测试夹具：并行跑满用例时本机回环偶发排队，1 s 会抖动。
                timeout_seconds: 5.0,
                poll_interval_seconds: 0.1,
                lyric_refresh_seconds: 2.0,
                failure_retention_seconds: 3.0,
            },
            clock_fn,
        );
        Fixture {
            server,
            clock,
            player,
        }
    }

    #[test]
    fn status_is_parsed_into_a_snapshot() {
        let mut fixture = fixture(vec![("/status", status_body("歌名", true))]);
        let snapshot = fixture.player.poll();
        assert_eq!(snapshot.player_id, "lxmusic");
        assert_eq!(snapshot.track.title, "歌名");
        assert_eq!(snapshot.track.artist, "歌手");
        assert_eq!(snapshot.track.album, "专辑");
        assert_eq!(snapshot.track.artwork_url, "http://x/y.png");
        assert_eq!(snapshot.duration_ms, 210_000);
        assert_eq!(snapshot.position_ms, 5_000);
        assert_eq!(snapshot.status, PlaybackStatus::Playing);
        assert_eq!(snapshot.rate, 1.0);
        assert!(snapshot.error.is_none());
        // 字段过滤串必须逐字原版
        assert!(fixture.server.paths()[0].contains(STATUS_FIELDS));
    }

    /// 同一个适配器：先拿到歌词 → 歌词端返回空 → 旧歌词必须留着；
    /// 再换歌（name 变）→ 旧歌词必须立刻丢掉。
    #[test]
    fn lyric_all_fills_lrc_never_leaks_empty_and_resets_on_track_change() {
        let mut fixture = fixture(vec![
            ("/lyric-all", r#"{"lyric":"[00:00.00]第一行"}"#.to_string()),
            ("/status", status_body("歌名", true)),
        ]);
        let first = fixture.player.poll();
        assert!(first.lrc_text.contains("第一行"), "首次必须把歌词取回来");

        fixture
            .server
            .set_body("/lyric-all", r#"{"lyric":""}"#.to_string());
        fixture.clock.advance_ms(2_500);
        let second = fixture.player.poll();
        assert!(
            second.lrc_text.contains("第一行"),
            "空歌词响应绝不能覆盖已有歌词，实得：{}",
            second.lrc_text
        );

        // 换歌：旧歌词必须清掉（同一首歌也重刷，但跨歌不能串）
        fixture
            .server
            .set_body("/status", status_body("另一首", true));
        fixture.clock.advance_ms(2_500);
        let third = fixture.player.poll();
        assert_eq!(third.track.title, "另一首");
        assert!(
            !third.lrc_text.contains("第一行"),
            "换歌后不得残留上一首的歌词，实得：{}",
            third.lrc_text
        );
    }

    #[test]
    fn pause_uses_the_pause_endpoint_and_play_pause_follows_last_state() {
        let mut fixture = fixture(vec![
            ("/status", status_body("歌名", true)),
            ("/pause", r#"{"success":true}"#.to_string()),
            ("/play", r#"{"success":true}"#.to_string()),
        ]);
        fixture.player.poll();
        assert!(fixture.player.pause());
        assert!(
            fixture.server.paths().iter().any(|path| path == "/pause"),
            "pause() 必须直接打 /pause"
        );

        // 上次采样是「在播」→ play_pause 应该请求暂停
        assert!(fixture.player.play_pause());
        let paths = fixture.server.paths();
        assert_eq!(
            paths
                .iter()
                .filter(|path| path.as_str() == "/pause")
                .count(),
            2
        );
        assert!(!paths.iter().any(|path| path.as_str() == "/play"));
    }

    #[test]
    fn controls_hit_the_expected_endpoints() {
        let mut fixture = fixture(vec![
            ("/status", status_body("歌名", true)),
            ("/skip-prev", r#"{"success":true}"#.to_string()),
            ("/skip-next", r#"{"success":true}"#.to_string()),
            ("/seek", r#"{"success":true}"#.to_string()),
        ]);
        fixture.player.poll();
        assert!(fixture.player.previous());
        assert!(fixture.player.next());
        assert!(fixture.player.seek(12_345));
        let paths = fixture.server.paths();
        assert!(paths.iter().any(|path| path == "/skip-prev"));
        assert!(paths.iter().any(|path| path == "/skip-next"));
        assert!(paths
            .iter()
            .any(|path| path.starts_with("/seek?offset=12.345")));
    }

    #[test]
    fn a_failure_retains_the_previous_sample_then_expires() {
        let mut fixture = fixture(vec![("/status", status_body("歌名", true))]);
        let good = fixture.player.poll();
        assert_eq!(good.track.title, "歌名");

        // 端口消失 → 采样失败，但在保留窗口内仍返回上一份可用样本
        let port = fixture.player.options.port;
        drop(fixture.server);
        fixture.player.options.port = port;
        fixture.clock.advance_ms(100);
        let retained = fixture.player.poll();
        assert_eq!(retained.track.title, "歌名", "保留窗口内必须沿用旧样本");

        // 超出保留窗口 → 变成不可用，并且错误里带端口号
        fixture.clock.advance_ms(5_000);
        let expired = fixture.player.poll();
        assert_eq!(expired.status, PlaybackStatus::Unavailable);
        let message = expired.error.unwrap_or_default();
        assert!(
            message.contains(&port.to_string()),
            "错误文案要带端口：{message}"
        );
        assert!(message.contains("开放 API"));
    }

    #[test]
    fn no_track_yields_unavailable_without_an_error() {
        let mut fixture = fixture(vec![(
            "/status",
            r#"{"status":false,"name":"","singer":"","albumName":"","picUrl":"","duration":0,"progress":0,"playbackRate":1.0,"lyricLineText":""}"#.to_string(),
        )]);
        let snapshot = fixture.player.poll();
        assert_eq!(snapshot.status, PlaybackStatus::Unavailable);
        assert!(snapshot.track.title.is_empty());
        assert!(snapshot.error.is_none(), "没歌不该报错");
    }

    #[test]
    fn close_makes_every_command_fail_and_poll_reports_closed() {
        let mut fixture = fixture(vec![("/status", status_body("歌名", true))]);
        fixture.player.close();
        assert!(!fixture.player.pause());
        assert!(!fixture.player.play_pause());
        let snapshot = fixture.player.poll();
        assert_eq!(snapshot.status, PlaybackStatus::Unavailable);
        assert!(snapshot
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("已关闭"));
    }

    #[test]
    fn throttling_avoids_one_http_call_per_tick() {
        let mut fixture = fixture(vec![("/status", status_body("歌名", true))]);
        for _ in 0..5 {
            fixture.player.poll();
        }
        let calls = fixture
            .server
            .paths()
            .iter()
            .filter(|path| path.starts_with("/status"))
            .count();
        assert_eq!(calls, 1, "节流期内不应重复打 HTTP，实得 {calls} 次");
    }

    #[test]
    fn time_units_are_milliseconds() {
        assert_eq!(lx_time_to_ms(Some(210_000.0)), 210_000);
        assert_eq!(lx_time_to_ms(Some(-1.0)), 0);
        assert_eq!(lx_time_to_ms(None), 0);
        assert_eq!(lx_time_to_ms(Some(f64::INFINITY)), 0);
    }

    #[test]
    fn lyric_refresh_interval_is_clamped_to_two_through_three_seconds() {
        let (_, clock_fn) = FakeClock::new();
        let make = |seconds: f64| {
            LxMusicPlayer::with_options(
                LxMusicOptions {
                    lyric_refresh_seconds: seconds,
                    ..Default::default()
                },
                Arc::clone(&clock_fn),
            )
        };
        assert_eq!(make(0.1).lyric_refresh_seconds(), 2.0);
        assert_eq!(make(99.0).lyric_refresh_seconds(), 3.0);
        assert_eq!(make(2.5).lyric_refresh_seconds(), 2.5);
        assert_eq!(
            make(f64::NAN).lyric_refresh_seconds(),
            DEFAULT_LYRIC_REFRESH_SECONDS
        );
    }
}
