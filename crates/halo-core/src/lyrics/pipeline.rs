//! 歌词流水线（纯逻辑，无 Win32 / 无文件系统依赖，可完全单测）。
//!
//! 对照 `reports/spec_lyrics_ui.md` §4.6/§4.7 逐条移植。原版这段逻辑长在
//! `controller._process_snapshot` 里，与 Qt 控件、设备、线程搅在一起；这里把它
//! 抽成「输入一份播放器快照 → 输出当前该显示的那一行」，于是：
//!
//! - 文档优先级、换歌重置、暂停布局降级、无歌词 3 s 去抖都能用纯函数断言；
//! - GUI 线程、设备线程谁都不需要知道这些规则。
//!
//! **文档优先级**（原版注释逐字）：手选 LRC > 本地目录匹配 > 播放器内嵌 LRC > 空文档。
//! 手选存在时屏蔽后三者的一切覆盖。

use std::path::PathBuf;
use std::sync::Arc;

use crate::lyrics::lrc::{parse_lrc, LrcDocument};
use crate::lyrics::provider;
use crate::lyrics::timeline::{Clock, LyricSynchronizer, TimelineState};
use crate::playback::{track_key, PlaybackStatus};
use crate::protocol::constants::TextLayout;

/// 持续无歌词多久才请求「离开歌词模式」（原版 `NO_LYRICS_RESTORE_DELAY = 3`）。
pub const NO_LYRICS_RESTORE_DELAY_SECONDS: f64 = 3.0;

/// 一次播放器采样。字段是 `halo-players::PlayerSnapshot` 的子集，故意做成纯数据：
/// 流水线因此不需要依赖播放器 crate。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlaybackInput {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub position_ms: i64,
    pub duration_ms: i64,
    pub rate: f64,
    pub status: PlaybackStatus,
    /// 播放器给出的整份 LRC 文本。
    pub lrc_text: String,
    /// 播放器直接给出的当前歌词行（非空时优先于时间轴）。
    pub lyric_line: String,
    /// 播放器宣告上一份 LRC 失效。
    pub lrc_invalidated: bool,
}

impl PlaybackInput {
    pub fn track_key(&self) -> String {
        track_key(&self.title, &self.artist, &self.album)
    }
}

/// 歌词行身份：四元组。任一元素变化都会触发一次下发（原版 `line_key`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineKey {
    pub track_key: String,
    pub text: String,
    /// 时间轴行下标；`-1` 是「播放器直给一行」的哨兵值（原版同义）。
    pub line_index: i64,
    pub layout: TextLayout,
}

/// 本地文档加载器。做成注入式是为了单测能完全脱离文件系统。
pub type DocumentLoader = Box<dyn Fn(&str, &str) -> Option<LrcDocument> + Send + Sync>;

/// 基于目录的加载器（生产路径）：归一化匹配 `.lrc` 文件名。
pub fn directory_loader(directories: Vec<PathBuf>) -> DocumentLoader {
    Box::new(move |title: &str, artist: &str| {
        provider::load(title, artist, &directories).map(|(_, document)| document)
    })
}

/// 流水线输出。
#[derive(Debug, Clone, PartialEq)]
pub struct PipelineOutput {
    pub status: PlaybackStatus,
    /// 当前播放位置 / 时长 / 是否在播（含外推）。
    pub timeline: TimelineState,
    /// 当前该显示的歌词行文本；空表示「没有可显示的行」。
    pub text: String,
    /// 这一行在屏幕上该停多久：下一行的起点（末行用曲长）减去本行起点。
    /// 播放器直给的行没有时间轴，给 `None`（分页退化为固定节拍）。
    pub line_duration_ms: Option<i64>,
    pub line_key: Option<LineKey>,
    pub layout: TextLayout,
    /// 文档发生了替换（GUI 的时间轴要重画）。
    pub document_changed: bool,
    /// 替换后的文档（`document_changed` 为真时给出）。
    pub document: Option<LrcDocument>,
    /// 换歌：调用方必须清掉 `last_line_key` / 待发行槽（原版同步做这件事）。
    pub reset_line: bool,
    /// 请求离开歌词模式（持续无歌词 3 s），**只会为真一次**。
    pub leave_lyric_mode: bool,
}

