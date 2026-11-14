//! 灯光页：6 效果 + 10 档亮度 + 速度 + 颜色 + 开关 + 复位。
//!
//! 亮度只走 Pro 的 10 档（A106 的三档分支不在本工程实现范围）；
//! 能力矩阵来自 `lighting_capabilities`：不支持颜色的效果隐藏颜色选择，且写明原因。

use eframe::egui;

use halo_core::protocol::constants::{
    lighting_brightness_values, lighting_capabilities, LIGHTING_ARRAY_PRO, LIGHTING_SPEED_MAX,
};

use crate::controller::HaloController;
use crate::ui::pages::page_title;
use crate::ui::theme::{self, colors};
use crate::ui::widgets::{self, Chip};

pub fn show(ui: &mut egui::Ui, controller: &mut HaloController) {
    page_title(ui, "灯光", "6 种效果 · 10 档亮度 · 速度 · 颜色");

    let connected = controller.device().connected;
    let state = controller.device().lighting.clone();
    let effect = state
        .as_ref()
        .map(|state| state.current_effect)
        .filter(|effect| (1..=6).contains(effect))
        .unwrap_or(controller.draft().lighting_effect);
    let capabilities = lighting_capabilities(effect);

    effects_card(ui, controller, connected, effect);

    ui.add_space(theme::PAGE_SPACING);
    let gap = theme::PAGE_SPACING;
    let left = (ui.available_width() - gap) * 7.0 / 12.0;
    let right = (ui.available_width() - gap) - left;
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(left, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                brightness_card(
                    ui,
                    controller,
                    connected,
                    capabilities.contains(&"brightness"),
                    capabilities.contains(&"speed"),
                )
            },
        );
        ui.add_space(gap);
        ui.allocate_ui_with_layout(
            egui::vec2(right, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| color_card(ui, controller, connected, capabilities.contains(&"color")),
        );
    });

    if let Some(state) = state {
        ui.add_space(theme::space::S);
        widgets::muted(
            ui,
            &format!(
                "array={} 当前效果={} 组数={}",
                state.array_index,
                state.current_effect,
                state.effects.len()
            ),
        );
    }
}

fn effects_card(ui: &mut egui::Ui, controller: &mut HaloController, connected: bool, effect: u8) {
    let gap = theme::space::S;
    widgets::panel(ui, |ui| {
        let chip = if connected {
            ("已连接", Chip::Online)
        } else {
            ("设备离线", Chip::Offline)
        };
        widgets::card_header(ui, "灯效", Some(chip));
        ui.add_space(theme::space::M);

        ui.add_enabled_ui(connected, |ui| {
            for row in 0..2u8 {
                let tile_width = (ui.available_width() - gap * 2.0) / 3.0;
                ui.horizontal(|ui| {
                    for column in 0..3u8 {
                        let candidate = row * 3 + column + 1;
                        ui.allocate_ui_with_layout(
                            egui::vec2(tile_width, 84.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                if widgets::selectable_tile_sized(
                                    ui,
                                    effect_label(candidate),
                                    effect_hint(candidate),
                                    candidate == effect,
                                    84.0,
                                ) {
                                    controller.draft_mut().lighting_effect = candidate;
                                    send_draft(controller);
                                }
                            },
                        );
                        if column < 2 {
                            ui.add_space(gap);
                        }
                    }
                });
                if row == 0 {
                    ui.add_space(gap);
                }
            }
        });
    });
}

fn brightness_card(
    ui: &mut egui::Ui,
    controller: &mut HaloController,
    connected: bool,
    supports_brightness: bool,
    supports_speed: bool,
) {
    widgets::panel(ui, |ui| {
        widgets::card_header(ui, "亮度与速度", None);
        ui.add_space(theme::space::M);

        if !supports_brightness {
            widgets::muted(ui, "该效果不支持亮度调节。");
        } else {
            widgets::section_label(ui, "亮度");
            ui.add_space(theme::space::XS);
            let values = lighting_brightness_values(LIGHTING_ARRAY_PRO).unwrap_or(&[]);
            ui.add_enabled_ui(connected, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (index, value) in values.iter().enumerate() {
                        let selected = controller.draft().brightness_index == (index + 1) as u8;
                        if widgets::choice_button(ui, &format!("{value}%"), selected) {
                            controller.draft_mut().brightness_index = (index + 1) as u8;
                            send_draft(controller);
                        }
                    }
                });
            });
        }

        ui.add_space(theme::space::M);
        ui.horizontal(|ui| {
            widgets::section_label(ui, "速度");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(format!("{}/{}", controller.draft().lighting_speed, LIGHTING_SPEED_MAX))
                        .font(theme::number(11.0))
                        .color(colors::MUTED),
                );
            });
        });
        if !supports_speed {
            widgets::muted(ui, "该效果速度固定。");
        } else {
            let mut speed = controller.draft().lighting_speed as i64;
            let changed = ui
                .add_enabled_ui(connected, |ui| {
                    widgets::slider(ui, &mut speed, 1..=LIGHTING_SPEED_MAX as i64, ui.available_width())
                })
                .inner;
            if changed {
                controller.draft_mut().lighting_speed =
                    speed.clamp(1, LIGHTING_SPEED_MAX as i64) as u8;
                send_draft(controller);
            }
        }
    });
}

