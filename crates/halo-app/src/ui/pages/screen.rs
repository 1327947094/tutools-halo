//! 屏幕页：自定义文字（32×8 点阵预览）+ 纯色 + 场景入口。
//!
//! 字符上限本来就是设备侧的规则：静态布局 16 字、滚动布局 32 字（计划 §2.5）。
//! 这里在前端就拦住超限，避免发出会被设备拒绝的帧。

use eframe::egui;

use halo_core::protocol::constants::{
    TextColor, TextLayout, UiPreset, A106_SCROLL_TEXT_MAX_CHARACTERS,
    A106_STATIC_TEXT_MAX_CHARACTERS,
};

use crate::controller::HaloController;
use crate::ui::pages::page_title;
use crate::ui::theme::{self, colors};
use crate::ui::widgets::{self, Chip};

pub fn show(ui: &mut egui::Ui, controller: &mut HaloController) {
    page_title(ui, "屏幕", "自定义文字 · 纯色 · 场景");

    let connected = controller.device().connected;
    let gap = theme::PAGE_SPACING;
    let left = (ui.available_width() - gap) * 7.0 / 12.0;
    let right = (ui.available_width() - gap) - left;

    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(left, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| text_card(ui, controller, connected),
        );
        ui.add_space(gap);
        ui.allocate_ui_with_layout(
            egui::vec2(right, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| solid_card(ui, controller, connected),
        );
    });

    ui.add_space(theme::PAGE_SPACING);
    scene_card(ui, controller, connected);
}

fn text_card(ui: &mut egui::Ui, controller: &mut HaloController, connected: bool) {
    let layout = controller.draft().text_layout;
    let color = controller.draft().text_color;
    let limit = if layout.is_scroll() {
        A106_SCROLL_TEXT_MAX_CHARACTERS
    } else {
        A106_STATIC_TEXT_MAX_CHARACTERS
    };

    widgets::panel(ui, |ui| {
        let chip = if connected {
            ("已连接", Chip::Online)
        } else {
            ("设备离线", Chip::Offline)
        };
        widgets::card_header(ui, "自定义文字", Some(chip));
        ui.add_space(theme::space::M);

        let mut buffer = controller.draft().custom_text.clone();
        let response = ui.add(
            egui::TextEdit::singleline(&mut buffer)
                .desired_width(ui.available_width())
                .hint_text("输入要显示在点阵屏上的文字")
                .font(theme::body(14.0)),
        );
        if response.changed() {
            controller.draft_mut().custom_text = buffer.clone();
        }
        let count = buffer.chars().count();
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!("{count} / {limit} 字"))
                    .font(theme::number(11.0))
                    .color(if count > limit {
                        colors::DANGER
                    } else {
                        colors::MUTED
                    }),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(if layout.is_scroll() {
                        "滚动布局上限 32 字"
                    } else {
                        "静态布局上限 16 字"
                    })
                    .size(11.0)
                    .color(colors::MUTED),
                );
            });
        });

        ui.add_space(theme::space::M);
        widgets::section_label(ui, "文字效果");
        ui.add_space(theme::space::XS);
        ui.horizontal_wrapped(|ui| {
            for candidate in TextLayout::ALL {
                if widgets::choice_button(ui, layout_label(candidate), candidate == layout) {
                    controller.draft_mut().text_layout = candidate;
                }
            }
        });

        ui.add_space(theme::space::M);
        widgets::section_label(ui, "文字颜色");
        ui.add_space(theme::space::XS);
        ui.horizontal_wrapped(|ui| {
            for candidate in [
                TextColor::White,
                TextColor::Red,
                TextColor::Green,
                TextColor::Blue,
                TextColor::Yellow,
                TextColor::Cyan,
                TextColor::Magenta,
            ] {
                if color_swatch(ui, candidate, candidate == color) {
                    controller.draft_mut().text_color = candidate;
                }
            }
        });

        ui.add_space(theme::space::L);
        matrix_preview(ui, &buffer, color);

        ui.add_space(theme::space::L);
        ui.horizontal(|ui| {
            let valid = connected && !buffer.trim().is_empty() && count <= limit;
            ui.add_enabled_ui(valid, |ui| {
                if widgets::primary_button(ui, "发送到屏幕") {
                    controller.send_custom_text(&buffer, layout, color);
                    controller.set_status("已发送自定义文字");
                }
            });
            if widgets::button(ui, "退出歌词模式") {
                controller.leave_lyric_mode();
            }
        });
        if !connected {
            ui.add_space(theme::space::S);
            widgets::muted(ui, "连接音响后可发送；文字写入会中断当前歌词。");
        }
    });
}

