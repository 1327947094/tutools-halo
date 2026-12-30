//! 歌词页：时间轴预览 + 来源 / 文字效果 / 对齐方式 / 延迟 / 同步。
//!
//! 版面照原版排：左卡「时间轴预览」撑满高度，右卡「歌词来源」一列到底——
//! 来源、效果、对齐、延迟、开关依次向下。文字效果与对齐方式是一组互斥按钮，
//! 效果决定对齐那一行显示什么（静态→四种对齐、滚动→两个方向、上下切换→说明）。
//!
//! 时间轴自动滚动只在**行号变化**时触发，避免和用户手动滚动打架（旧实现的行为保留）。

use eframe::egui;

use halo_core::protocol::constants::TextLayout;
use halo_players::registry::PLAYER_OPTIONS;

use crate::controller::HaloController;
use crate::player_worker::PlayerView;
use crate::ui::pages::page_title;
use crate::ui::theme::{self, colors};
use crate::ui::widgets;

/// 静态布局的四种对齐（原版 STATIC_TEXT_LAYOUT_OPTIONS 的顺序）。
const STATIC_LAYOUTS: [TextLayout; 4] = [
    TextLayout::Left,
    TextLayout::Center,
    TextLayout::Right,
    TextLayout::Stretch,
];

/// 滚动布局的两个方向（原版 SCROLL_TEXT_LAYOUT_OPTIONS 的顺序）。
const SCROLL_LAYOUTS: [TextLayout; 2] =
    [TextLayout::ScrollLeftToRight, TextLayout::ScrollRightToLeft];

const STATIC_LABELS: [&str; 4] = ["左对齐", "居中对齐", "右对齐", "两端对齐"];
const SCROLL_LABELS: [&str; 2] = ["从左向右滚动", "从右向左滚动"];

pub fn show(ui: &mut egui::Ui, controller: &mut HaloController) {
    page_title(ui, "歌词", "");

    let view = controller.player().clone();
    // 两张卡都撑到内容区底部，和原版一样是整页高的卡片。
    let height = ui.available_height().max(360.0);
    widgets::columns(ui, &[7.0, 5.5], theme::PAGE_SPACING, |columns| {
        timeline_card(&mut columns[0], controller, &view, height);
        options_card(&mut columns[1], controller, &view, height);
    });
    if !view.current_text.is_empty() {
        ui.add_space(theme::space::S);
        widgets::section_label(ui, "像素屏预览");
        let layout = TextLayout::parse(&controller.settings().device.text_layout)
            .unwrap_or(TextLayout::Center);
        super::screen::matrix_preview(
            ui,
            &view.current_text,
            controller.draft().text_color,
            layout,
        );
    }
}

