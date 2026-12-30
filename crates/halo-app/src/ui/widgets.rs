//! 组件库：Night Console 的全部可复用控件。
//!
//! 每个控件都自带默认 / hover / focus-visible / active / disabled 状态；
//! 颜色与尺寸全部来自 `theme`，页面里不写字面量（设计方向 §5）。
//! 卡片在 `panel` 内部强制纵向布局 —— 这是 B3（概览卡横向溢出、歌词逐字竖排）的根因修复。

#![allow(dead_code)]

use eframe::egui;

use crate::controller::HaloController;
use crate::ui::theme::{self, colors};
use crate::Page;

/// 状态胶囊的语义色。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chip {
    Online,
    Offline,
    /// 中性状态（暂停、部分完成）：既不是失败也不是行动色。
    Neutral,
    Accent,
    Danger,
}

impl Chip {
    fn color(self) -> egui::Color32 {
        match self {
            Chip::Online => colors::SUCCESS,
            Chip::Offline => colors::MUTED,
            Chip::Neutral => colors::SOFT,
            Chip::Accent => colors::ACCENT,
            Chip::Danger => colors::DANGER,
        }
    }
}

fn text_width(ui: &egui::Ui, text: &str, font: &egui::FontId) -> f32 {
    ui.fonts(|fonts| {
        fonts
            .layout_no_wrap(text.to_owned(), font.clone(), colors::TEXT)
            .size()
            .x
    })
}

fn focus_ring(ui: &egui::Ui, rect: egui::Rect, radius: f32, visible: bool) {
    if !visible {
        return;
    }
    ui.painter().rect_stroke(
        rect.expand(2.0),
        egui::Rounding::same(radius + 2.0),
        egui::Stroke::new(theme::FOCUS_WIDTH, colors::ACCENT),
    );
}

/// 文本宽度测量（页面自定义绘制时用）。
pub fn measure(ui: &egui::Ui, text: &str, font: &egui::FontId) -> f32 {
    text_width(ui, text, font)
}

/// 选择项按钮：未选中是幽灵态，选中是琥珀描边 + 琥珀字。
pub fn choice_button(ui: &mut egui::Ui, label: &str, selected: bool) -> bool {
    let font = theme::body(13.0);
    let width = (text_width(ui, label, &font) + 26.0).max(52.0);
    choice_button_sized(ui, label, selected, width)
}

/// 定宽的选择项按钮：歌词页的「文字效果 / 对齐方式」要让一行按钮等宽铺满。
pub fn choice_button_sized(ui: &mut egui::Ui, label: &str, selected: bool, width: f32) -> bool {
    let font = theme::body(13.0);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 28.0), egui::Sense::click());
    let enabled = ui.is_enabled();
    if response.clicked() {
        response.request_focus();
    }
    let hover =
        ui.ctx()
            .animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.12);
    let painter = ui.painter();
    let stroke = if selected {
        egui::Stroke::new(1.0_f32, colors::ACCENT)
    } else {
        theme::hairline()
    };
    let fill = if selected {
        colors::with_alpha(colors::ACCENT, 18)
    } else {
        egui::Color32::from_rgba_unmultiplied(
            colors::RAISED.r(),
            colors::RAISED.g(),
            colors::RAISED.b(),
            (hover * 255.0) as u8,
        )
    };
    painter.rect_filled(rect, egui::Rounding::same(8.0), fill);
    painter.rect_stroke(rect, egui::Rounding::same(8.0), stroke);
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        font,
        if !enabled {
            colors::TEXT
        } else if selected {
            colors::ACCENT
        } else if hover > 0.5 {
            colors::TEXT
        } else {
            colors::SOFT
        },
    );
    focus_ring(ui, rect, 8.0, response.has_focus());
    response.clicked() && enabled
}

/// 可选卡片：标题 + 一行说明，选中态用 1px 琥珀边 + 左侧 2px 琥珀条。
pub fn selectable_tile(ui: &mut egui::Ui, title: &str, description: &str, selected: bool) -> bool {
    selectable_tile_sized(ui, title, description, selected, 64.0)
}

/// 指定高度的可选卡片（灯光页 3×2 网格用）。
pub fn selectable_tile_sized(
    ui: &mut egui::Ui,
    title: &str,
    description: &str,
    selected: bool,
    height: f32,
) -> bool {
    let width = ui.available_width().max(120.0);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    let enabled = ui.is_enabled();
    if response.clicked() {
        response.request_focus();
    }
    let hover =
        ui.ctx()
            .animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.12);
    let painter = ui.painter();
    let fill = if selected {
        colors::RAISED
    } else {
        egui::Color32::from_rgba_unmultiplied(
            colors::RAISED.r(),
            colors::RAISED.g(),
            colors::RAISED.b(),
            (hover * 255.0) as u8,
        )
    };
    painter.rect_filled(rect, egui::Rounding::same(theme::CONTROL_RADIUS), fill);
    painter.rect_stroke(
        rect,
        egui::Rounding::same(theme::CONTROL_RADIUS),
        if selected {
            egui::Stroke::new(1.0_f32, colors::ACCENT)
        } else {
            theme::hairline()
        },
    );
    if selected {
        painter.rect_filled(
            egui::Rect::from_min_size(
                egui::pos2(rect.left() + 1.0, rect.top() + 10.0),
                egui::vec2(2.0, rect.height() - 20.0),
            ),
            egui::Rounding::same(1.0),
            colors::ACCENT,
        );
    }
    painter.text(
        egui::pos2(rect.left() + 14.0, rect.top() + 16.0),
        egui::Align2::LEFT_CENTER,
        title,
        theme::body(14.0),
        if !enabled {
            colors::MUTED
        } else if selected {
            colors::ACCENT
        } else {
            colors::TEXT
        },
    );
    if !description.is_empty() {
        let clipped = painter.with_clip_rect(rect.shrink(8.0));
        clipped.text(
            egui::pos2(rect.left() + 14.0, rect.top() + 36.0),
            egui::Align2::LEFT_CENTER,
            description,
            theme::body(11.5),
            if enabled { colors::MUTED } else { colors::SOFT },
        );
    }
    focus_ring(ui, rect, theme::CONTROL_RADIUS, response.has_focus());
    response.clicked() && enabled
}