/// 歌词流水线。
pub struct LyricPipeline {
    synchronizer: LyricSynchronizer,
    loader: DocumentLoader,
    manual: Option<LrcDocument>,
    manual_path: Option<PathBuf>,
    document: LrcDocument,
    last_track_key: String,
    last_lrc_text: String,
    no_lyrics_since: Option<f64>,
    no_lyrics_restore_done: bool,
    requested_layout: TextLayout,
    clock: Arc<dyn Clock>,
}

impl LyricPipeline {
    pub fn new(
        requested_layout: TextLayout,
        offset_ms: i64,
        clock: Arc<dyn Clock>,
        loader: DocumentLoader,
    ) -> Self {
        let document = LrcDocument::default();
        Self {
            synchronizer: LyricSynchronizer::new(document.clone(), offset_ms, Arc::clone(&clock)),
            loader,
            manual: None,
            manual_path: None,
            document,
            last_track_key: String::new(),
            last_lrc_text: String::new(),
            no_lyrics_since: None,
            no_lyrics_restore_done: false,
            requested_layout,
            clock,
        }
    }

    /// 换掉本地文档来源（设置页改了歌词目录时用）。
    pub fn set_loader(&mut self, loader: DocumentLoader) {
        self.loader = loader;
        // 下一次采样重新按新目录匹配：清掉「已加载过这份内嵌 LRC」的记忆。
        self.last_lrc_text.clear();
    }

    pub fn set_requested_layout(&mut self, layout: TextLayout) {
        self.requested_layout = layout;
    }

    pub fn requested_layout(&self) -> TextLayout {
        self.requested_layout
    }

    /// 延迟立即生效（原版 `set_offset`：clamp 到 ±10 s 后写同步器）。
    pub fn set_offset(&mut self, offset_ms: i64) {
        self.synchronizer.set_offset(offset_ms);
    }

    /// 手选 LRC：存在时屏蔽「本地匹配 / 内嵌 LRC」两条来源。
    pub fn set_manual_document(&mut self, path: Option<PathBuf>, document: Option<LrcDocument>) {
        self.manual = document;
        self.manual_path = path;
    }

    pub fn manual_path(&self) -> Option<&std::path::Path> {
        self.manual_path.as_deref()
    }

    /// 换播放器适配器后强制重新走一遍「换歌」：清掉换歌记忆与文档、时钟归零。
    ///
    /// 不这么做的话，两台播放器恰好都在放同一首歌时 `track_key` 不变，
    /// 新适配器的内嵌 LRC 就永远不会被采信。
    pub fn reset_track_memory(&mut self) {
        self.last_track_key.clear();
        self.last_lrc_text.clear();
        self.document = LrcDocument::default();
        self.synchronizer.set_document(self.document.clone());
        self.synchronizer.reset_playback();
        self.no_lyrics_since = None;
        self.no_lyrics_restore_done = false;
    }

    pub fn document(&self) -> &LrcDocument {
        &self.document
    }

    pub fn synchronizer(&self) -> &LyricSynchronizer {
        &self.synchronizer
    }