fn timeline_card(ui: &mut egui::Ui, controller: &HaloController, view: &PlayerView, height: f32) {
    let mut body = widgets::panel_fixed(ui, height);
    if controller.settings().lyrics.source == "veyrasub" {
        widgets::card_header(&mut body, "VeyraSub 音乐", None);
        body.add_space(theme::space::M);
        if view.player_label != "VeyraSub 音乐" {
            return;
        }
        if let Some(error) = &view.error {
            widgets::hint(&mut body, error);
            return;
        }
        if !view.title.is_empty() {
            widgets::section_label(&mut body, &view.title);
            widgets::hint(&mut body, &view.artist);
            body.add_space(theme::space::M);
        }
        if view.document.lines.is_empty() {
            if !view.current_text.is_empty() {
                body.label(
                    egui::RichText::new(&view.current_text)
                        .size(18.0)
                        .color(colors::TEXT),
                );
            } else if view.playing {
                widgets::hint(&mut body, "暂无歌词");
            } else {
                widgets::hint(&mut body, "已连接，等待音乐…");
            }
            return;
        }
    } else {
        widgets::card_header(&mut body, "时间轴预览", None);
        body.add_space(theme::space::M);
    }

    // 原版的歌词列表自带一块更暗的底，卡片里再嵌一层。
    let list_rect = body.available_rect_before_wrap();
    body.painter()
        .rect_filled(list_rect, egui::Rounding::same(10.0), colors::INK);
    let inner = list_rect.shrink2(egui::vec2(10.0, 8.0));
    let mut list = body.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    list.set_width(inner.width());

    if view.document.lines.is_empty() {
        empty_timeline(&mut list, controller);
        return;
    }

    let auto_scroll_id = egui::Id::new("halo-lyrics-autoscroll");
    let last_index = list.memory(|memory| memory.data.get_temp::<i64>(auto_scroll_id));

    egui::ScrollArea::vertical()
        .max_height(list.available_height())
        .auto_shrink([false, false])
        .show(&mut list, |ui| {
            for (index, line) in view.document.lines.iter().enumerate() {
                let index = index as i64;
                let active = view.line_index == index;
                let (rect, response) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 26.0),
                    egui::Sense::hover(),
                );
                let painter = ui.painter();
                if active {
                    painter.rect_filled(rect, egui::Rounding::same(8.0), colors::RAISED);
                    painter.rect_filled(
                        egui::Rect::from_min_size(
                            egui::pos2(rect.left(), rect.top() + 5.0),
                            egui::vec2(2.0, rect.height() - 10.0),
                        ),
                        egui::Rounding::same(1.0),
                        colors::ACCENT,
                    );
                }
                painter.text(
                    egui::pos2(rect.left() + 12.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    format_time(line.start_ms),
                    theme::number(11.0),
                    if active {
                        colors::ACCENT
                    } else {
                        colors::MUTED
                    },
                );
                let clipped = painter.with_clip_rect(egui::Rect::from_min_max(
                    egui::pos2(rect.left() + 64.0, rect.top()),
                    rect.max,
                ));
                clipped.text(
                    egui::pos2(rect.left() + 64.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    &line.text,
                    theme::body(if active { 14.5 } else { 13.0 }),
                    if active {
                        colors::TEXT
                    } else if index < view.line_index {
                        colors::MUTED
                    } else {
                        colors::SOFT
                    },
                );
                if active && last_index != Some(index) {
                    response.scroll_to_me(Some(egui::Align::Center));
                }
            }
        });

    if last_index != Some(view.line_index) {
        list.memory_mut(|memory| {
            memory.data.insert_temp(auto_scroll_id, view.line_index);
        });
    }
}

fn empty_timeline(ui: &mut egui::Ui, controller: &HaloController) {
    let key = controller.settings().lyrics.source.clone();
    let remaining = ui.available_height();
    ui.add_space((remaining * 0.24).max(0.0));
    ui.vertical_centered(|ui| {
        crate::player_icons::player_mark(ui, &key, 64.0);
        ui.add_space(theme::space::M);
        ui.label(
            egui::RichText::new("还没在播放")
                .size(14.0)
                .color(colors::SOFT),
        );
        ui.add_space(theme::space::XS);
        ui.label(
            egui::RichText::new("打开播放器播放一首歌，或把 .lrc 放进歌词目录")
                .size(12.0)
                .color(colors::MUTED),
        );
    });
}