/// 面板：surface 底 + 1px hairline + 16 px 圆角 + 24 px 内边距，内容强制纵向。
///
/// 返回面板矩形，方便页面在下面继续排版。
pub fn panel(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) -> egui::Rect {
    let width = ui.available_width();
    let frame = egui::Frame::none()
        .fill(colors::SURFACE)
        .stroke(theme::hairline())
        .rounding(egui::Rounding::same(theme::CARD_RADIUS))
        .inner_margin(egui::Margin::same(theme::CARD_MARGIN));
    let response = frame.show(ui, |ui| {
        let content_width = (width - theme::CARD_MARGIN * 2.0).max(1.0);
        ui.set_width(content_width);
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), add);
    });
    response.response.rect
}

// ---------------------------------------------------------------------------
// 布局工具：所有分栏 / 网格都必须能用「宽度之和 + 间距 = 可用宽度」算平
// ---------------------------------------------------------------------------

/// 比例分栏的列宽：先扣掉 (n-1) 个 gap，再按 ratios 分配。
///
/// 旧实现是「宽度按 available - gap 算，再用 add_space(gap) 占位」，可 egui 的
/// horizontal 还会在 item 之间自动插 item_spacing：每栏凭空多 8 px，
/// 卡片 Frame 被撑宽，1100 档右边缘被窗口裁掉。
pub fn column_widths(available: f32, ratios: &[f32], gap: f32) -> Vec<f32> {
    if ratios.is_empty() {
        return Vec::new();
    }
    let spacing = gap * (ratios.len() as f32 - 1.0);
    let free = (available - spacing).max(ratios.len() as f32);
    let total: f32 = ratios.iter().sum::<f32>().max(1.0);
    ratios
        .iter()
        .map(|ratio| (free * ratio / total).max(1.0))
        .collect()
}

/// 按比例分栏（概览 / 音效 / 歌词 / 屏幕 / 灯光的 7+5 两栏）。
///
/// 列间距只由 gap 控制：调用方不要再 add_space，宽度已经算进去了。
pub fn columns(ui: &mut egui::Ui, ratios: &[f32], gap: f32, add: impl FnOnce(&mut [egui::Ui])) {
    let available = ui.available_width();
    let widths = column_widths(available, ratios, gap);
    let top_left = ui.cursor().min;
    let mut columns: Vec<egui::Ui> = Vec::with_capacity(widths.len());
    let mut x = top_left.x;
    for width in widths {
        let rect = egui::Rect::from_min_max(
            egui::pos2(x, top_left.y),
            egui::pos2(x + width, ui.max_rect().bottom()),
        );
        let mut column = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        column.set_width(width);
        columns.push(column);
        x += width + gap;
    }
    add(&mut columns[..]);
    let height = columns
        .iter()
        .map(|column| column.min_size().y)
        .fold(0.0_f32, f32::max);
    ui.advance_cursor_after_rect(egui::Rect::from_min_size(
        top_left,
        egui::vec2(available, height),
    ));
}

/// 等宽网格的单元宽度：available 是整行宽度，columns 是列数，gap 是列间距。
pub fn grid_cell_width(available: f32, columns: usize, gap: f32) -> f32 {
    let count = columns.max(1) as f32;
    ((available - gap * (count - 1.0)) / count).max(1.0)
}

/// 画一行等宽单元格（灯光 3×2 效果、灯光 / 屏幕四色块）。
///
/// 单元宽度已经扣掉间距，行内 item_spacing 也设成同一个 gap：
/// 两者叠加同样会撑宽卡片（灯光页右边缘被裁的直接原因）。
pub fn grid_row(
    ui: &mut egui::Ui,
    columns: usize,
    gap: f32,
    height: f32,
    mut cell: impl FnMut(&mut egui::Ui, usize),
) {
    let width = grid_cell_width(ui.available_width(), columns, gap);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for index in 0..columns {
            ui.allocate_ui_with_layout(
                egui::vec2(width, height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| cell(ui, index),
            );
        }
    });
}

/// 面板标题行：左标题 + 右状态胶囊。
pub fn card_header(ui: &mut egui::Ui, title: &str, chip: Option<(&str, Chip)>) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(title)
                .font(theme::body(15.0))
                .color(colors::TEXT),
        );
        if let Some((text, kind)) = chip {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                status_chip(ui, text, kind);
            });
        }
    });
}

/// 状态胶囊：6 px 圆点 + 12 px 文字。
pub fn status_chip(ui: &mut egui::Ui, text: &str, kind: Chip) {
    let font = theme::body(12.0);
    let width = text_width(ui, text, &font) + 30.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 24.0), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, egui::Rounding::same(12.0), colors::RAISED);
    painter.rect_stroke(rect, egui::Rounding::same(12.0), theme::hairline());
    painter.circle_filled(
        egui::pos2(rect.left() + 12.0, rect.center().y),
        3.0,
        kind.color(),
    );
    painter.text(
        egui::pos2(rect.left() + 21.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        font,
        colors::SOFT,
    );
}

/// 分组小标题（12 px muted）。
pub fn section_label(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).size(12.0).color(colors::MUTED));
}

/// 次文字（13 px soft）。
pub fn hint(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).size(13.0).color(colors::SOFT));
}

/// 说明文字（12 px muted，仅非关键信息）。
pub fn muted(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).size(12.0).color(colors::MUTED));
}

/// 1 px 分隔线。
pub fn separator(ui: &mut egui::Ui) {
    ui.add_space(theme::space::S);
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 1.0), egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, egui::Rounding::ZERO, colors::HAIRLINE);
    ui.add_space(theme::space::S);
}

/// 幽灵按钮（默认态）：透明底 + hairline 边，hover 抬起。
pub fn button(ui: &mut egui::Ui, label: &str) -> bool {
    sized_button(ui, label, 0.0, theme::CONTROL_HEIGHT, Kind::Ghost)
}

/// 紧凑幽灵按钮（工具条用）。
pub fn small_button(ui: &mut egui::Ui, label: &str) -> bool {
    sized_button(ui, label, 0.0, 28.0, Kind::Ghost)
}

