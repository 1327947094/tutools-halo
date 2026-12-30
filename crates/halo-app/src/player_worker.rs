//! 播放器工作线程：`adapter → LyricPipeline → LyricSlot` 这条主链的唯一实现处。
//!
//! 线程模型（计划 §3.3）：GUI 每帧只读一份 `PlayerView` 快照，播放器轮询与
//! 歌词行计算全在这条线程上；歌词不排队，只覆盖 `LyricSlot` 让设备线程去取。
//! 于是「一次昂贵的适配器读取（HTTP/UIA/WinRT）」永远不会落在 GUI 帧里。

use std::path::PathBuf;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Receiver, RecvTimeoutError, Sender};
use halo_core::lyrics::lrc::LrcDocument;
use halo_core::lyrics::pipeline::{directory_loader, LyricPipeline, PipelineOutput, PlaybackInput};
use halo_core::lyrics::timeline::MonotonicClock;
use halo_core::playback::PlaybackStatus;
use halo_core::protocol::constants::{TextColor, TextLayout};
use halo_device::lyric_slot::{dispatch, LyricSlot};
use halo_players::{registry::create_with_url, PlayerAdapter, PlayerSnapshot};
use parking_lot::Mutex;

use crate::artwork::{ArtworkLoader, ArtworkState};
use crate::device_worker::DeviceCommand;

/// 播放器采样周期（原版 controller `_poll_loop` 的 0.1 s）。
pub const PLAYER_TICK_MS: u64 = 100;

/// 暂停后多久把设备交回默认时钟。
///
/// 原版规格只在「持续无歌词 / 切播放器 / 关同步 / 断开」时离开歌词模式；
/// 用户实测要求暂停也要回到时钟，所以这里加一条延时恢复：短暂暂停
/// （不到 2 s）不动屏幕，避免手滑按到暂停就把歌词顶掉。
pub const PAUSE_RESTORE_DELAY: Duration = Duration::from_secs(2);

/// 创建播放器线程所需的全部设置（一次性传入，线程内不再读设置文件）。
#[derive(Debug, Clone)]
pub struct PlayerConfig {
    pub artwork_mode: String,
    pub artwork_file: String,
    pub key: String,
    pub veyrasub_url: String,
    pub lxmusic_port: u16,
    pub layout: TextLayout,
    pub color: TextColor,
    pub offset_ms: i64,
    pub lrc_directories: Vec<PathBuf>,
}

/// GUI 每帧读一次的快照。`document` 用 `Arc` 共享，换歌时才重新分配。
#[derive(Debug, Clone)]
pub struct PlayerView {
    pub player_label: String,
    pub status: PlaybackStatus,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// F07：当前曲目的封面地址（空表示播放器没给）。
    pub artwork_url: String,
    /// F07：封面状态；由后台线程异步填充，绝不阻塞本线程。
    pub artwork: ArtworkState,
    pub position_ms: i64,
    pub duration_ms: i64,
    pub playing: bool,
    /// 当前该显示的歌词行；空表示没有。
    pub current_text: String,
    /// 预览用的下一行（时间轴来源时才有）。
    pub next_text: String,
    pub line_index: i64,
    pub document: Arc<LrcDocument>,
    pub error: Option<String>,
}

impl Default for PlayerView {
    fn default() -> Self {
        Self {
            player_label: String::new(),
            status: PlaybackStatus::Unavailable,
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            artwork_url: String::new(),
            artwork: ArtworkState::None,
            position_ms: 0,
            duration_ms: 0,
            playing: false,
            current_text: String::new(),
            next_text: String::new(),
            line_index: -1,
            document: Arc::new(LrcDocument::default()),
            error: None,
        }
    }
}

impl PlayerView {
    pub fn has_track(&self) -> bool {
        !self.title.is_empty()
    }

    pub fn display_title(&self) -> &str {
        if self.title.is_empty() {
            "未检测到播放器"
        } else {
            &self.title
        }
    }
}

