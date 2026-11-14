//! 屏幕页：自定义文字 + 纯色 + TempoHub 场景网格。

use eframe::egui;

use crate::controller::HaloController;
use crate::ui::pages::page_title;
use crate::ui::theme::colors;
use crate::ui::widgets;
use halo_core::protocol::constants::{TextColor, TextLayout, UiPreset};

pub fn show(ui: &mut egui::Ui, controller: &mut HaloController) {
    page_title(ui, "屏幕", "自定义文字 • 纯色 • 场景");

    let connected = controller.device().connected;
    let width = ui.available_width();
    ui.horizontal_top(|ui| {
        ui.allocate_ui(egui::vec2(width * 0.5, 0.0), |ui| {
            widgets::glass_card(ui, false, |ui| {
                widgets::card_title(ui, "自定义文字", None);
                ui.add_space(8.0);
                let mut text = controller.draft().custom_text.clone();
                let edited = ui
                    .add(
                        egui::TextEdit::singleline(&mut text)
                            .hint_text("输入要显示的文字")
                            .desired_width(280.0),
                    )
                    .changed();
                if edited {
                    controller.draft_mut().custom_text = text.clone();
                }

                ui.add_space(6.0);
                widgets::soft(ui, "布局");
                ui.horizontal_wrapped(|ui| {
                    for layout in [
                        TextLayout::Left,
                        TextLayout::Center,
                        TextLayout::ScrollLeftToRight,
                        TextLayout::ScrollRightToLeft,
                        TextLayout::VerticalSwitch,
                    ] {
                        let selected = controller.draft().text_layout == layout;
                        let label = if selected {
                            format!("● {}", layout_label(layout))
                        } else {
                            layout_label(layout).to_string()
                        };
                        if widgets::button(ui, &label) {
                            controller.draft_mut().text_layout = layout;
                        }
                    }
                });

                ui.add_space(6.0);
                widgets::soft(ui, "颜色");
                ui.horizontal_wrapped(|ui| {
                    for color in [
                        TextColor::White,
                        TextColor::Red,
                        TextColor::Green,
                        TextColor::Blue,
                        TextColor::Yellow,
                        TextColor::Cyan,
                        TextColor::Magenta,
                    ] {
                        let selected = controller.draft().text_color == color;
                        let label = if selected {
                            format!("● {}", color_label(color))
                        } else {
                            color_label(color).to_string()
                        };
                        if widgets::button(ui, &label) {
                            controller.draft_mut().text_color = color;
                        }
                    }
                });

                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new("静态最多 16 字，滚动最多 32 字")
                        .size(11.0)
                        .color(colors::MUTED),
                );
                ui.add_space(8.0);
                if ui
                    .add_enabled_ui(connected, |ui| widgets::primary_button(ui, "发送到屏幕"))
                    .inner
                {
                    let draft = controller.draft();
                    let text = draft.custom_text.clone();
                    let layout = draft.text_layout;
                    let color = draft.text_color;
                    controller.send_custom_text(&text, layout, color);
                }
            });
        });
        ui.add_space(16.0);
        ui.allocate_ui(egui::vec2(ui.available_width(), 0.0), |ui| {
            widgets::glass_card(ui, false, |ui| {
                widgets::card_title(ui, "纯色", None);
                ui.add_space(8.0);
                ui.add_enabled_ui(connected, |ui| {
                    ui.horizontal(|ui| {
                        for (name, rgb) in [
                            ("白", (0xFF, 0xFF, 0xFF)),
                            ("青", (0x26, 0xE7, 0xE1)),
                            ("紫", (0x76, 0x5C, 0xF7)),
                            ("粉", (0xE4, 0x44, 0xD2)),
                        ] {
                            if widgets::button(ui, name) {
                                controller.set_pixel_color(rgb.0, rgb.1, rgb.2);
                            }
                        }
                    });
                });
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new("切到纯色后再发文字即可覆盖")
                        .size(11.0)
                        .color(colors::MUTED),
                );
            });
        });
    });

    ui.add_space(16.0);

    widgets::glass_card(ui, false, |ui| {
        widgets::card_title(ui, "TempoHub 场景", None);
        ui.add_space(10.0);
        ui.add_enabled_ui(connected, |ui| {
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
                ] {
                    let (rect, response) =
                        ui.allocate_exact_size(egui::vec2(120.0, 76.0), egui::Sense::click());
                    if !ui.is_enabled() {
                        ui.painter().rect_filled(
                            rect,
                            egui::Rounding::same(12.0),
                            colors::PANEL,
                        );
                    } else if response.hovered() {
                        ui.painter().rect_filled(
                            rect,
                            egui::Rounding::same(12.0),
                            colors::PANEL_ALT,
                        );
                    } else {
                        ui.painter()
                            .rect_filled(rect, egui::Rounding::same(12.0), colors::PANEL);
                    }
                    ui.painter().rect_stroke(
                        rect,
                        egui::Rounding::same(12.0),
                        egui::Stroke::new(1.0_f32, colors::STROKE),
                    );
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        format!("{}（{}）", preset_label(preset), preset.scene_count()),
                        egui::FontId::proportional(12.0),
                        colors::SOFT,
                    );
                    if response.clicked() && ui.is_enabled() {
                        controller.select_preset(preset, 0);
                    }
                }
            });
        });
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new("场景资源下发（CM_ED03 壁纸）仍待接入 TempoHub 资源管线")
                .size(11.0)
                .color(colors::MUTED),
        );
    });
}

fn layout_label(layout: TextLayout) -> &'static str {
    match layout {
        TextLayout::Left => "左对齐",
        TextLayout::Center => "居中",
        TextLayout::Right => "右对齐",
        TextLayout::Stretch => "拉伸",
        TextLayout::ScrollLeftToRight => "左→右滚动",
        TextLayout::ScrollRightToLeft => "右→左滚动",
        TextLayout::VerticalSwitch => "竖向切换",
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