fn solid_card(ui: &mut egui::Ui, controller: &mut HaloController, connected: bool) {
    widgets::panel(ui, |ui| {
        widgets::card_header(ui, "纯色", Some(("整屏", Chip::Offline)));
        ui.add_space(theme::space::M);
        widgets::muted(ui, "整屏填色会覆盖当前画面，用于校色与快速复位。");
        ui.add_space(theme::space::M);
        ui.add_enabled_ui(connected, |ui| {
            for pair in [0usize, 2] {
                ui.horizontal(|ui| {
                    let tile_width = (ui.available_width() - theme::space::S) / 2.0;
                    for (offset, &(name, rgb)) in SOLID_COLORS[pair..pair + 2].iter().enumerate() {
                        ui.allocate_ui_with_layout(
                            egui::vec2(tile_width, 56.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                if solid_tile(ui, name, rgb) {
                                    controller.set_pixel_color(rgb.0, rgb.1, rgb.2);
                                    controller.set_status("已发送整屏纯色");
                                }
                            },
                        );
                        if offset == 0 {
                            ui.add_space(theme::space::S);
                        }
                    }
                });
                if pair == 0 {
                    ui.add_space(theme::space::S);
                }
            }
        });
    });
}

fn scene_card(ui: &mut egui::Ui, _controller: &mut HaloController, connected: bool) {
    widgets::panel(ui, |ui| {
        let chip = if connected {
            ("设备在线", Chip::Online)
        } else {
            ("设备离线", Chip::Offline)
        };
        widgets::card_header(ui, "场景", Some(chip));
        ui.add_space(theme::space::M);
        ui.horizontal_wrapped(|ui| {
            for preset in [
                UiPreset::Clock,
                UiPreset::Game,
                UiPreset::Work,
                UiPreset::Reading,
                UiPreset::Cat,
                UiPreset::Dog,
                UiPreset::Meme,
                UiPreset::Cyber,
                UiPreset::Spectrum,
            ] {
                widgets::muted(ui, &format!("{} {}", preset_label(preset), preset.scene_count()));
            }
        });
        ui.add_space(theme::space::M);
        widgets::empty_state(
            ui,
            "尚未导入场景资源",
            "只允许本地导入：在设置页选择场景目录后，这里会显示可下发的场景",
        );
        ui.add_space(theme::space::XS);
        widgets::muted(
            ui,
            "场景索引与 CM_ED03 下发正在接入（F12/F13）；没有真实资源前不会向真机写壁纸。",
        );
    });
}

/// 32×8 点阵预览：先画文字，再用背景色画格线把文字切成像素块。
fn matrix_preview(ui: &mut egui::Ui, text: &str, color: TextColor) {
    let width = ui.available_width().clamp(200.0, 460.0);
    let height = width / 4.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let background = egui::Color32::from_rgb(0x04, 0x06, 0x0A);
    let painter = ui.painter();
    painter.rect_filled(rect, egui::Rounding::same(theme::CONTROL_RADIUS), background);
    painter.rect_stroke(rect, egui::Rounding::same(theme::CONTROL_RADIUS), theme::hairline());

    let cell = (rect.width() - 28.0) / 32.0;
    let matrix = egui::Rect::from_center_size(
        rect.center(),
        egui::vec2(cell * 32.0, cell * 8.0),
    );
    let (red, green, blue) = color.rgb();
    let shown = if text.trim().is_empty() { "HALO" } else { text };
    let font = theme::display((cell * 4.6).clamp(9.0, 28.0));
    painter.with_clip_rect(matrix).text(
        matrix.center(),
        egui::Align2::CENTER_CENTER,
        shown,
        font,
        egui::Color32::from_rgb(red, green, blue).gamma_multiply(0.92),
    );

    let gap = (cell * 0.16).max(1.0);
    let stroke = egui::Stroke::new(gap, background);
    for index in 1..32 {
        let x = matrix.left() + index as f32 * cell;
        painter.line_segment(
            [
                egui::pos2(x, matrix.top()),
                egui::pos2(x, matrix.bottom()),
            ],
            stroke,
        );
    }
    for index in 1..8 {
        let y = matrix.top() + index as f32 * cell;
        painter.line_segment(
            [egui::pos2(matrix.left(), y), egui::pos2(matrix.right(), y)],
            stroke,
        );
    }

    painter.text(
        egui::pos2(rect.right() - 12.0, rect.bottom() - 12.0),
        egui::Align2::RIGHT_BOTTOM,
        "32 × 8",
        theme::number(10.0),
        colors::MUTED,
    );
}