/// GUI 发往播放器线程的命令。
#[derive(Debug, Clone)]
pub enum PlayerCommand {
    /// 换适配器（设置页 / 歌词页的来源下拉框）。
    Select(String, String),
    SetArtwork(String, String),
    SetLayout(TextLayout),
    /// 颜色通道保留（固件目前不认，见 controller::set_text_color）。
    #[allow(dead_code)]
    SetColor(TextColor),
    SetOffset(i64),
    /// 设置页改歌词目录时使用（本轮设置页仍是静态控件，接线先留着）。
    #[allow(dead_code)]
    SetDirectories(Vec<PathBuf>),
    /// F08：手选 LRC。`(None, None)` = 恢复自动匹配。
    SetManualLrc {
        path: Option<PathBuf>,
        document: Option<LrcDocument>,
    },
    PlayPause,
    Next,
    Previous,
    Seek(u64),
    Shutdown,
}

/// UI 暂停刷新时只保留最新一次采样，避免积压旧歌词和封面。
#[derive(Default)]
struct LatestView(Mutex<Option<(PlayerView, Instant)>>);

impl LatestView {
    fn publish(&self, view: PlayerView) {
        let sampled_at = Instant::now();
        let previous = self.0.lock().replace((view, sampled_at));
        // 最后一份封面或歌词可能较大，在锁外释放。
        drop(previous);
    }
}

/// GUI 侧句柄。
pub struct PlayerClient {
    tx: Sender<PlayerCommand>,
    latest: Arc<LatestView>,
    view: PlayerView,
    view_at: Instant,
    join: Option<JoinHandle<()>>,
}

impl PlayerClient {
    /// 起一条播放器线程。设备未连接时也照常轮询（歌词槽没人消费而已）。
    pub fn spawn(
        config: PlayerConfig,
        slot: Arc<LyricSlot>,
        device: Sender<DeviceCommand>,
    ) -> Self {
        let (cmd_tx, cmd_rx) = unbounded::<PlayerCommand>();
        let latest = Arc::new(LatestView::default());
        let output = latest.clone();
        let join = thread::Builder::new()
            .name("halo-player-worker".into())
            .spawn(move || worker_loop(config, cmd_rx, output, slot, device))
            .ok();
        Self {
            tx: cmd_tx,
            latest,
            view: PlayerView::default(),
            view_at: Instant::now(),
            join,
        }
    }

    pub fn send(&self, command: PlayerCommand) {
        let _ = self.tx.send(command);
    }

    /// 取回最新快照；返回 true 表示有更新（需要重画）。
    pub fn poll(&mut self) -> bool {
        let Some((view, sampled_at)) = self.latest.0.lock().take() else {
            return false;
        };
        self.view = view;
        self.view_at = sampled_at;
        true
    }

    pub fn view(&self) -> &PlayerView {
        &self.view
    }

    /// 快照落地的时刻：进度条在两次采样之间靠它外推，避免 100 ms 一跳。
    pub fn view_at(&self) -> Instant {
        self.view_at
    }

    pub fn select(&self, key: &str, url: &str) {
        self.send(PlayerCommand::Select(key.to_string(), url.to_string()));
    }

    pub fn play_pause(&self) {
        self.send(PlayerCommand::PlayPause);
    }

    pub fn next(&self) {
        self.send(PlayerCommand::Next);
    }

    pub fn previous(&self) {
        self.send(PlayerCommand::Previous);
    }

    pub fn seek(&self, position_ms: u64) {
        self.send(PlayerCommand::Seek(position_ms));
    }

    pub fn set_layout(&self, layout: TextLayout) {
        self.send(PlayerCommand::SetLayout(layout));
    }

    #[allow(dead_code)]
    pub fn set_color(&self, color: TextColor) {
        self.send(PlayerCommand::SetColor(color));
    }

    pub fn set_offset(&self, offset_ms: i64) {
        self.send(PlayerCommand::SetOffset(offset_ms));
    }

    /// 由设置页在歌词目录变化时调用（本轮设置页仍是静态控件）。
    #[allow(dead_code)]
    pub fn set_directories(&self, directories: Vec<PathBuf>) {
        self.send(PlayerCommand::SetDirectories(directories));
    }

