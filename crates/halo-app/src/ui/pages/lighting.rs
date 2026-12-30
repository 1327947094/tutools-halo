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

    let ready = connected
        && state
            .as_ref()
            .is_some_and(|s| controller.draft_mut().load_effect(s, s.current_effect));
    effects_card(ui, controller, connected, effect);
    if connected && !ready {
        widgets::muted(ui, "未读到完整灯效参数，请在概览刷新设备。");
    }

    ui.add_space(theme::PAGE_SPACING);
    widgets::columns(ui, &[7.0, 5.0], theme::PAGE_SPACING, |columns| {
        brightness_card(
            &mut columns[0],
            controller,
            ready,
            capabilities.contains(&"brightness"),
            capabilities.contains(&"speed"),
        );
        color_card(
            &mut columns[1],
            controller,
            ready,
            capabilities.contains(&"color"),
        );
    });
}

fn effects_card(ui: &mut egui::Ui, controller: &mut HaloController, connected: bool, effect: u8) {
    let gap = theme::space::S;
    widgets::panel(ui, |ui| {
        let chip = if connected {
            ("已连接", Chip::Online)
        } else {
            ("设备离线", Chip::Offline)
        };
        widgets::card_header(ui, "灯效示意", Some(chip));
        ui.add_space(theme::space::M);

        {
            for row in 0..2u8 {
                widgets::grid_row(ui, 3, gap, 66.0, |ui, column| {
                    let candidate = row * 3 + column as u8 + 1;
                    let mut draft = crate::controller::UiDraft::default();
                    let valid = connected
                        && controller
                            .device()
                            .lighting
                            .as_ref()
                            .is_some_and(|s| draft.load_effect(s, candidate));
                    let origin = ui.cursor().min;
                    let width = ui.available_width();
                    let click = ui.add_enabled_ui(valid, |ui| {
                        widgets::selectable_tile_sized(
                            ui,
                            effect_label(candidate),
                            effect_hint(candidate),
                            valid && candidate == effect,
                            66.0,
                        )
                    });
                    if click.inner {
                        controller.set_lighting(
                            candidate,
                            draft.lighting_red,
                            draft.lighting_green,
                            draft.lighting_blue,
                            draft.brightness_index,
                            draft.lighting_speed,
                        );
                    }
                    if connected && !valid {
                        click
                            .response
                            .on_disabled_hover_text("未读取此灯效的参数，请先刷新设备");
                    }
                    let t = ui.input(|i| i.time) as f32;
                    for i in 0..16 {
                        let x = i as f32 / 15.0;
                        let intensity = match candidate {
                            1 => (x * std::f32::consts::TAU - t * 3.0).cos(),
                            2 => (t * 2.2).sin(),
                            3 => (x * 12.0 - t * 4.0).sin(),
                            5 => (x * 37.0 + t * 6.0).sin(),
                            _ => 1.0,
                        };
                        let color = if candidate == 4 {
                            egui::Color32::from(egui::ecolor::Hsva::new(
                                (x + t * 0.1).fract(),
                                0.8,
                                1.0,
                                1.0,
                            ))
                        } else {
                            egui::Color32::from_rgb(
                                draft.lighting_red,
                                draft.lighting_green,
                                draft.lighting_blue,
                            )
                        };
                        let center = origin + egui::vec2(15.0 + x * (width - 30.0), 55.0);
                        ui.painter().circle_filled(
                            center,
                            2.4,
                            color.gamma_multiply(0.6 + 0.4 * intensity),
                        );
                    }
                });
                if row == 0 {
                    ui.add_space(gap);
                }
            }
        }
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
                    egui::RichText::new(format!(
                        "{}/{}",
                        controller.draft().lighting_speed,
                        LIGHTING_SPEED_MAX
                    ))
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
                    widgets::slider(
                        ui,
                        &mut speed,
                        1..=LIGHTING_SPEED_MAX as i64,
                        ui.available_width(),
                    )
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
                let draft = controller.draft();
                let mut rgb = [
                    draft.lighting_red,
                    draft.lighting_green,
                    draft.lighting_blue,
                ];
                ui.horizontal(|ui| {
                    if ui.color_edit_button_srgb(&mut rgb).changed() {
                        let draft = controller.draft_mut();
                        [
                            draft.lighting_red,
                            draft.lighting_green,
                            draft.lighting_blue,
                        ] = rgb;
                        send_draft(controller);
                    }
                    widgets::muted(ui, "自定义颜色");
                });
                for pair in [0usize, 2] {
                    widgets::grid_row(ui, 2, theme::space::S, 44.0, |ui, offset| {
                        let (name, rgb) = PRESET_COLORS[pair + offset];
                        let selected = (
                            controller.draft().lighting_red,
                            controller.draft().lighting_green,
                            controller.draft().lighting_blue,
                        ) == rgb;
                        if color_tile(ui, name, rgb, selected) {
                            let draft = controller.draft_mut();
                            draft.lighting_red = rgb.0;
                            draft.lighting_green = rgb.1;
                            draft.lighting_blue = rgb.2;
                            send_draft(controller);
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
        ui.add_enabled_ui(controller.device().connected, |ui| {
            ui.horizontal_wrapped(|ui| {
                if widgets::button(ui, "开灯") {
                    controller.set_lighting_enabled(true);
                }
                if widgets::button(ui, "关灯") {
                    controller.set_lighting_enabled(false);
                }
                if connected && widgets::button(ui, "恢复默认") {
                    controller.reset_lighting(controller.draft().lighting_effect);
                }
            });
        });
    });
}

fn color_tile(ui: &mut egui::Ui, name: &str, rgb: (u8, u8, u8), selected: bool) -> bool {
    let width = ui.available_width().max(80.0);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 40.0), egui::Sense::click());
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
        if selected {
            colors::ACCENT
        } else {
            colors::SOFT
        },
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