    /// 核心：吃一份播放器采样，产出「现在该显示什么」。
    pub fn update(&mut self, input: &PlaybackInput) -> PipelineOutput {
        let mut document_changed = false;
        let mut reset_line = false;
        let key = input.track_key();

        // ---- 换歌 ----
        if key != self.last_track_key {
            self.last_track_key = key.clone();
            self.synchronizer.reset_playback();
            self.no_lyrics_since = None;
            self.no_lyrics_restore_done = false;
            reset_line = true;
            if self.manual.is_none() {
                self.last_lrc_text.clear();
                let loaded = (self.loader)(&input.title, &input.artist);
                self.document = loaded.unwrap_or_default();
                self.synchronizer.set_document(self.document.clone());
                document_changed = true;
            }
        }

        // ---- 播放器宣告 LRC 失效：只在「当前确有内容」时真清空 ----
        if input.lrc_invalidated
            && self.manual.is_none()
            && (!self.last_lrc_text.is_empty() || !self.document.lines.is_empty())
        {
            self.last_lrc_text.clear();
            self.document = LrcDocument::default();
            self.synchronizer.set_document(self.document.clone());
            document_changed = true;
        }

        // ---- 播放器内嵌 LRC（洛雪 /lyric-all、以后的酷狗 KRC）----
        if !input.lrc_text.is_empty()
            && input.lrc_text != self.last_lrc_text
            && self.manual.is_none()
        {
            self.last_lrc_text.clone_from(&input.lrc_text);
            self.document = parse_lrc(&input.lrc_text);
            self.synchronizer.set_document(self.document.clone());
            document_changed = true;
        }

        // ---- 手选文档永远最后覆盖 ----
        if let Some(manual) = &self.manual {
            self.synchronizer.set_document(manual.clone());
            if document_changed || &self.document != manual {
                self.document = manual.clone();
                document_changed = true;
            }
        }

        let playing = input.status.is_playing();
        self.synchronizer.update_playback(
            input.position_ms,
            input.duration_ms,
            playing,
            normalize_rate(input.rate),
        );
        let timeline = self.synchronizer.state();

        // ---- 当前行：播放器直给优先，否则取时间轴 ----
        let direct = !input.lyric_line.is_empty();
        let text = if direct {
            input.lyric_line.clone()
        } else {
            timeline
                .line
                .as_ref()
                .map(|line| line.text.clone())
                .unwrap_or_default()
        };
        let line_index = if direct { -1 } else { timeline.line_index };
        let layout = effective_layout(self.requested_layout, input.status);
        let line_key = if text.is_empty() {
            None
        } else {
            Some(LineKey {
                track_key: key,
                text: text.clone(),
                line_index,
                layout,
            })
        };

        // ---- 持续无歌词：3 s 后才请求离开歌词模式，且只请求一次 ----
        let mut leave_lyric_mode = false;
        if text.is_empty() && self.document.lines.is_empty() {
            let now_seconds = self.clock.now_ms() as f64 / 1000.0;
            match self.no_lyrics_since {
                None => self.no_lyrics_since = Some(now_seconds),
                Some(since) => {
                    if !self.no_lyrics_restore_done
                        && now_seconds - since >= NO_LYRICS_RESTORE_DELAY_SECONDS
                    {
                        self.no_lyrics_restore_done = true;
                        leave_lyric_mode = true;
                    }
                }
            }
        } else {
            self.no_lyrics_since = None;
            self.no_lyrics_restore_done = false;
        }

        let line_duration_ms = if direct {
            None
        } else {
            self.line_duration_ms(line_index, input.duration_ms)
        };

        PipelineOutput {
            status: input.status,
            timeline,
            text,
            line_duration_ms,
            line_key,
            layout,
            document_changed,
            document: document_changed.then(|| self.document.clone()),
            reset_line,
            leave_lyric_mode,
        }
    }

    /// 这一行在屏幕上该停多久：下一行的起点（末行用曲长）减去本行起点。
    fn line_duration_ms(&self, line_index: i64, track_duration_ms: i64) -> Option<i64> {
        let index = usize::try_from(line_index).ok()?;
        let line = self.document.lines.get(index)?;
        let end = self
            .document
            .lines
            .get(index + 1)
            .map(|next| next.start_ms)
            .filter(|end| *end > line.start_ms)
            .or_else(|| (track_duration_ms > line.start_ms).then_some(track_duration_ms))?;
        Some(end - line.start_ms)
    }
}

fn normalize_rate(rate: f64) -> f64 {
    if rate.is_finite() && rate > 0.0 {
        rate
    } else {
        1.0
    }
}