    /// F08：手选 / 清空手动歌词文档。只发命令，不重建线程 —— 重建会把 manual 丢掉。
    pub fn set_manual_lrc(&self, path: Option<PathBuf>, document: Option<LrcDocument>) {
        self.send(PlayerCommand::SetManualLrc { path, document });
    }
}

impl Drop for PlayerClient {
    fn drop(&mut self) {
        let _ = self.tx.send(PlayerCommand::Shutdown);
        if let Some(join) = self.join.take() {
            halo_core::shutdown::finish_worker(join, Duration::from_millis(200));
        }
    }
}

fn worker_loop(
    config: PlayerConfig,
    rx: Receiver<PlayerCommand>,
    latest: Arc<LatestView>,
    slot: Arc<LyricSlot>,
    device: Sender<DeviceCommand>,
) {
    let mut worker = PlayerWorker::new(config, slot, device);
    loop {
        match rx.recv_timeout(Duration::from_millis(PLAYER_TICK_MS)) {
            Ok(PlayerCommand::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(command) => worker.apply(command),
            Err(RecvTimeoutError::Timeout) => {}
        }
        latest.publish(worker.tick());
    }
    worker.shutdown();
}

struct PlayerWorker {
    config: PlayerConfig,
    adapter: Box<dyn PlayerAdapter>,
    pipeline: LyricPipeline,
    document: Arc<LrcDocument>,
    slot: Arc<LyricSlot>,
    device: Sender<DeviceCommand>,
    /// 封面：URL 变化时开后台线程，tick 里只做非阻塞收发。
    artwork: ArtworkLoader,
    /// 进入暂停/停止/不可用的起始时刻；恢复播放时清空。
    pause_since: Option<Instant>,
    /// 本轮暂停已经让设备回到默认时钟（避免每 tick 重复发 Leave）。
    pause_restore_done: bool,
}

impl PlayerWorker {
    fn new(config: PlayerConfig, slot: Arc<LyricSlot>, device: Sender<DeviceCommand>) -> Self {
        let adapter = create_with_url(&config.key, config.lxmusic_port, &config.veyrasub_url);
        let pipeline = build_pipeline(&config);
        Self {
            config,
            adapter,
            pipeline,
            document: Arc::new(LrcDocument::default()),
            slot,
            device,
            artwork: ArtworkLoader::new(),
            pause_since: None,
            pause_restore_done: false,
        }
    }

    fn apply(&mut self, command: PlayerCommand) {
        match command {
            PlayerCommand::Select(key, url) => {
                if key == self.config.key && url == self.config.veyrasub_url {
                    return;
                }
                let switching_live = self.config.key == "veyrasub" || key == "veyrasub";
                self.adapter.close();
                self.config.key = key.clone();
                self.adapter = create_with_url(&key, self.config.lxmusic_port, &url);
                self.config.veyrasub_url = url;
                self.document = Arc::default();
                self.pause_restore_done = false;
                self.pause_since = None;
                // 换适配器：作废在途歌词并重新解析文档（等价原版 select_player 的清理）。
                self.slot.invalidate();
                if switching_live {
                    let _ = self.device.send(DeviceCommand::LeaveLyricModeIfIdle);
                    self.pause_restore_done = key == "veyrasub";
                }
                self.pipeline.reset_track_memory();
            }
            PlayerCommand::SetArtwork(mode, file) => {
                self.config.artwork_mode = mode;
                self.config.artwork_file = file;
                self.artwork = ArtworkLoader::new();
            }
            PlayerCommand::SetLayout(layout) => {
                self.config.layout = layout;
                self.pipeline.set_requested_layout(layout);
                // 布局变了必须重发一次「布局 + 文本」（原版 _mark_text_mode_pending）。
                self.slot.mark_layout_dirty();
            }
            PlayerCommand::SetColor(color) => {
                self.config.color = color;
                self.slot.mark_layout_dirty();
            }
            PlayerCommand::SetOffset(offset_ms) => {
                self.config.offset_ms = offset_ms;
                self.pipeline.set_offset(offset_ms);
            }
            PlayerCommand::SetDirectories(directories) => {
                self.config.lrc_directories = directories.clone();
                self.pipeline.set_loader(directory_loader(directories));
            }
            PlayerCommand::SetManualLrc { path, document } => {
                let manual = document.is_some();
                self.pipeline.set_manual_document(path, document);
                if !manual {
                    // 清掉手选后必须重走一次「换歌」：否则旧文档还挂在流水线里，
                    // 目录 / 内嵌歌词要等到下次换曲才回来。reset 只清记忆与时钟，
                    // 不会像重建线程那样丢配置。
                    self.pipeline.reset_track_memory();
                }
            }
            PlayerCommand::PlayPause => {
                self.adapter.play_pause();
            }
            PlayerCommand::Next => {
                self.adapter.next();
            }
            PlayerCommand::Previous => {
                self.adapter.previous();
            }
            PlayerCommand::Seek(position_ms) => {
                if !self.adapter.seek(position_ms) {
                    return;
                }
                // 跳转后必须让时钟重新采信上报值：PlaybackClock 的分支 (c) 对前跳
                // 是「继续外推」，不重置就会一直显示跳转前的位置。
                self.pipeline.synchronizer().reset_playback();
            }
            PlayerCommand::Shutdown => {}
        }
    }

    fn tick(&mut self) -> PlayerView {
        let snapshot = self.adapter.poll();
        if snapshot.player_id == "veyrasub" {
            return self.live_subtitles(snapshot);
        }
        // 封面只在这里收发结果：sync 仅在键变化时开线程，poll 用 try_recv。
        // GSMTC 会给封面字节；其它播放器只给 URL。
        match self.config.artwork_mode.as_str() {
            "off" => self.artwork.sync(""),
            "custom" => self.artwork.sync_file(&self.config.artwork_file),
            _ => match &snapshot.track.artwork {
                Some(bytes) => self
                    .artwork
                    .sync_bytes(&snapshot.track.key(), Arc::clone(bytes)),
                None => self.artwork.sync(&snapshot.track.artwork_url),
            },
        }
        self.artwork.poll();
        let input = to_input(&snapshot);
        let output = self.pipeline.update(&input);
        self.dispatch_lyric(&output, snapshot.status);
        self.build_view(&snapshot, &output)
    }

    // 实时快照以服务端当前行为准，空帧不能回退到本地 LRC 或等待暂停延时。
    fn live_subtitles(&mut self, frame: PlayerSnapshot) -> PlayerView {
        use halo_core::lyrics::pipeline::LineKey;
        use halo_device::lyric_slot::LyricCommand;

        let timeline = self.adapter.live_timeline();
        let line_index = timeline.and_then(|t| t.current).map_or(-1, |i| i as i64);
        if frame.lyric_line.is_empty() {
            if !self.pause_restore_done {
                self.slot.clear();
                let _ = self.device.send(DeviceCommand::LeaveLyricModeIfIdle);
                self.pause_restore_done = true;
            }
        } else {
            self.pause_restore_done = false;
            let text = frame.lyric_line.lines().collect::<Vec<_>>().join("  ");
            let layout = self.config.layout;
            self.slot.submit(LyricCommand {
                key: LineKey {
                    track_key: timeline
                        .map(|t| &t.track_id)
                        .filter(|id| !id.is_empty())
                        .cloned()
                        .unwrap_or_else(|| frame.track_key()),
                    text: text.clone(),
                    line_index,
                    layout,
                },
                text,
                layout,
                duration_ms: timeline.and_then(|t| t.line_duration_ms),
                color: self.config.color,
            });
        }
        PlayerView {
            player_label: player_label("veyrasub"),
            status: frame.status,
            playing: frame.playing(),
            title: frame.track.title,
            artist: frame.track.artist,
            current_text: frame.lyric_line,
            error: frame.error,
            line_index,
            document: timeline.map(|t| t.document.clone()).unwrap_or_default(),
            ..Default::default()
        }
    }

    /// 把流水线的决定落到设备侧。判断逻辑在 `halo_device::lyric_slot::dispatch`，
    /// 这里只负责把「要离开歌词模式」翻译成一条设备命令。
    ///
    /// 暂停恢复：媒体停住但槽里还挂着歌词时，持续 [`PAUSE_RESTORE_DELAY`] 后
    /// 清槽并让设备回到默认时钟；这段时间里不再提交新行（流水线仍会算出当前
    /// 行，但提交上去设备又会进入歌词模式，把刚恢复的时钟顶掉）。恢复播放时
    /// 清槽让同一行立即重发，设备随之重新进入歌词模式。
    fn dispatch_lyric(&mut self, output: &PipelineOutput, status: PlaybackStatus) {
        if status.is_playing() {
            self.pause_since = None;
            if self.pause_restore_done {
                self.pause_restore_done = false;
                self.slot.clear();
            }
        } else {
            // 暂停期间绝不提交歌词：否则流水线每 100 ms 又提交一行，
            // 设备刚恢复的时钟立刻被顶掉。
            let since = *self.pause_since.get_or_insert_with(Instant::now);
            if !self.pause_restore_done {
                let has_lyric = self.slot.has_pending_or_sent();
                // 有歌词时留 2 s 缓冲（手滑按暂停不闪屏）；本来就没歌词
                // （例如启动时播放器就是暂停态）则立刻显式交还时钟。
                if pause_restore_due(has_lyric, since.elapsed()) {
                    self.slot.clear();
                    self.pause_restore_done = true;
                    let _ = self.device.send(DeviceCommand::LeaveLyricModeIfIdle);
                    if has_lyric {
                        log::info!("暂停恢复：已让设备回到默认时钟");
                    }
                }
            }
            return;
        }
        if dispatch(output, &self.slot, self.config.color) {
            let _ = self.device.send(DeviceCommand::LeaveLyricModeIfIdle);
        }
    }

    fn build_view(&mut self, snapshot: &PlayerSnapshot, output: &PipelineOutput) -> PlayerView {
        if output.document_changed {
            if let Some(document) = &output.document {
                self.document = Arc::new(document.clone());
            }
        }
        let next_text = if output
            .line_key
            .as_ref()
            .map(|key| key.line_index)
            .unwrap_or(-1)
            >= 0
        {
            self.document
                .line_at(output.timeline.line_index + 1)
                .map(|line| line.text.clone())
                .unwrap_or_default()
        } else {
            String::new()
        };
        PlayerView {
            player_label: player_label(self.adapter.id()),
            status: snapshot.status,
            title: snapshot.track.title.clone(),
            artist: snapshot.track.artist.clone(),
            album: snapshot.track.album.clone(),
            // 纹理键用加载器当前的键：播放器直接给字节时没有 URL，但封面仍然要画。
            artwork_url: self.artwork.key().to_string(),
            artwork: self.artwork.state().clone(),
            position_ms: output.timeline.position_ms,
            duration_ms: output.timeline.duration_ms,
            playing: output.timeline.playing,
            current_text: output.text.clone(),
            next_text,
            line_index: output.timeline.line_index,
            document: Arc::clone(&self.document),
            error: snapshot.error.clone(),
        }
    }

    /// 退出只释放播放器连接，保持外部播放器当前的播放状态。
    fn shutdown(&mut self) {
        self.adapter.close();
    }
}

/// 暂停后是否该把设备交回默认时钟。
///
/// 有歌词时等满 [`PAUSE_RESTORE_DELAY`]；从未下发过歌词（启动即暂停）
/// 则立即交还，避免设备停在上一轮的歌词画面。
fn pause_restore_due(has_lyric: bool, elapsed: Duration) -> bool {
    !has_lyric || elapsed >= PAUSE_RESTORE_DELAY
}

fn build_pipeline(config: &PlayerConfig) -> LyricPipeline {
    LyricPipeline::new(
        config.layout,
        config.offset_ms,
        Arc::new(MonotonicClock::default()),
        directory_loader(config.lrc_directories.clone()),
    )
}

fn to_input(snapshot: &PlayerSnapshot) -> PlaybackInput {
    // 转换写在 halo-players::base 里（core 不能反过来依赖播放器），这里只调用。
    PlaybackInput::from(snapshot)
}

/// 适配器 id → 界面上显示的名字（与原版 PLAYER_OPTIONS 文案一致）。
pub fn player_label(id: &str) -> String {
    match id {
        "veyrasub" => "VeyraSub 音乐".into(),
        "demo" => "内置演示".to_string(),
        "lxmusic" => "LX Music（洛雪音乐）".to_string(),
        "windows" => "Windows 媒体会话".to_string(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latest_view_slot_keeps_only_the_newest_snapshot() {
        // 旧快照里持有的大文档在覆盖时立即释放，不随积压滞留。
        let slot = LatestView::default();
        let old = Arc::new(LrcDocument::default());
        slot.publish(PlayerView {
            document: old.clone(),
            ..PlayerView::default()
        });
        for title in ["旧", "中", "新"] {
            slot.publish(PlayerView {
                title: title.to_string(),
                ..PlayerView::default()
            });
        }
        assert_eq!(Arc::strong_count(&old), 1);
        let (taken, _) = slot.0.lock().take().expect("槽里应有最新一份");
        assert_eq!(taken.title, "新");
        assert!(slot.0.lock().take().is_none(), "取走后不应再有积压");
    }

    #[test]
    fn veyrasub_clears_device_immediately_and_can_repeat() {
        let mut config = crate::controller::player_config(&Default::default());
        config.key = "veyrasub".into();
        let (tx, rx) = unbounded();
        let mut worker = PlayerWorker::new(config, Default::default(), tx);
        for _ in 0..2 {
            worker.live_subtitles(PlayerSnapshot {
                lyric_line: "甲\n乙".into(),
                status: PlaybackStatus::Playing,
                ..Default::default()
            });
            assert_eq!(worker.slot.desired().unwrap().text, "甲  乙");
            assert!(worker.tick().current_text.is_empty());
            assert!(!worker.slot.has_pending_or_sent());
            assert!(matches!(
                rx.try_recv(),
                Ok(DeviceCommand::LeaveLyricModeIfIdle)
            ));
        }
    }

    #[test]
    fn exit_closes_adapter_without_controlling_playback() {
        struct Playing(Sender<()>);
        impl PlayerAdapter for Playing {
            fn id(&self) -> &'static str {
                "playing"
            }
            fn poll(&mut self) -> PlayerSnapshot {
                unreachable!()
            }
            fn pause(&mut self) -> bool {
                panic!("unexpected pause")
            }
            fn play_pause(&mut self) -> bool {
                panic!("unexpected toggle")
            }
            fn next(&mut self) -> bool {
                unreachable!()
            }
            fn previous(&mut self) -> bool {
                unreachable!()
            }
            fn seek(&mut self, _: u64) -> bool {
                unreachable!()
            }
            fn close(&mut self) {
                self.0.send(()).unwrap();
            }
        }
        let mut config = crate::controller::player_config(&Default::default());
        config.key = "demo".into();
        let mut worker = PlayerWorker::new(config, Default::default(), unbounded().0);
        let (tx, rx) = unbounded();
        worker.adapter = Box::new(Playing(tx));
        worker.shutdown();
        rx.try_recv().unwrap();
    }

    #[test]
    fn stalled_ui_retains_only_the_latest_sample() {
        let latest = Arc::new(LatestView::default());
        let mut client = PlayerClient {
            tx: unbounded().0,
            latest: latest.clone(),
            view: PlayerView::default(),
            view_at: Instant::now(),
            join: None,
        };
        let old = Arc::new(LrcDocument::default());
        latest.publish(PlayerView {
            document: old.clone(),
            ..Default::default()
        });
        latest.publish(PlayerView {
            position_ms: 1234,
            ..Default::default()
        });
        assert_eq!(Arc::strong_count(&old), 1);
        let before_poll = Instant::now();
        assert!(client.poll());
        assert_eq!(client.view.position_ms, 1234);
        assert!(client.view_at <= before_poll);
        assert!(!client.poll());
    }

    #[test]
    fn pause_restore_waits_only_when_a_line_is_on_screen() {
        assert!(
            pause_restore_due(false, Duration::ZERO),
            "启动即暂停应立刻交还时钟"
        );
        assert!(!pause_restore_due(true, Duration::from_millis(1_500)));
        assert!(pause_restore_due(true, PAUSE_RESTORE_DELAY));
    }
}