/// 主按钮：琥珀底 + ink 字，全界面唯一行动色。
pub fn primary_button(ui: &mut egui::Ui, label: &str) -> bool {
    sized_button(ui, label, 0.0, theme::PRIMARY_HEIGHT, Kind::Primary)
}

/// 定宽主按钮（「发送到屏幕」与右侧次按钮同高、成组出现）。
pub fn primary_button_sized(ui: &mut egui::Ui, label: &str, width: f32) -> bool {
    sized_button(ui, label, width, theme::PRIMARY_HEIGHT, Kind::Primary)
}

/// 满宽主按钮：歌词来源卡里「选择本地 LRC」是整行按钮。
pub fn wide_primary_button(ui: &mut egui::Ui, label: &str) -> bool {
    sized_button(
        ui,
        label,
        ui.available_width(),
        theme::PRIMARY_HEIGHT,
        Kind::Primary,
    )
}

/// 满宽幽灵按钮（「恢复自动匹配」与来源按钮同宽）。
pub fn wide_button(ui: &mut egui::Ui, label: &str) -> bool {
    sized_button(
        ui,
        label,
        ui.available_width(),
        theme::CONTROL_HEIGHT,
        Kind::Ghost,
    )
}

/// 定宽幽灵按钮（歌词延迟的 ±100）。
pub fn button_sized(ui: &mut egui::Ui, label: &str, width: f32) -> bool {
    sized_button(ui, label, width, theme::CONTROL_HEIGHT, Kind::Ghost)
}

/// 危险按钮：透明底 + danger 描边/文字。
pub fn danger_button(ui: &mut egui::Ui, label: &str) -> bool {
    sized_button(ui, label, 0.0, theme::CONTROL_HEIGHT, Kind::Danger)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Ghost,
    Primary,
    Danger,
}

fn sized_button(ui: &mut egui::Ui, label: &str, min_width: f32, height: f32, kind: Kind) -> bool {
    let font = theme::body(13.5);
    let width = (text_width(ui, label, &font) + 30.0)
        .max(min_width)
        .max(56.0);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    let enabled = ui.is_enabled();
    if response.clicked() {
        response.request_focus();
    }
    let hover = if enabled {
        ui.ctx()
            .animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.12)
    } else {
        0.0
    };
    let radius = theme::CONTROL_RADIUS;
    let painter = ui.painter();

    match kind {
        Kind::Primary => {
            let fill = if !enabled {
                colors::RAISED
            } else if hover > 0.0 {
                colors::ACCENT.lerp_to_gamma(colors::ACCENT_HOVER, hover)
            } else {
                colors::ACCENT
            };
            painter.rect_filled(rect, egui::Rounding::same(radius), fill);
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                label,
                font,
                if enabled { colors::INK } else { colors::MUTED },
            );
        }
        Kind::Danger => {
            let fill = egui::Color32::from_rgba_unmultiplied(
                colors::DANGER_BG.r(),
                colors::DANGER_BG.g(),
                colors::DANGER_BG.b(),
                (hover * 255.0) as u8,
            );
            painter.rect_filled(rect, egui::Rounding::same(radius), fill);
            painter.rect_stroke(
                rect,
                egui::Rounding::same(radius),
                egui::Stroke::new(
                    1.0_f32,
                    if enabled {
                        colors::DANGER
                    } else {
                        colors::HAIRLINE
                    },
                ),
            );
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                label,
                font,
                if enabled {
                    colors::DANGER
                } else {
                    colors::MUTED
                },
            );
        }
        Kind::Ghost => {
            let fill = egui::Color32::from_rgba_unmultiplied(
                colors::RAISED.r(),
                colors::RAISED.g(),
                colors::RAISED.b(),
                (hover * 255.0) as u8,
            );
            painter.rect_filled(rect, egui::Rounding::same(radius), fill);
            painter.rect_stroke(
                rect,
                egui::Rounding::same(radius),
                egui::Stroke::new(
                    1.0_f32,
                    if !enabled {
                        colors::HAIRLINE
                    } else if hover > 0.5 {
                        colors::HAIRLINE_STRONG
                    } else {
                        colors::HAIRLINE
                    },
                ),
            );
            let color = if !enabled {
                colors::MUTED
            } else if hover > 0.5 {
                colors::TEXT
            } else {
                colors::SOFT
            };
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                label,
                font,
                color,
            );
        }
    }
    focus_ring(ui, rect, radius, response.has_focus());
    response.clicked() && enabled
}

/// 分段选择器：选中段抬起 + 1px 边框，其余透明。
pub fn segmented(ui: &mut egui::Ui, selected: &mut usize, options: &[&str]) -> bool {
    if options.is_empty() {
        return false;
    }
    let font = theme::body(13.0);
    let widths: Vec<f32> = options
        .iter()
        .map(|option| (text_width(ui, option, &font) + 26.0).max(56.0))
        .collect();
    let total = widths.iter().sum::<f32>() + 8.0;
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(total, theme::CONTROL_HEIGHT),
        egui::Sense::hover(),
    );
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        egui::Rounding::same(theme::CONTROL_RADIUS),
        colors::RAISED,
    );
    painter.rect_stroke(
        rect,
        egui::Rounding::same(theme::CONTROL_RADIUS),
        theme::hairline(),
    );
    let inner = rect.shrink(4.0);
    let mut changed = false;
    let mut x = inner.left();
    for (index, option) in options.iter().enumerate() {
        let seg = egui::Rect::from_min_size(
            egui::pos2(x, inner.top()),
            egui::vec2(widths[index], inner.height()),
        );
        let response = ui.interact(seg, ui.id().with(("segment", index)), egui::Sense::click());
        let enabled = ui.is_enabled();
        if response.clicked() && enabled && *selected != index {
            *selected = index;
            changed = true;
        }
        if response.clicked() {
            response.request_focus();
        }
        if *selected == index {
            painter.rect_filled(seg, egui::Rounding::same(7.0), colors::SURFACE);
            painter.rect_stroke(
                seg,
                egui::Rounding::same(7.0),
                egui::Stroke::new(1.0_f32, colors::HAIRLINE_STRONG),
            );
        }
        let color = if !enabled {
            colors::MUTED
        } else if *selected == index {
            colors::ACCENT
        } else if response.hovered() {
            colors::TEXT
        } else {
            colors::SOFT
        };
        painter.text(
            seg.center(),
            egui::Align2::CENTER_CENTER,
            *option,
            font.clone(),
            color,
        );
        focus_ring(ui, seg, 7.0, response.has_focus());
        x += widths[index];
    }
    changed
}