/// 布局派生（原版 `_lyric_text_layout`）：暂停时滚动/切换类布局退化为居中静态，
/// 否则保持用户选择。布局**只由用户选择决定**，与文本长度无关 ——
/// 这一点在 `protocol::text::resolve_lyric_layout` 的文档里记着（早期按长度自动
/// 降级导致抖动，已改回显式布局）。
pub fn effective_layout(requested: TextLayout, status: PlaybackStatus) -> TextLayout {
    let paused = matches!(status, PlaybackStatus::Paused);
    if paused
        && matches!(
            requested,
            TextLayout::ScrollLeftToRight
                | TextLayout::ScrollRightToLeft
                | TextLayout::VerticalSwitch
        )
    {
        TextLayout::Center
    } else {
        requested
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lyrics::timeline::MonotonicClock;
    use std::sync::atomic::{AtomicI64, Ordering};

    /// 手动推进的毫秒时钟（既能喂流水线的 3 s 去抖，也能喂播放时钟）。
    struct StepClock {
        now_ms: AtomicI64,
    }

    impl StepClock {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                now_ms: AtomicI64::new(0),
            })
        }

        fn advance_ms(&self, by: i64) {
            self.now_ms.fetch_add(by, Ordering::SeqCst);
        }
    }

    impl Clock for StepClock {
        fn now_ms(&self) -> i64 {
            self.now_ms.load(Ordering::SeqCst)
        }
    }

    fn demo_lrc() -> &'static str {
        "[00:00.00]第一行\n[00:05.00]第二行\n[00:10.00]第三行"
    }

    fn pipeline(dirs_loader: DocumentLoader) -> LyricPipeline {
        LyricPipeline::new(TextLayout::Center, 0, StepClock::new(), dirs_loader)
    }

    /// 自带节拍时钟的流水线：PlaybackClock 一律往前外推（原版分支 (c)），
    /// 所以「前跳 6 秒」这种断言必须同时把时钟推到 6 秒，否则外推值仍是 0。
    fn pipeline_with_clock(dirs_loader: DocumentLoader) -> (LyricPipeline, Arc<StepClock>) {
        let clock = StepClock::new();
        let pipeline = LyricPipeline::new(TextLayout::Center, 0, clock.clone(), dirs_loader);
        (pipeline, clock)
    }

    fn empty_loader() -> DocumentLoader {
        Box::new(|_, _| None)
    }

    fn input_at(position_ms: i64) -> PlaybackInput {
        PlaybackInput {
            title: "歌名".into(),
            artist: "歌手".into(),
            album: "专辑".into(),
            position_ms,
            duration_ms: 200_000,
            rate: 1.0,
            status: PlaybackStatus::Playing,
            ..Default::default()
        }
    }

    #[test]
    fn empty_input_has_no_line() {
        let mut p = pipeline(empty_loader());
        let out = p.update(&input_at(0));
        assert!(out.text.is_empty());
        assert!(out.line_key.is_none());
        assert!(out.reset_line, "首次采样视同换歌，必须清行");
    }

    #[test]
    fn line_duration_is_the_gap_to_the_next_line() {
        let (mut p, clock) = pipeline_with_clock(empty_loader());
        let mut input = input_at(0);
        input.lrc_text = demo_lrc().into();
        assert_eq!(
            p.update(&input).line_duration_ms,
            Some(5_000),
            "第一行停 5 秒"
        );

        clock.advance_ms(5_000);
        let mut input = input_at(5_000);
        input.lrc_text = demo_lrc().into();
        assert_eq!(p.update(&input).line_duration_ms, Some(5_000));

        // 末行没有下一行，用曲长收尾。
        clock.advance_ms(5_000);
        let mut input = input_at(10_000);
        input.lrc_text = demo_lrc().into();
        let third = p.update(&input);
        assert_eq!(third.text, "第三行");
        assert_eq!(third.line_duration_ms, Some(190_000));
    }

    #[test]
    fn a_player_supplied_line_has_no_duration() {
        let mut p = pipeline(empty_loader());
        let mut input = input_at(0);
        input.lyric_line = "播放器直给".into();
        let out = p.update(&input);
        assert_eq!(out.line_duration_ms, None, "没有时间轴就别猜");
    }

    #[test]
    fn embedded_lrc_is_parsed_and_line_follows_position() {
        let (mut p, clock) = pipeline_with_clock(empty_loader());
        let mut input = input_at(0);
        input.lrc_text = demo_lrc().into();
        let first = p.update(&input);
        assert!(first.document_changed);
        assert_eq!(first.text, "第一行");

        clock.advance_ms(6_000);
        let mut input = input_at(6_000);
        input.lrc_text = demo_lrc().into();
        let second = p.update(&input);
        assert!(!second.document_changed, "同一份内嵌 LRC 不该重复解析");
        assert_eq!(second.text, "第二行");
        assert_eq!(second.line_key.unwrap().line_index, 1);
    }

    #[test]
    fn lrc_invalidated_clears_only_when_content_exists() {
        let mut p = pipeline(empty_loader());
        let mut input = input_at(0);
        input.lrc_text = demo_lrc().into();
        p.update(&input);

        // 空文档时宣告失效：不该产生一次「清空」
        let mut empty = input_at(0);
        empty.lrc_invalidated = true;
        let out = p.update(&empty);
        assert!(out.document_changed, "有内容时清空算变更");

        // 现在文档已空，再宣告失效不该再变更
        let out = p.update(&empty);
        assert!(!out.document_changed, "空文档重复失效不该刷屏");
    }

    #[test]
    fn track_change_resets_line_and_reloads_document() {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let loader: DocumentLoader = Box::new(move |_, _| {
            counter.fetch_add(1, Ordering::SeqCst);
            Some(parse_lrc("[00:00.00]本地第一行\n[00:20.00]本地第二行"))
        });
        let mut p = pipeline(loader);

        let first = p.update(&input_at(0));
        assert!(first.reset_line);
        assert_eq!(first.text, "本地第一行");

        let mut other = input_at(0);
        other.title = "另一首".into();
        let second = p.update(&other);
        assert!(second.reset_line, "换歌必须让调用方清掉待发行");
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn direct_lyric_line_wins_and_uses_minus_one_sentinel() {
        let mut p = pipeline(empty_loader());
        let mut input = input_at(0);
        input.lrc_text = demo_lrc().into();
        input.lyric_line = "播放器直给".into();
        let out = p.update(&input);
        assert_eq!(out.text, "播放器直给");
        assert_eq!(out.line_key.unwrap().line_index, -1);
    }

    #[test]
    fn manual_document_blocks_local_and_embedded() {
        let mut p = pipeline(Box::new(|_, _| Some(parse_lrc("[00:00.00]本地行"))));
        p.set_manual_document(
            Some(PathBuf::from("x.lrc")),
            Some(parse_lrc("[00:00.00]手选行")),
        );
        let mut input = input_at(0);
        input.lrc_text = demo_lrc().into();
        let out = p.update(&input);
        assert_eq!(out.text, "手选行");
        assert_eq!(p.document().lines.len(), 1);
    }

    #[test]
    fn paused_scrolling_layout_degrades_to_center() {
        let mut p = pipeline(empty_loader());
        p.set_requested_layout(TextLayout::VerticalSwitch);
        let mut input = input_at(0);
        input.lrc_text = demo_lrc().into();

        let playing = p.update(&input);
        assert_eq!(playing.layout, TextLayout::VerticalSwitch);

        let mut paused = input;
        paused.status = PlaybackStatus::Paused;
        let out = p.update(&paused);
        assert_eq!(out.layout, TextLayout::Center);
    }

    #[test]
    fn scalar_layouts_are_not_degraded_when_paused() {
        assert_eq!(
            effective_layout(TextLayout::Left, PlaybackStatus::Paused),
            TextLayout::Left
        );
        assert_eq!(
            effective_layout(TextLayout::VerticalSwitch, PlaybackStatus::Unavailable),
            TextLayout::VerticalSwitch
        );
    }

    #[test]
    fn leave_lyric_mode_fires_once_after_three_seconds() {
        let clock = StepClock::new();
        let mut p = LyricPipeline::new(TextLayout::Center, 0, clock.clone(), empty_loader());
        let input = input_at(0);

        p.update(&input);
        clock.advance_ms(2_900);
        assert!(!p.update(&input).leave_lyric_mode, "2.9 s 还不该离开");
        clock.advance_ms(200);
        assert!(p.update(&input).leave_lyric_mode, "3.1 s 应当请求离开");
        clock.advance_ms(5_000);
        assert!(!p.update(&input).leave_lyric_mode, "只请求一次");
    }

    /// 歌词延迟滑杆：+4 s 表示「画面要早 4 秒」，所以位置 1 s 时已应显示 5 s 那一行。
    #[test]
    fn positive_offset_advances_the_line_boundary() {
        let (mut p, clock) = pipeline_with_clock(empty_loader());
        p.set_offset(4_000);
        let mut input = input_at(0);
        input.lrc_text = demo_lrc().into();
        p.update(&input);

        clock.advance_ms(1_000);
        let out = p.update(&input_at(1_000));
        assert_eq!(out.text, "第二行");
        assert_eq!(out.line_key.unwrap().line_index, 1);
    }

    #[test]
    fn rate_falls_back_to_one_for_nan_and_zero() {
        assert_eq!(normalize_rate(f64::NAN), 1.0);
        assert_eq!(normalize_rate(0.0), 1.0);
        assert_eq!(normalize_rate(1.5), 1.5);
    }

    #[test]
    fn reset_track_memory_forces_a_reload_for_the_same_song() {
        let mut p = pipeline(empty_loader());
        let mut input = input_at(0);
        input.lrc_text = demo_lrc().into();
        p.update(&input);

        p.reset_track_memory();
        assert!(p.document().lines.is_empty(), "文档必须被丢掉");
        let out = p.update(&input);
        assert!(out.reset_line, "换适配器后第一拍视同换歌");
        assert!(out.document_changed, "必须重新采信内嵌 LRC");
    }

    #[test]
    fn monotonic_clock_starts_near_zero() {
        let clock = MonotonicClock::default();
        assert!(clock.now_ms() >= 0);
    }
}