fn options_card(
    ui: &mut egui::Ui,
    controller: &mut HaloController,
    view: &PlayerView,
    height: f32,
) {
    // 先把设置抄出来，避免闭包里和 &mut controller 抢借用。
    let source_key = controller.settings().lyrics.source.clone();
    let source_label = PLAYER_OPTIONS
        .iter()
        .find(|option| option.key == source_key)
        .map(|option| option.label)
        .unwrap_or("Windows 媒体会话");
    let current =
        TextLayout::parse(&controller.settings().device.text_layout).unwrap_or(TextLayout::Center);
    let sync_enabled = controller.settings().lyrics.sync_enabled;
    let offset_ms = controller.settings().lyrics.offset_ms;
    let manual = controller
        .manual_lrc_path()
        .map(std::path::Path::to_path_buf);
    let manual_error = controller.manual_lrc_error().map(str::to_owned);
    let manual_label = crate::lrc_picker::manual_status(manual.as_deref());

    let mut body = widgets::panel_fixed(ui, height);
    widgets::card_header(&mut body, "歌词来源", None);
    body.add_space(theme::space::M);

    egui::ComboBox::from_id_salt("lyrics-source")
        .selected_text(
            egui::RichText::new(source_label)
                .size(13.0)
                .color(colors::SOFT),
        )
        .width(body.available_width())
        .show_ui(&mut body, |ui| {
            for option in PLAYER_OPTIONS {
                let picked = option.key == source_key;
                if ui.selectable_label(picked, option.label).clicked() {
                    controller.select_player(option.key);
                }
            }
        });

    body.add_space(theme::space::S);
    let live = source_key == "veyrasub";
    if live {
        let id = body
            .id()
            .with(("veyrasub-url", &controller.settings().lyrics.veyrasub_url));
        let mut url = body
            .data(|d| d.get_temp::<String>(id))
            .unwrap_or_else(|| controller.settings().lyrics.veyrasub_url.clone());
        let response = body.add(
            egui::TextEdit::singleline(&mut url)
                .desired_width(f32::INFINITY)
                .hint_text("粘贴 VeyraSub 字幕分享地址"),
        );
        if response.changed() {
            body.data_mut(|d| d.insert_temp(id, url.clone()));
        }
        let valid = halo_players::veyrasub::valid_url(url.trim());
        body.add_enabled_ui(valid, |ui| {
            let enter = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if widgets::wide_primary_button(ui, "应用地址") || (valid && enter) {
                controller.set_subtitle_url(url.trim());
            }
        });
        if !valid && !url.is_empty() {
            widgets::inline_error(&mut body, "请复制完整的 127.0.0.1 字幕接口地址");
        } else {
            widgets::hint(
                &mut body,
                "在 VeyraSub「字幕分享」勾选音乐，开启分享并复制地址",
            );
        }
    } else {
        if widgets::wide_primary_button(&mut body, "选择本地 LRC") {
            // 模态对话框阻塞本帧；取消 / 失败都只是 None，没有任何副作用。
            if let Some(path) = crate::lrc_picker::open_lrc_dialog() {
                let _ = controller.load_manual_lrc(path);
            }
        }
        body.add_space(theme::space::XS);
        body.add_enabled_ui(manual.is_some(), |ui| {
            if widgets::wide_button(ui, "恢复自动匹配") {
                controller.clear_manual_lrc();
            }
        });
        body.add_space(theme::space::XS);
        let status = body.label(
            egui::RichText::new(&manual_label)
                .font(theme::body(12.0))
                .color(colors::SOFT),
        );
        if let Some(path) = &manual {
            status.on_hover_text(path.display().to_string());
        }
    }

    body.add_space(theme::space::L);
    widgets::section_label(&mut body, "文字效果");
    body.add_space(theme::space::XS);
    let effect = Effect::of(current);
    if let Some(picked) = choice_row(
        &mut body,
        &["静态显示", "滚动显示", "上下切换"],
        Some(effect.index()),
    ) {
        controller.set_text_layout(effect.target(picked, current));
    }

    body.add_space(theme::space::L);
    match effect {
        Effect::Static => {
            widgets::section_label(&mut body, "文字对齐方式");
            body.add_space(theme::space::XS);
            let selected = STATIC_LAYOUTS.iter().position(|layout| *layout == current);
            if let Some(picked) = choice_row(&mut body, &STATIC_LABELS, selected) {
                controller.set_text_layout(STATIC_LAYOUTS[picked]);
            }
        }
        Effect::Scroll => {
            widgets::section_label(&mut body, "滚动方向");
            body.add_space(theme::space::XS);
            let selected = SCROLL_LAYOUTS.iter().position(|layout| *layout == current);
            if let Some(picked) = choice_row(&mut body, &SCROLL_LABELS, selected) {
                controller.set_text_layout(SCROLL_LAYOUTS[picked]);
            }
        }
        Effect::Vertical => {
            widgets::section_label(&mut body, "切换动画");
            body.add_space(theme::space::XS);
            widgets::hint(&mut body, "歌词逐句从下向上切换，暂停时保持静态");
        }
    }

    body.add_space(theme::space::L);
    if !live {
        widgets::section_label(&mut body, "歌词延迟");
        body.add_space(theme::space::XS);
        delay_row(&mut body, controller, offset_ms);
    }

    body.add_space(theme::space::L);
    let mut sync = sync_enabled;
    if widgets::checkbox(&mut body, &mut sync, "发送歌词到音响屏幕") {
        controller.set_sync_enabled(sync);
    }

    if live {
        return;
    }
    if let Some(message) = manual_error {
        body.add_space(theme::space::S);
        widgets::inline_error(&mut body, &message);
    }
    if let Some(error) = &view.error {
        body.add_space(theme::space::S);
        widgets::inline_error(&mut body, error);
    }
}