/// 滑动条：4 px 轨道 + 14 px 圆钮，32 px 命中区，键盘左右可调。
pub fn slider(
    ui: &mut egui::Ui,
    value: &mut i64,
    range: std::ops::RangeInclusive<i64>,
    width: f32,
) -> bool {
    let width = width.max(96.0);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, 28.0), egui::Sense::click_and_drag());
    let enabled = ui.is_enabled();
    if response.clicked() {
        response.request_focus();
    }
    let (low, high) = (*range.start(), *range.end());
    let span = (high - low).max(1) as f32;
    let mut changed = false;

    if enabled && (response.clicked() || response.dragged()) {
        if let Some(position) = response.interact_pointer_pos() {
            let t = ((position.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            let next = low + (t * span).round() as i64;
            if next != *value {
                *value = next;
                changed = true;
            }
        }
    }
    if enabled && response.has_focus() {
        let delta = ui.input(|input| {
            let mut delta = 0i64;
            if input.key_pressed(egui::Key::ArrowRight) || input.key_pressed(egui::Key::ArrowUp) {
                delta += 1;
            }
            if input.key_pressed(egui::Key::ArrowLeft) || input.key_pressed(egui::Key::ArrowDown) {
                delta -= 1;
            }
            delta
        });
        if delta != 0 {
            let next = (*value + delta).clamp(low, high);
            if next != *value {
                *value = next;
                changed = true;
            }
        }
    }

    let t = ((*value - low) as f32 / span).clamp(0.0, 1.0);
    let track = egui::Rect::from_center_size(rect.center(), egui::vec2(rect.width(), 4.0));
    let painter = ui.painter();
    painter.rect_filled(track, egui::Rounding::same(2.0), colors::RAISED);
    if t > 0.0 {
        painter.rect_filled(
            egui::Rect::from_min_size(track.min, egui::vec2(track.width() * t, track.height())),
            egui::Rounding::same(2.0),
            if enabled {
                colors::ACCENT
            } else {
                colors::MUTED
            },
        );
    }
    let handle = egui::pos2(track.left() + track.width() * t, track.center().y);
    painter.circle_filled(
        handle,
        7.0,
        if enabled {
            colors::SURFACE
        } else {
            colors::RAISED
        },
    );
    painter.circle_stroke(
        handle,
        7.0,
        egui::Stroke::new(
            2.0_f32,
            if enabled {
                colors::ACCENT
            } else {
                colors::MUTED
            },
        ),
    );
    if enabled && (response.hovered() || response.has_focus()) {
        painter.circle_stroke(
            handle,
            11.0,
            egui::Stroke::new(1.0_f32, colors::with_alpha(colors::ACCENT, 90)),
        );
    }
    focus_ring(ui, rect, 14.0, response.has_focus());
    changed
}

/// 复选框：整行可点，方块与标签同一行居中对齐（B4 修复）。
pub fn checkbox(ui: &mut egui::Ui, checked: &mut bool, label: &str) -> bool {
    let row_height = 28.0;
    let width = ui.available_width().max(theme::CHECKBOX_SIZE + 10.0);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, row_height), egui::Sense::click());
    let enabled = ui.is_enabled();
    if response.clicked() && enabled {
        *checked = !*checked;
        response.request_focus();
        return true;
    }
    if response.clicked() {
        response.request_focus();
    }
    paint_checkbox(ui, rect, *checked, label, enabled, response.hovered());
    focus_ring(
        ui,
        rect.shrink2(egui::vec2(0.0, 2.0)),
        6.0,
        response.has_focus(),
    );
    false
}

/// 复选框的几何：左侧方块 + 右侧标签区（同一行、同一中心线）。
pub fn checkbox_geometry(row: egui::Rect) -> (egui::Rect, egui::Rect) {
    let size = theme::CHECKBOX_SIZE;
    let box_rect = egui::Rect::from_center_size(
        egui::pos2(row.left() + size * 0.5, row.center().y),
        egui::vec2(size, size),
    );
    let label_rect = egui::Rect::from_min_max(
        egui::pos2(box_rect.right() + 10.0, row.top()),
        egui::pos2(row.right(), row.bottom()),
    );
    (box_rect, label_rect)
}

fn paint_checkbox(
    ui: &egui::Ui,
    row: egui::Rect,
    checked: bool,
    label: &str,
    enabled: bool,
    hovered: bool,
) {
    let (box_rect, label_rect) = checkbox_geometry(row);
    let painter = ui.painter();
    let radius = egui::Rounding::same(4.0);
    if checked {
        painter.rect_filled(box_rect, radius, colors::ACCENT);
        painter.text(
            box_rect.center(),
            egui::Align2::CENTER_CENTER,
            "✓",
            theme::body(11.0),
            colors::INK,
        );
    } else {
        painter.rect_filled(box_rect, radius, colors::INK);
        painter.rect_stroke(
            box_rect,
            radius,
            egui::Stroke::new(
                1.0_f32,
                if !enabled {
                    colors::HAIRLINE
                } else if hovered {
                    colors::ACCENT
                } else {
                    colors::HAIRLINE_STRONG
                },
            ),
        );
    }
    painter.text(
        label_rect.left_center(),
        egui::Align2::LEFT_CENTER,
        label,
        theme::body(13.5),
        if !enabled {
            colors::MUTED
        } else if checked {
            colors::TEXT
        } else {
            colors::SOFT
        },
    );
}

