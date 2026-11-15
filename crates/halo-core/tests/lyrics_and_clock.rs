//! LRC 解析与播放时钟（计划 §6.1）。

use std::sync::Arc;

use halo_core::lyrics::lrc::parse_lrc;
use halo_core::lyrics::timeline::{Clock, LyricSynchronizer};
use halo_core::lyrics::normalize_name;

#[derive(Debug, Default)]
struct FakeClock {
    now: parking_lot::Mutex<i64>,
}

impl FakeClock {
    fn set(&self, value: i64) {
        *self.now.lock() = value;
    }
}

impl Clock for FakeClock {
    fn now_ms(&self) -> i64 {
        *self.now.lock()
    }
}

#[test]
fn parses_multiple_timestamps_and_sorts() {
    let doc = parse_lrc("[00:02.00]B\n[00:01.00]A\n[00:01.00]A2");
    assert_eq!(doc.lines.len(), 3);
    assert_eq!(doc.lines[0].text, "A");
    assert_eq!(doc.lines[1].text, "A2");
    assert_eq!(doc.lines[2].text, "B");
    assert_eq!(doc.lines[0].start_ms, 1000);
}

#[test]
fn fraction_is_left_padded_not_decimal() {
    let doc = parse_lrc("[00:01.5]five\n[00:01.50]fifty\n[00:01.500]fivehundred");
    assert_eq!(doc.lines[0].start_ms, 1500);
    assert_eq!(doc.lines[1].start_ms, 1500);
    assert_eq!(doc.lines[2].start_ms, 1500);
}

#[test]
fn metadata_offset_applies_once() {
    let doc = parse_lrc("[offset:-500]\n[00:02.00]line");
    assert_eq!(doc.offset_ms, -500);
    assert_eq!(doc.lines[0].start_ms, 1500);
}

#[test]
fn enhanced_words_strip_timestamps_from_line_text() {
    let doc = parse_lrc("[00:00.00]<00:00.10>你<00:00.60>好");
    assert_eq!(doc.lines[0].text, "你好");
    assert_eq!(doc.lines[0].words.len(), 2);
    assert_eq!(doc.lines[0].words[1].start_ms, 600);
}

#[test]
fn line_index_bisect_behaviour() {
    let doc = parse_lrc("[00:01.00]A\n[00:03.00]B");
    assert_eq!(doc.line_index_at(0, 0), -1);
    assert_eq!(doc.line_index_at(1000, 0), 0);
    assert_eq!(doc.line_index_at(2999, 0), 0);
    assert_eq!(doc.line_index_at(3000, 0), 1);
    assert!(doc.line_at(-1).is_none());
}

#[test]
fn clock_extrapolates_and_clamps_backward_jitter() {
    let clock = Arc::new(FakeClock::default());
    let doc = parse_lrc("[00:00.00]A\n[00:10.00]B");
    let sync = LyricSynchronizer::new(doc, 0, clock.clone());
    clock.set(1000);
    sync.update_playback(1000, 60_000, true, 1.0);
    clock.set(2000);
    let state = sync.state();
    assert_eq!(state.position_ms, 2000);
    assert_eq!(state.line_index, 0);

    // 位置上报回退 100 ms（在 750 容差内）：每次最多回退 20 ms。
    clock.set(3000);
    sync.update_playback(2900, 60_000, true, 1.0);
    let state = sync.state();
    assert!(state.position_ms >= 2980);

    // 暂停直接采信上报值。
    clock.set(4000);
    sync.update_playback(12_000, 60_000, false, 1.0);
    let state = sync.state();
    assert_eq!(state.position_ms, 12_000);
    assert_eq!(state.line_index, 1);
}

#[test]
fn clock_follows_forward_and_backward_seeks_while_playing() {
    let clock = Arc::new(FakeClock::default());
    let doc = parse_lrc("[00:00.00]A\n[00:10.00]B\n[01:00.00]C");
    let sync = LyricSynchronizer::new(doc, 0, clock.clone());
    clock.set(0);
    sync.update_playback(0, 120_000, true, 1.0);
    clock.set(3_000);
    sync.update_playback(3_000, 120_000, true, 1.0);
    assert_eq!(sync.state().position_ms, 3_000);

    // 向前拖动到 60 s：不能被「继续外推」吞掉。
    clock.set(3_500);
    sync.update_playback(60_000, 120_000, true, 1.0);
    assert_eq!(sync.state().position_ms, 60_000);
    assert_eq!(sync.state().line_index, 2);

    // 再向后拖动到 5 s：外推值不可信，直接采信上报值。
    clock.set(4_000);
    sync.update_playback(5_000, 120_000, true, 1.0);
    assert_eq!(sync.state().position_ms, 5_000);
    assert_eq!(sync.state().line_index, 0);
}

#[test]
fn offset_is_clamped_to_ten_seconds() {
    let clock = Arc::new(FakeClock::default());
    let doc = parse_lrc("[00:00.00]A\n[00:10.00]B");
    let sync = LyricSynchronizer::new(doc, 50_000, clock.clone());
    clock.set(0);
    sync.update_playback(0, 0, false, 1.0);
    // 50000 被夹到 10000：0 + 10000 仍未到第二行（10000 <= 10000 → index 1）。
    assert_eq!(sync.state().line_index, 1);
}

#[test]
fn normalize_name_drops_punctuation_and_width() {
    assert_eq!(normalize_name("周杰伦 - 晴天 (Live)"), "周杰伦晴天live");
    assert_eq!(normalize_name("Ｍｒ．Ｈａｌｏ"), "mrhalo");
}