fn color_swatch(ui: &mut egui::Ui, color: TextColor, selected: bool) -> bool {
    let font = theme::body(12.5);
    let label = color_label(color);
    let width = 28.0 + widgets::measure(ui, label, &font);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 28.0), egui::Sense::click());
    if response.clicked() {
        response.request_focus();
    }
    let (red, green, blue) = color.rgb();
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        egui::Rounding::same(8.0),
        if selected {
            colors::with_alpha(colors::ACCENT, 18)
        } else {
            colors::TRANSPARENT
        },
    );
    painter.rect_stroke(
        rect,
        egui::Rounding::same(8.0),
        if selected {
            egui::Stroke::new(1.0_f32, colors::ACCENT)
        } else {
            theme::hairline()
        },
    );
    painter.circle_filled(
        egui::pos2(rect.left() + 12.0, rect.center().y),
        4.5,
        egui::Color32::from_rgb(red, green, blue),
    );
    painter.text(
        egui::pos2(rect.left() + 22.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        if selected { colors::ACCENT } else { colors::SOFT },
    );
    response.clicked()
}

fn solid_tile(ui: &mut egui::Ui, name: &str, rgb: (u8, u8, u8)) -> bool {
    let width = ui.available_width().max(80.0);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 52.0), egui::Sense::click());
    let painter = ui.painter();
    painter.rect_filled(rect, egui::Rounding::same(8.0), colors::TRANSPARENT);
    painter.rect_stroke(rect, egui::Rounding::same(8.0), theme::hairline());
    painter.circle_filled(
        egui::pos2(rect.left() + 18.0, rect.center().y),
        10.0,
        egui::Color32::from_rgb(rgb.0, rgb.1, rgb.2),
    );
    painter.text(
        egui::pos2(rect.left() + 36.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        name,
        theme::body(13.0),
        colors::SOFT,
    );
    response.clicked()
}

const SOLID_COLORS: [(&str, (u8, u8, u8)); 4] = [
    ("暖白", (0xFF, 0xF2, 0xD6)),
    ("青", (0x26, 0xE7, 0xE1)),
    ("蓝", (0x34, 0xA9, 0xFF)),
    ("品红", (0xE4, 0x44, 0xD2)),
];

fn layout_label(layout: TextLayout) -> &'static str {
    match layout {
        TextLayout::Left => "左对齐",
        TextLayout::Center => "居中",
        TextLayout::Right => "右对齐",
        TextLayout::Stretch => "两端对齐",
        TextLayout::ScrollLeftToRight => "滚动 L→R",
        TextLayout::ScrollRightToLeft => "滚动 R→L",
        TextLayout::VerticalSwitch => "上下切换",
    }
}

fn color_label(color: TextColor) -> &'static str {
    match color {
        TextColor::White => "白",
        TextColor::Red => "红",
        TextColor::Green => "绿",
        TextColor::Blue => "蓝",
        TextColor::Yellow => "黄",
        TextColor::Cyan => "青",
        TextColor::Magenta => "品红",
    }
}

fn preset_label(preset: UiPreset) -> &'static str {
    match preset {
        UiPreset::Clock => "时钟",
        UiPreset::Game => "游戏",
        UiPreset::Work => "工作",
        UiPreset::Reading => "阅读",
        UiPreset::Cat => "猫",
        UiPreset::Dog => "狗",
        UiPreset::Meme => "梗图",
        UiPreset::Cyber => "赛博",
        UiPreset::Spectrum => "频谱",
    }
}