/// 开关：36×20 轨道 + 16 px 圆钮。
pub fn switch(ui: &mut egui::Ui, on: &mut bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(36.0, 20.0), egui::Sense::click());
    let enabled = ui.is_enabled();
    if response.clicked() && enabled {
        *on = !*on;
        response.request_focus();
        return true;
    }
    if response.clicked() {
        response.request_focus();
    }
    let t = ui
        .ctx()
        .animate_bool_with_time(response.id.with("on"), *on, 0.12);
    let painter = ui.painter();
    let track = if *on && enabled {
        colors::ACCENT.lerp_to_gamma(colors::ACCENT_HOVER, t * 0.2)
    } else {
        colors::RAISED
    };
    painter.rect_filled(rect, egui::Rounding::same(12.0), track);
    if !*on {
        painter.rect_stroke(rect, egui::Rounding::same(12.0), theme::hairline());
    }
    let knob_x = if *on {
        rect.right() - 10.0
    } else {
        rect.left() + 10.0
    };
    painter.circle_filled(
        egui::pos2(knob_x, rect.center().y),
        8.0,
        if enabled { colors::TEXT } else { colors::MUTED },
    );
    focus_ring(ui, rect, 10.0, response.has_focus());
    false
}

/// 空态：一句标题 + 一句可执行指引。
pub fn empty_state(ui: &mut egui::Ui, title: &str, hint_text: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(theme::space::S);
        ui.label(
            egui::RichText::new(title)
                .font(theme::body(14.0))
                .color(colors::SOFT),
        );
        if !hint_text.is_empty() {
            ui.add_space(2.0);
            ui.label(
                egui::RichText::new(hint_text)
                    .size(12.0)
                    .color(colors::MUTED),
            );
        }
        ui.add_space(theme::space::S);
    });
}

/// 内联错误：danger 左边条 + 文字（错误用文字表达，不只靠颜色）。
pub fn inline_error(ui: &mut egui::Ui, text: &str) {
    let width = ui.available_width().max(80.0);
    let font = theme::body(12.0);
    let lines = (text_width(ui, text, &font) / (width - 24.0))
        .ceil()
        .max(1.0) as usize;
    let height = 12.0 + lines as f32 * 16.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, egui::Rounding::same(6.0), colors::DANGER_BG);
    painter.rect_filled(
        egui::Rect::from_min_size(rect.min, egui::vec2(2.0, rect.height())),
        egui::Rounding::same(1.0),
        colors::DANGER,
    );
    let clipped = painter.with_clip_rect(rect.shrink2(egui::vec2(10.0, 4.0)));
    clipped.text(
        egui::pos2(rect.left() + 10.0, rect.top() + 6.0),
        egui::Align2::LEFT_TOP,
        text,
        font,
        colors::DANGER.lerp_to_gamma(colors::TEXT, 0.35),
    );
}

/// LED 光谱条：30 段，用设备自己的四色调色板；离线熄灭，播放中 1.2 s 轻微呼吸。
pub fn led_strip(ui: &mut egui::Ui, height: f32, connected: bool, playing: bool) {
    let width = ui.available_width().max(80.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        egui::Rounding::same(theme::CARD_RADIUS),
        egui::Color32::from_rgb(0x04, 0x06, 0x09),
    );
    painter.rect_stroke(
        rect,
        egui::Rounding::same(theme::CARD_RADIUS),
        theme::hairline(),
    );

    const LEDS: usize = 30;
    const GAP: f32 = 3.0;
    let inner = rect.shrink2(egui::vec2(14.0, (height * 0.34).max(6.0)));
    let led_width = ((inner.width() - GAP * (LEDS as f32 - 1.0)) / LEDS as f32).max(0.5);
    let breath = if connected && playing {
        let time = ui.input(|input| input.time) as f32;
        0.88 + 0.12 * ((time * std::f32::consts::TAU / 1.2).sin() * 0.5 + 0.5)
    } else {
        1.0
    };

    for index in 0..LEDS {
        let ratio = index as f32 / (LEDS as f32 - 1.0);
        let segment = ((ratio * 3.0) as usize).min(2);
        let local = ratio * 3.0 - segment as f32;
        let mut color =
            colors::LED[segment].lerp_to_gamma(colors::LED[segment + 1], local.clamp(0.0, 1.0));
        if connected {
            color = color.gamma_multiply(breath);
        } else {
            color = colors::HAIRLINE;
        }
        let x = inner.left() + index as f32 * (led_width + GAP);
        painter.rect_filled(
            egui::Rect::from_min_size(
                egui::pos2(x, inner.top()),
                egui::vec2(led_width, inner.height()),
            ),
            egui::Rounding::same(1.5),
            color,
        );
    }
}

/// 定高面板：先占位再画 surface/hairline，内容区固定高度，不随内容撑大。
///
/// 概览页要求「三卡自适应、不出现滚动条」，所以它不能用 `panel`（panel 的高度由
/// 内容决定，内容一高就把页面顶出视口）。这里由调用方给定高度，超出的内容会被裁剪。
pub fn panel_fixed(ui: &mut egui::Ui, height: f32) -> egui::Ui {
    let width = ui.available_width().max(1.0);
    let (outer, _) =
        ui.allocate_exact_size(egui::vec2(width, height.max(1.0)), egui::Sense::hover());
    {
        let painter = ui.painter();
        painter.rect_filled(
            outer,
            egui::Rounding::same(theme::CARD_RADIUS),
            colors::SURFACE,
        );
        painter.rect_stroke(
            outer,
            egui::Rounding::same(theme::CARD_RADIUS),
            theme::hairline(),
        );
    }
    let inner = outer.shrink(theme::CARD_MARGIN);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_width(inner.width());
    child
}

/// 小频谱图标（概览「正在播放」卡右上角），纯装饰。
///
/// 高度给定后按固定权重画 5 根竖条，播放中带轻微呼吸；离线全灰。
pub fn spectrum_glyph(ui: &mut egui::Ui, height: f32, connected: bool, playing: bool) {
    const WEIGHTS: [f32; 5] = [0.34, 0.62, 1.0, 0.52, 0.78];
    let width = 34.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let painter = ui.painter();
    let breath = if playing {
        let time = ui.input(|input| input.time) as f32;
        0.72 + 0.28 * ((time * std::f32::consts::TAU / 1.1).sin() * 0.5 + 0.5)
    } else {
        1.0
    };
    let gap = 3.0;
    let bar = ((rect.width() - gap * (WEIGHTS.len() as f32 - 1.0)) / WEIGHTS.len() as f32).max(1.0);
    for (index, weight) in WEIGHTS.iter().enumerate() {
        let bar_height = (rect.height() * weight).max(3.0);
        let x = rect.left() + index as f32 * (bar + gap);
        let color = if !connected {
            colors::HAIRLINE
        } else if playing {
            colors::SIGNAL.gamma_multiply(breath)
        } else {
            colors::LED[2]
        };
        painter.rect_filled(
            egui::Rect::from_min_size(
                egui::pos2(x, rect.bottom() - bar_height),
                egui::vec2(bar, bar_height),
            ),
            egui::Rounding::same(1.5),
            color,
        );
    }
}

