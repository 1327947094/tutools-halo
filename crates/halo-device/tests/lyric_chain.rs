//! 主链接缝测试：**真实适配器 → LyricPipeline → LyricSlot**。
//!
//! 为什么放在 `halo-device` 的集成测试里：这里同时看得见 `halo-core` 的流水线与
//! `halo-device` 的单槽，而 `halo-players` 作为 dev-dependency 提供真实适配器。
//! 洛雪那条 HTTP 链路已在 `halo-players` 自己的 stub 用例里验过，这里不再搭一遍网。
//!
//! 断言的是「缝」而不是各模块内部：换歌会不会把旧行发出去、直给行会不会被时间轴盖掉、
//! 慢写会不会补发过期行、失败退避后会不会重发同一行。

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use halo_core::lyrics::lrc::LrcDocument;
use halo_core::lyrics::pipeline::{LyricPipeline, PipelineOutput, PlaybackInput};
use halo_core::lyrics::timeline::Clock;
use halo_core::playback::PlaybackStatus;
use halo_core::protocol::constants::{TextColor, TextLayout};
use halo_device::lyric_slot::{dispatch, LyricSlot};
use halo_players::base::{PlayerAdapter, PlayerSnapshot, TrackInfo};
use halo_players::demo::{DemoPlayer, DEMO_LRC};

/// 手动推进的假时钟。
#[derive(Debug, Default)]
struct StepClock {
    now_ms: AtomicI64,
}

impl StepClock {
    fn advance_ms(&self, by: i64) {
        self.now_ms.fetch_add(by, Ordering::SeqCst);
    }
}

impl Clock for StepClock {
    fn now_ms(&self) -> i64 {
        self.now_ms.load(Ordering::SeqCst)
    }
}

/// 一条装配好的主链。
struct Chain {
    pipeline: LyricPipeline,
    slot: LyricSlot,
    clock: Arc<StepClock>,
    color: TextColor,
}

impl Chain {
    fn new(layout: TextLayout) -> Self {
        let clock = Arc::new(StepClock::default());
        let pipeline = LyricPipeline::new(
            layout,
            0,
            clock.clone(),
            Box::new(|_, _| None::<LrcDocument>),
        );
        Self {
            pipeline,
            slot: LyricSlot::new(),
            clock,
            color: TextColor::White,
        }
    }

    /// 走一次完整链路：流水线 → 分发 → 单槽。
    fn step(&mut self, input: &PlaybackInput) -> PipelineOutput {
        let output = self.pipeline.update(input);
        dispatch(&output, &self.slot, self.color);
        output
    }

    /// 从真实适配器取一次采样再走链路。
    fn step_adapter(&mut self, adapter: &mut dyn PlayerAdapter) -> PipelineOutput {
        let snapshot = adapter.poll();
        self.step(&PlaybackInput::from(&snapshot))
    }
}

/// 脚本化适配器：按顺序吐快照，最后一份会一直重复。
struct ScriptedPlayer {
    snapshots: Vec<PlayerSnapshot>,
    index: usize,
}

impl ScriptedPlayer {
    fn new(snapshots: Vec<PlayerSnapshot>) -> Self {
        assert!(!snapshots.is_empty());
        Self {
            snapshots,
            index: 0,
        }
    }
}

impl PlayerAdapter for ScriptedPlayer {
    fn id(&self) -> &'static str {
        "scripted"
    }

    fn poll(&mut self) -> PlayerSnapshot {
        let snapshot = self.snapshots[self.index].clone();
        if self.index + 1 < self.snapshots.len() {
            self.index += 1;
        }
        snapshot
    }

    fn play_pause(&mut self) -> bool {
        true
    }

    fn previous(&mut self) -> bool {
        true
    }

    fn next(&mut self) -> bool {
        true
    }

    fn seek(&mut self, _position_ms: u64) -> bool {
        true
    }

    fn close(&mut self) {}
}

fn snapshot(title: &str, position_ms: i64, lrc: &str, lyric_line: &str) -> PlayerSnapshot {
    PlayerSnapshot {
        status: PlaybackStatus::Playing,
        track: TrackInfo {
            title: title.to_string(),
            artist: "歌手".to_string(),
            album: "专辑".to_string(),
            artwork_url: String::new(),
            artwork: None,
        },
        position_ms,
        duration_ms: 210_000,
        rate: 1.0,
        lrc_text: lrc.to_string(),
        lyric_line: lyric_line.to_string(),
        lrc_invalidated: false,
        player_id: "scripted".to_string(),
        error: None,
    }
}

#[test]
fn demo_adapter_reaches_the_slot_with_its_first_line() {
    let mut adapter = DemoPlayer::default();
    let mut chain = Chain::new(TextLayout::VerticalSwitch);

    let output = chain.step_adapter(&mut adapter);
    assert_eq!(output.text, "Tutools-Halo 内置演示");
    assert!(output.reset_line, "首拍视同换歌");

    let pending = chain.slot.take_due(0, true).expect("槽里应当有一行待发");
    assert_eq!(pending.command.text, "Tutools-Halo 内置演示");
    assert_eq!(pending.command.layout, TextLayout::VerticalSwitch);
    assert_eq!(pending.command.color, TextColor::White);

    chain.slot.confirm(&pending);
    assert!(
        chain.slot.take_due(1_000, true).is_none(),
        "同一行确认后不得重发"
    );
}