fn color_card(
    ui: &mut egui::Ui,
    controller: &mut HaloController,
    connected: bool,
    supports_color: bool,
) {
    widgets::panel(ui, |ui| {
        widgets::card_header(ui, "颜色与开关", None);
        ui.add_space(theme::space::M);

        if supports_color {
            ui.add_enabled_ui(connected, |ui| {
                for pair in [0usize, 2] {
                    ui.horizontal(|ui| {
                        let tile_width = (ui.available_width() - theme::space::S) / 2.0;
                        for (offset, &(name, rgb)) in PRESET_COLORS[pair..pair + 2].iter().enumerate() {
                            let selected = (
                                controller.draft().lighting_red,
                                controller.draft().lighting_green,
                                controller.draft().lighting_blue,
                            ) == rgb;
                            ui.allocate_ui_with_layout(
                                egui::vec2(tile_width, 44.0),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    if color_tile(ui, name, rgb, selected) {
                                        let draft = controller.draft_mut();
                                        draft.lighting_red = rgb.0;
                                        draft.lighting_green = rgb.1;
                                        draft.lighting_blue = rgb.2;
                                        send_draft(controller);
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
        } else {
            widgets::muted(ui, "该效果不支持自定义颜色。");
        }

        ui.add_space(theme::space::M);
        widgets::separator(ui);
        ui.horizontal(|ui| {
            let mut enabled = controller.draft().lighting_enabled;
            if widgets::switch(ui, &mut enabled) {
                controller.draft_mut().lighting_enabled = enabled;
                controller.set_lighting_enabled(enabled);
            }
            ui.label(
                egui::RichText::new(if enabled { "灯光开启" } else { "灯光关闭" })
                    .font(theme::body(13.0))
                    .color(colors::SOFT),
            );
        });

        ui.add_space(theme::space::S);
        if widgets::button(ui, "恢复默认") {
            controller.reset_lighting(controller.draft().lighting_effect);
        }
    });
}

fn color_tile(ui: &mut egui::Ui, name: &str, rgb: (u8, u8, u8), selected: bool) -> bool {
    let width = ui.available_width().max(80.0);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, 40.0), egui::Sense::click());
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        egui::Rounding::same(8.0),
        if selected {
            colors::RAISED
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
        egui::pos2(rect.left() + 18.0, rect.center().y),
        9.0,
        egui::Color32::from_rgb(rgb.0, rgb.1, rgb.2),
    );
    painter.text(
        egui::pos2(rect.left() + 34.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        name,
        theme::body(13.0),
        if selected { colors::ACCENT } else { colors::SOFT },
    );
    response.clicked()
}

fn send_draft(controller: &mut HaloController) {
    let draft = controller.draft();
    controller.set_lighting(
        draft.lighting_effect,
        draft.lighting_red,
        draft.lighting_green,
        draft.lighting_blue,
        draft.brightness_index,
        draft.lighting_speed,
    );
}

fn effect_label(effect: u8) -> &'static str {
    match effect {
        1 => "流光",
        2 => "呼吸",
        3 => "波浪",
        4 => "彩虹",
        5 => "律动",
        _ => "常亮",
    }
}

fn effect_hint(effect: u8) -> &'static str {
    match effect {
        1 => "整条缓慢流动",
        2 => "整条明暗呼吸",
        3 => "波浪式渐变",
        4 => "循环色相交替",
        5 => "随音乐起伏",
        _ => "单色常亮",
    }
}

const PRESET_COLORS: [(&str, (u8, u8, u8)); 4] = [
    ("青", (0x26, 0xE7, 0xE1)),
    ("蓝", (0x34, 0xA9, 0xFF)),
    ("紫", (0x76, 0x5C, 0xF7)),
    ("品红", (0xE4, 0x44, 0xD2)),
];