/// LED 均衡器：概览设备卡的设备示意（比 `led_strip` 更接近原版的高低柱）。
///
/// 30 根柱子高度按固定图案起伏，颜色取自设备四色 LED；离线熄灭成 hairline。
pub fn led_equalizer(ui: &mut egui::Ui, height: f32, connected: bool, playing: bool) {
    let width = ui.available_width().max(120.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        egui::Rounding::same(theme::CARD_RADIUS),
        egui::Color32::from_rgb(0x04, 0x06, 0x09),
    );
    painter.rect_stroke(
        rect,
        egui::Rounding::same(theme::CARD_RADIUS),
        theme::hairline(),
    );

    const BARS: usize = 30;
    const GAP: f32 = 2.0;
    let inner = rect.shrink2(egui::vec2(10.0, 12.0));
    let bar_width = ((inner.width() - GAP * (BARS as f32 - 1.0)) / BARS as f32).max(0.5);
    let time = ui.input(|input| input.time) as f32;
    let breath = if connected && playing {
        0.75 + 0.25 * ((time * std::f32::consts::TAU / 1.2).sin() * 0.5 + 0.5)
    } else {
        1.0
    };
    for index in 0..BARS {
        let phase = index as f32 / BARS as f32 * std::f32::consts::TAU;
        let pattern = (phase * 2.0).sin() * 0.28 + (phase * 5.0 + 0.7).sin() * 0.18;
        let energy = if connected && playing {
            (0.55 + pattern + (time * 3.0 + index as f32 * 0.21).sin() * 0.12).clamp(0.22, 1.0)
        } else {
            0.58 + pattern * 0.35
        };
        let bar_height = (inner.height() * energy).clamp(3.0, inner.height());
        let ratio = index as f32 / (BARS as f32 - 1.0);
        let segment = ((ratio * 3.0) as usize).min(2);
        let local = ratio * 3.0 - segment as f32;
        let mut color =
            colors::LED[segment].lerp_to_gamma(colors::LED[segment + 1], local.clamp(0.0, 1.0));
        if !connected {
            color = colors::HAIRLINE;
        } else if playing {
            color = color.gamma_multiply(breath);
        }
        let x = inner.left() + index as f32 * (bar_width + GAP);
        painter.rect_filled(
            egui::Rect::from_min_size(
                egui::pos2(x, inner.bottom() - bar_height),
                egui::vec2(bar_width, bar_height),
            ),
            egui::Rounding::same(1.0),
            color,
        );
    }
    // 原版在均衡器下方还有一条细电平线，这里只画基线，避免变成第二个进度条。
    painter.rect_filled(
        egui::Rect::from_min_size(
            egui::pos2(inner.left(), inner.bottom() + 6.0),
            egui::vec2(inner.width(), 2.0),
        ),
        egui::Rounding::same(1.0),
        colors::HAIRLINE,
    );
}

/// 播放进度：4 px 轨道 + signal 填充，点击/拖拽返回目标毫秒。
pub fn media_progress(ui: &mut egui::Ui, position_ms: i64, duration_ms: i64) -> Option<u64> {
    let width = ui.available_width().max(80.0);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, 20.0), egui::Sense::click_and_drag());
    if response.clicked() {
        response.request_focus();
    }
    let ratio = if duration_ms > 0 {
        (position_ms as f32 / duration_ms as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let track = egui::Rect::from_center_size(rect.center(), egui::vec2(rect.width(), 4.0));
    let painter = ui.painter();
    painter.rect_filled(track, egui::Rounding::same(2.0), colors::RAISED);
    if ratio > 0.0 {
        painter.rect_filled(
            egui::Rect::from_min_size(track.min, egui::vec2(track.width() * ratio, track.height())),
            egui::Rounding::same(2.0),
            colors::SIGNAL,
        );
    }
    if response.hovered() || response.dragged() {
        painter.circle_filled(
            egui::pos2(track.left() + track.width() * ratio, track.center().y),
            5.0,
            colors::SIGNAL,
        );
    }
    focus_ring(ui, rect, 10.0, response.has_focus());
    if duration_ms > 0 && (response.clicked() || response.dragged()) {
        if let Some(pointer) = response.interact_pointer_pos() {
            let t = ((pointer.x - track.left()) / track.width()).clamp(0.0, 1.0);
            return Some((t as f64 * duration_ms as f64) as u64);
        }
    }
    None
}

/// 键值行：左标签 + 说明，右值（设置页的行式布局）。
///
/// 值一律贴着右内边距右对齐；比剩余宽度还长时按剩余宽度截断（末尾省略号），
/// 悬停显示全文。不能交给 `Label::truncate()`：它在 `right_to_left` 里按整段
/// 可用宽度排版，长值会从键名右侧一路铺到右边缘，和短值对不齐、还会顶出卡片。
pub fn key_value_row(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(label)
                .font(theme::body(13.5))
                .color(colors::SOFT),
        );
        // Consolas 没有中文字形：`theme::number()` 的等宽族把雅黑排在后面，
        // 中英混排时拉丁走 Consolas、汉字走雅黑，两种字体的基线与字面高度对不齐，
        // 一行里英文看着比中文高一截。纯 ASCII 仍用等宽，含汉字就整行交给正文族。
        let font = if value.is_ascii() {
            theme::number(13.0)
        } else {
            theme::body(13.0)
        };
        let remaining = ui.available_width().max(1.0);
        let (galley, truncated) = ui.fonts(|fonts| {
            let full = fonts
                .layout_no_wrap(value.to_string(), font.clone(), colors::TEXT)
                .size()
                .x;
            let truncated = full > remaining;
            let mut job = egui::text::LayoutJob::single_section(
                value.to_string(),
                egui::TextFormat {
                    font_id: font.clone(),
                    color: colors::TEXT,
                    ..Default::default()
                },
            );
            if truncated {
                job.wrap.max_width = remaining;
                job.wrap.max_rows = 1;
                job.wrap.break_anywhere = true;
            }
            (fonts.layout_job(job), truncated)
        });
        let size = galley.size();
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(remaining, size.y), egui::Sense::hover());
        ui.painter().galley(
            egui::pos2(rect.right() - size.x, rect.center().y - size.y * 0.5),
            galley,
            colors::TEXT,
        );
        if truncated {
            response.on_hover_text(value);
        }
    });
}