#[test]
fn slow_write_collapses_to_the_newest_line() {
    let lines: Vec<&str> = DEMO_LRC
        .lines()
        .filter_map(|line| line.split_once(']').map(|(_, text)| text))
        .collect();
    let mut adapter = ScriptedPlayer::new(vec![
        snapshot("歌", 0, DEMO_LRC, ""),
        snapshot("歌", 5_100, DEMO_LRC, ""),
        snapshot("歌", 10_100, DEMO_LRC, ""),
    ]);
    let mut chain = Chain::new(TextLayout::VerticalSwitch);

    // 三次采样之间「HID 一直很慢」，一次都没 confirm
    chain.clock.advance_ms(5_100);
    chain.step_adapter(&mut adapter);
    chain.clock.advance_ms(5_000);
    chain.step_adapter(&mut adapter);
    chain.clock.advance_ms(5_000);
    let output = chain.step_adapter(&mut adapter);

    assert_eq!(output.text, lines[2], "应当推进到第三行");
    let pending = chain.slot.take_due(20_000, true).expect("应当有最新一行");
    assert_eq!(
        pending.command.text, lines[2],
        "慢写必须直接追平最新行，而不是补发第一行"
    );
}

#[test]
fn track_change_clears_the_old_line_before_the_new_one_is_sent() {
    let mut adapter = ScriptedPlayer::new(vec![
        snapshot("甲歌", 0, "[00:00.00]甲的歌词", ""),
        snapshot("乙歌", 0, "[00:00.00]乙的歌词", ""),
    ]);
    let mut chain = Chain::new(TextLayout::VerticalSwitch);

    let first = chain.step_adapter(&mut adapter);
    assert_eq!(first.text, "甲的歌词");
    let pending = chain.slot.take_due(0, true).unwrap();
    chain.slot.confirm(&pending);

    let second = chain.step_adapter(&mut adapter);
    assert!(second.reset_line, "换歌必须通知调用方清槽");
    assert_eq!(second.text, "乙的歌词");
    assert_eq!(
        chain.slot.take_due(1_000, true).map(|p| p.command.text),
        Some("乙的歌词".to_string()),
        "换歌后槽里必须是新歌的行"
    );
}

#[test]
fn direct_lyric_line_beats_the_timeline() {
    let mut adapter = ScriptedPlayer::new(vec![snapshot(
        "歌",
        0,
        "[00:00.00]时间轴第一行",
        "播放器直给",
    )]);
    let mut chain = Chain::new(TextLayout::VerticalSwitch);
    let output = chain.step_adapter(&mut adapter);
    assert_eq!(output.text, "播放器直给");
    let key = output.line_key.expect("直给行也必须有 key");
    assert_eq!(key.line_index, -1, "直给行走 -1 哨兵");
}

#[test]
fn a_failed_write_backs_off_then_resends_the_same_line() {
    let mut adapter = ScriptedPlayer::new(vec![snapshot("歌", 0, "[00:00.00]唯一一行", "")]);
    let mut chain = Chain::new(TextLayout::VerticalSwitch);
    chain.step_adapter(&mut adapter);

    let pending = chain.slot.take_due(0, true).unwrap();
    chain.slot.fail(&pending, 0);
    assert!(chain.slot.take_due(100, true).is_none(), "退避期内不得重发");
    let retry = chain.slot.take_due(500, true).expect("0.5 s 后必须重发");
    assert_eq!(retry.command.text, "唯一一行", "重发的还是同一行");
}

#[test]
fn sync_disabled_stops_every_send() {
    let mut adapter = ScriptedPlayer::new(vec![snapshot("歌", 0, "[00:00.00]一行", "")]);
    let mut chain = Chain::new(TextLayout::VerticalSwitch);
    chain.step_adapter(&mut adapter);
    assert!(chain.slot.take_due(0, false).is_none());
    assert!(chain.slot.take_due(0, true).is_some());
}

#[test]
fn no_lyrics_for_three_seconds_asks_to_leave_lyric_mode_once() {
    let mut chain = Chain::new(TextLayout::VerticalSwitch);
    let empty = PlayerSnapshot {
        status: PlaybackStatus::Paused,
        track: TrackInfo::default(),
        ..Default::default()
    };
    let input = PlaybackInput::from(&empty);

    assert!(!chain.step(&input).leave_lyric_mode);
    chain.clock.advance_ms(2_900);
    assert!(!chain.step(&input).leave_lyric_mode, "2.9 s 还不该离开");
    chain.clock.advance_ms(200);
    assert!(chain.step(&input).leave_lyric_mode, "3.1 s 应当请求离开");
    chain.clock.advance_ms(5_000);
    assert!(!chain.step(&input).leave_lyric_mode, "只请求一次");
}