/// 一行等宽的选择按钮：返回被点中的序号。
fn choice_row(ui: &mut egui::Ui, labels: &[&str], selected: Option<usize>) -> Option<usize> {
    if labels.is_empty() {
        return None;
    }
    let gap = 8.0;
    let count = labels.len() as f32;
    let width = ((ui.available_width() - gap * (count - 1.0)) / count).max(40.0);
    let mut picked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (index, label) in labels.iter().enumerate() {
            if widgets::choice_button_sized(ui, label, selected == Some(index), width) {
                picked = Some(index);
            }
        }
    });
    picked
}

/// 延迟步进：−100 / 当前值 / +100，中间的值居中显示。
fn delay_row(ui: &mut egui::Ui, controller: &mut HaloController, offset_ms: i64) {
    let side = 55.0;
    let gap = ui.spacing().item_spacing.x;
    ui.horizontal(|ui| {
        if widgets::button_sized(ui, "−100", side) {
            controller.set_lyric_offset((offset_ms - 100).clamp(-10_000, 10_000));
        }
        let middle = (ui.available_width() - side - 56.0 - gap * 2.0).max(0.0);
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(middle, theme::CONTROL_HEIGHT),
            egui::Sense::hover(),
        );
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            format!("{offset_ms:+} ms"),
            theme::number(12.0),
            colors::ACCENT,
        );
        if widgets::button_sized(ui, "+100", side) {
            controller.set_lyric_offset((offset_ms + 100).clamp(-10_000, 10_000));
        }
        if widgets::button_sized(ui, "归零", 56.0) && offset_ms != 0 {
            controller.set_lyric_offset(0);
        }
    });
}

/// 文字效果的三个档：静态 / 滚动 / 上下切换。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Effect {
    Static,
    Scroll,
    Vertical,
}

impl Effect {
    fn of(layout: TextLayout) -> Self {
        if layout == TextLayout::VerticalSwitch {
            Effect::Vertical
        } else if layout.is_scroll() {
            Effect::Scroll
        } else {
            Effect::Static
        }
    }

    const fn index(self) -> usize {
        match self {
            Effect::Static => 0,
            Effect::Scroll => 1,
            Effect::Vertical => 2,
        }
    }

    /// 切到某个效果时落在哪个布局：当前布局属于这一档就留着，否则用该档的默认值
    /// （静态→居中、滚动→从右向左、上下切换→vertical_switch），和原版一致。
    fn target(self, picked: usize, current: TextLayout) -> TextLayout {
        match picked {
            0 => {
                if current.is_static() {
                    current
                } else {
                    TextLayout::Center
                }
            }
            1 => {
                if current.is_scroll() {
                    current
                } else {
                    TextLayout::ScrollRightToLeft
                }
            }
            _ => TextLayout::VerticalSwitch,
        }
    }
}

fn format_time(milliseconds: i64) -> String {
    let seconds = milliseconds.max(0) / 1000;
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}
