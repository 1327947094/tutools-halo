//! 灯光页：6 效果 + 10 档亮度 + 速度 1..10 + 颜色 + 开关 + 复位。
//!
//! 亮度只用下拉框形态（Pro 的 10 档），不发 A106 的三档分支（计划 §1.5、D5）。
//! 能力矩阵来自 `lighting_capabilities`：没有 color 的效果隐藏颜色选择器，与原版一致。

use eframe::egui;

use crate::controller::HaloController;
use crate::ui::pages::page_title;
use crate::ui::theme::colors;
use crate::ui::widgets;
use halo_core::protocol::constants::{
    lighting_brightness_values, lighting_capabilities, LIGHTING_ARRAY_PRO, LIGHTING_SPEED_MAX,
};

pub fn show(ui: &mut egui::Ui, controller: &mut HaloController) {
    page_title(ui, "灯光", "6 种效果 • 亮度（10%～100%） • 速度");

    let connected = controller.device().connected;
    let current = controller.device().lighting.clone();
    let current_effect = current
        .as_ref()
        .map(|state| state.current_effect)
        .filter(|effect| (1..=6).contains(effect))
        .unwrap_or(controller.draft().lighting_effect);

    widgets::glass_card(ui, true, |ui| {
        let state_text = if connected { "已连接" } else { "未连接" };
        widgets::card_title(ui, "灯效", Some((state_text, connected)));
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(connected, |ui| {
                for effect in 1..=6u8 {
                    let label = if effect == current_effect {
                        format!("● {}", effect_label(effect))
                    } else {
                        effect_label(effect).to_string()
                    };
                    if widgets::button(ui, &label) {
                        controller.draft_mut().lighting_effect = effect;
                        send_draft(controller);
                    }
                }
            });
        });
        ui.add_space(12.0);

        let supports_color = lighting_capabilities(current_effect).contains(&"color");
        let supports_speed = lighting_capabilities(current_effect).contains(&"speed");
        let supports_brightness = lighting_capabilities(current_effect).contains(&"brightness");

        widgets::soft(ui, "亮度（10%～100%）");
        let values = lighting_brightness_values(LIGHTING_ARRAY_PRO).unwrap_or(&[]);
        ui.add_enabled_ui(connected && supports_brightness, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (index, value) in values.iter().enumerate() {
                    let selected = controller.draft().brightness_index == (index + 1) as u8;
                    let label = if selected {
                        format!("● {value}%")
                    } else {
                        format!("{value}%")
                    };
                    if widgets::button(ui, &label) {
                        controller.draft_mut().brightness_index = (index + 1) as u8;
                        send_draft(controller);
                    }
                }
            });
        });
        ui.add_space(12.0);

        widgets::soft(ui, "速度");
        let mut speed = controller.draft().lighting_speed as i64;
        let speed_changed = ui
            .add_enabled_ui(connected && supports_speed, |ui| {
                widgets::slider(ui, &mut speed, 1..=LIGHTING_SPEED_MAX as i64, 360.0)
            })
            .inner;
        if speed_changed {
            controller.draft_mut().lighting_speed = speed.clamp(1, LIGHTING_SPEED_MAX as i64) as u8;
            send_draft(controller);
        }
        ui.add_space(12.0);

        if supports_color {
            widgets::soft(ui, "颜色");
            ui.add_enabled_ui(connected, |ui| {
                ui.horizontal(|ui| {
                    for (name, rgb) in PRESET_COLORS {
                        if widgets::button(ui, name) {
                            let draft = controller.draft_mut();
                            draft.lighting_red = rgb.0;
                            draft.lighting_green = rgb.1;
                            draft.lighting_blue = rgb.2;
                            send_draft(controller);
                        }
                    }
                });
            });
            ui.add_space(12.0);
        }

        ui.horizontal(|ui| {
            let mut enabled = controller.draft().lighting_enabled;
            if ui
                .add_enabled_ui(connected, |ui| {
                    widgets::checkbox(ui, &mut enabled, "灯光开关")
                })
                .inner
            {
                controller.draft_mut().lighting_enabled = enabled;
                controller.set_lighting_enabled(enabled);
            }
            ui.add_space(12.0);
            if ui
                .add_enabled_ui(connected, |ui| widgets::button(ui, "复位"))
                .inner
            {
                controller.reset_lighting(current_effect);
            }
        });

        if let Some(state) = current {
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(format!(
                    "array={} 当前效果={} 组数={}",
                    state.array_index,
                    state.current_effect,
                    state.effects.len()
                ))
                .size(11.0)
                .color(colors::MUTED),
            );
        }
    });
}

const PRESET_COLORS: [(&str, (u8, u8, u8)); 4] = [
    ("青", (0x26, 0xE7, 0xE1)),
    ("蓝", (0x34, 0xA9, 0xFF)),
    ("紫", (0x76, 0x5C, 0xF7)),
    ("品红", (0xE4, 0x44, 0xD2)),
];

/// 把当前草稿整组发给设备。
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