// ---------------------------------------------------------------------------
// 外壳：标题栏 56 px + 侧栏 196 px
// ---------------------------------------------------------------------------

/// 标题栏窗口按钮的标准矩形（[最小化, 最大化, 关闭]），绝对定位在右上角。
///
/// B2 的根因是旧实现用 `with_layout(right_to_left)` 另起一行、按钮落到 68 px 之外；
/// 这里改为从标题栏矩形直接算绝对坐标，按钮永远在可视区内。
pub fn window_button_rects(bar: egui::Rect) -> [egui::Rect; 3] {
    let width = 40.0;
    let height = 32.0;
    let gap = 4.0;
    let margin = 10.0;
    let top = bar.center().y - height * 0.5;
    let close_x = bar.right() - margin - width;
    let maximize_x = close_x - gap - width;
    let minimize_x = maximize_x - gap - width;
    [
        egui::Rect::from_min_size(egui::pos2(minimize_x, top), egui::vec2(width, height)),
        egui::Rect::from_min_size(egui::pos2(maximize_x, top), egui::vec2(width, height)),
        egui::Rect::from_min_size(egui::pos2(close_x, top), egui::vec2(width, height)),
    ]
}

fn toggle_maximize(ctx: &egui::Context) {
    let maximized = ctx.input(|input| input.viewport().maximized.unwrap_or(false));
    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
}

/// 顶部标题栏：HALO 字标 + 设备胶囊 + 可拖动区 + 三个窗口按钮。
pub fn title_bar(ui: &mut egui::Ui, ctx: &egui::Context, controller: &HaloController) {
    let rect = ui.max_rect();
    let mid = rect.center().y;
    {
        let painter = ui.painter();
        painter.rect_filled(rect, egui::Rounding::ZERO, colors::INK);
        painter.line_segment(
            [
                egui::pos2(rect.left(), rect.bottom() - 0.5),
                egui::pos2(rect.right(), rect.bottom() - 0.5),
            ],
            theme::hairline(),
        );
    }

    let word = ui.painter().text(
        egui::pos2(rect.left() + 20.0, mid),
        egui::Align2::LEFT_CENTER,
        "HALO",
        theme::display(15.0),
        colors::TEXT,
    );

    let online = controller.device().connected;
    let model = controller
        .device()
        .product_id
        .and_then(halo_core::protocol::constants::model::display_name)
        .unwrap_or("Halo PixelBar");
    let label = if online {
        model.to_string()
    } else {
        "设备离线".to_string()
    };
    let font = theme::body(12.0);
    let chip_width = text_width(ui, &label, &font) + 36.0;
    let chip = egui::Rect::from_min_size(
        egui::pos2(word.right() + 16.0, mid - 13.0),
        egui::vec2(chip_width, 26.0),
    );
    {
        let painter = ui.painter();
        painter.rect_filled(chip, egui::Rounding::same(13.0), colors::RAISED);
        painter.rect_stroke(chip, egui::Rounding::same(13.0), theme::hairline());
        painter.circle_filled(
            egui::pos2(chip.left() + 13.0, mid),
            3.0,
            if online {
                colors::SUCCESS
            } else {
                colors::MUTED
            },
        );
        painter.text(
            egui::pos2(chip.left() + 23.0, mid),
            egui::Align2::LEFT_CENTER,
            &label,
            font,
            if online { colors::SOFT } else { colors::MUTED },
        );
    }

    let buttons = window_button_rects(rect);
    let drag_rect = egui::Rect::from_min_max(
        egui::pos2(chip.right() + 12.0, rect.top()),
        egui::pos2(buttons[0].left() - 8.0, rect.bottom()),
    );
    if drag_rect.width() > 4.0 {
        let response = ui.interact(
            drag_rect,
            ui.id().with("titlebar-drag"),
            egui::Sense::click_and_drag(),
        );
        if response.drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if response.double_clicked() {
            toggle_maximize(ctx);
        }
    }

    for (index, (button, glyph)) in buttons.iter().zip(["—", "□", "×"]).enumerate() {
        let response = ui.interact(
            *button,
            ui.id().with(("window-button", index)),
            egui::Sense::click(),
        );
        let close = index == 2;
        let hover = ctx.animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.12);
        let painter = ui.painter();
        if hover > 0.0 {
            let fill = if close {
                colors::DANGER_BG
            } else {
                colors::RAISED
            };
            painter.rect_filled(
                *button,
                egui::Rounding::same(8.0),
                egui::Color32::from_rgba_unmultiplied(
                    fill.r(),
                    fill.g(),
                    fill.b(),
                    (hover * 255.0) as u8,
                ),
            );
        }
        painter.text(
            button.center(),
            egui::Align2::CENTER_CENTER,
            glyph,
            theme::body(13.0),
            if close && hover > 0.5 {
                colors::DANGER
            } else {
                colors::SOFT
            },
        );
        if response.clicked() {
            match index {
                0 => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
                1 => toggle_maximize(ctx),
                _ => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            }
        }
    }
}

/// 左侧导航：7 项 44 px，序号 + 标题，当前项 2 px 琥珀条。
pub fn sidebar(ui: &mut egui::Ui, controller: &mut HaloController) {
    let rect = ui.max_rect();
    {
        let painter = ui.painter();
        painter.rect_filled(rect, egui::Rounding::ZERO, colors::INK);
        painter.line_segment(
            [
                egui::pos2(rect.right() - 0.5, rect.top()),
                egui::pos2(rect.right() - 0.5, rect.bottom()),
            ],
            theme::hairline(),
        );
        painter.text(
            egui::pos2(rect.left() + 20.0, rect.top() + 26.0),
            egui::Align2::LEFT_CENTER,
            "工作台",
            theme::body(11.0),
            colors::MUTED,
        );
    }

    let mut y = rect.top() + 52.0;
    for (index, page) in Page::ALL.iter().enumerate() {
        let item = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 8.0, y),
            egui::vec2(rect.width() - 16.0, theme::NAV_HEIGHT),
        );
        let response = ui.interact(
            item,
            ui.id().with(("nav", page.as_str())),
            egui::Sense::click(),
        );
        if response.clicked() {
            controller.set_page(*page);
            response.request_focus();
        }
        let active = controller.page() == *page;
        let hover =
            ui.ctx()
                .animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.12);
        let painter = ui.painter();
        if hover > 0.0 && !active {
            painter.rect_filled(
                item,
                egui::Rounding::same(theme::CONTROL_RADIUS),
                egui::Color32::from_rgba_unmultiplied(
                    colors::RAISED.r(),
                    colors::RAISED.g(),
                    colors::RAISED.b(),
                    (hover * 255.0) as u8,
                ),
            );
        }
        if active {
            painter.rect_filled(
                egui::Rect::from_min_size(
                    egui::pos2(rect.left(), item.top() + 10.0),
                    egui::vec2(2.0, item.height() - 20.0),
                ),
                egui::Rounding::same(1.0),
                colors::ACCENT,
            );
        }
        painter.text(
            egui::pos2(item.left() + 18.0, item.center().y),
            egui::Align2::LEFT_CENTER,
            format!("{:02}", index + 1),
            theme::number(11.0),
            if active {
                colors::ACCENT
            } else {
                colors::MUTED
            },
        );
        painter.text(
            egui::pos2(item.left() + 46.0, item.center().y),
            egui::Align2::LEFT_CENTER,
            page.title(),
            theme::body(14.0),
            if active {
                colors::ACCENT
            } else if hover > 0.5 {
                colors::TEXT
            } else {
                colors::SOFT
            },
        );
        focus_ring(ui, item, theme::CONTROL_RADIUS, response.has_focus());
        y += theme::NAV_HEIGHT + 2.0;
    }

    // 底部：设备状态 + 版本。
    let online = controller.device().connected;
    let status_y = rect.bottom() - 62.0;
    {
        let painter = ui.painter();
        painter.circle_filled(
            egui::pos2(rect.left() + 21.0, status_y),
            3.0,
            if online {
                colors::SUCCESS
            } else {
                colors::MUTED
            },
        );
        painter.text(
            egui::pos2(rect.left() + 30.0, status_y),
            egui::Align2::LEFT_CENTER,
            if online {
                "设备在线"
            } else {
                "设备离线"
            },
            theme::body(12.0),
            if online { colors::SOFT } else { colors::MUTED },
        );
        painter.text(
            egui::pos2(rect.left() + 20.0, status_y + 22.0),
            egui::Align2::LEFT_CENTER,
            format!("v{} · Night Console", halo_core::APP_VERSION),
            theme::body(11.0),
            colors::MUTED,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_buttons_sit_inside_the_title_bar() {
        let bar = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 56.0));
        let [minimize, maximize, close] = window_button_rects(bar);
        for rect in [minimize, maximize, close] {
            assert!(
                bar.contains_rect(rect),
                "窗口按钮必须完整落在标题栏内（B2）"
            );
            assert!(rect.width() >= 32.0 && rect.height() >= 32.0);
        }
        assert!(minimize.left() < maximize.left() && maximize.left() < close.left());
        assert!((bar.right() - close.right() - 10.0).abs() < 0.01);
    }

    #[test]
    fn checkbox_box_and_label_share_one_row() {
        let row = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(300.0, 28.0));
        let (box_rect, label_rect) = checkbox_geometry(row);
        assert!(box_rect.left() >= row.left() - 0.01);
        assert!(
            label_rect.left() > box_rect.right(),
            "标签必须在方块右侧（B4）"
        );
        assert!((box_rect.center().y - label_rect.center().y).abs() < 0.01);
        assert!(row.contains_rect(box_rect) && row.contains_rect(label_rect));
    }

    #[test]
    fn panel_content_stacks_vertically() {
        let ctx = egui::Context::default();
        let mut rects: Vec<egui::Rect> = Vec::new();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 700.0),
            )),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                panel(ui, |ui| {
                    rects.push(ui.label("第一行").rect);
                    rects.push(ui.label("第二行").rect);
                });
            });
        });
        assert_eq!(rects.len(), 2);
        assert!(
            rects[1].top() >= rects[0].bottom() - 0.5,
            "面板内容必须纵向排列（B3）：{:?} / {:?}",
            rects[0],
            rects[1]
        );
        assert!((rects[0].left() - rects[1].left()).abs() < 0.5);
    }

    #[test]
    fn columns_and_grid_fill_the_row_exactly() {
        // 1100 档：1100 - 196 侧栏 - 28×2 页边距 = 848；卡片内再扣 24×2 = 800。
        for available in [800.0_f32, 528.0, 321.0] {
            let widths = column_widths(available, &[7.0, 5.0], theme::PAGE_SPACING);
            let used: f32 = widths.iter().sum::<f32>() + theme::PAGE_SPACING;
            assert!(
                (used - available).abs() < 0.01,
                "两栏宽度和 + 间距 = {used}，必须等于可用宽度 {available}"
            );
        }
        for (available, columns) in [(800.0_f32, 3_usize), (800.0, 2), (337.0, 2)] {
            let cell = grid_cell_width(available, columns, theme::space::S);
            let used = cell * columns as f32 + theme::space::S * (columns as f32 - 1.0);
            assert!(
                (used - available).abs() < 0.01,
                "{columns} 列网格宽度 {used} 必须等于可用宽度 {available}"
            );
        }
    }
}
