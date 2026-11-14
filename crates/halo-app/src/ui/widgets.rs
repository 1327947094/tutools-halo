//! 自定义控件：标题栏、侧栏、玻璃卡、极光卡、像素条预览与滑动条。

#![allow(dead_code)]

use eframe::egui;

use crate::controller::HaloController;
use crate::ui::theme::{self, colors};
use crate::Page;

/// 顶部 68 px 标题栏：拖动、最小化、最大化、关闭。
pub fn title_bar(ui: &mut egui::Ui, ctx: &egui::Context, status: &str) {
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, egui::Rounding::ZERO, colors::SIDEBAR);
    ui.horizontal_centered(|ui| {
        ui.add_space(20.0);
        ui.label(egui::RichText::new("Tu").size(20.0).color(colors::CYAN));
        ui.add_space(10.0);
        ui.label(egui::RichText::new("Tutools-Halo").size(17.0).color(colors::TEXT));
        ui.add_space(12.0);
        ui.label(egui::RichText::new(status).size(12.0).color(colors::MUTED));
    });
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.add_space(8.0);
        if window_button(ui, "×", true) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if window_button(ui, "□", false) {
            let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        }
        if window_button(ui, "—", false) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
    });

    let drag = egui::Sense::click_and_drag();
    let drag_rect = egui::Rect::from_min_size(
        rect.left_top(),
        egui::vec2((rect.width() - 160.0).max(1.0), rect.height()),
    );
    let response = ui.interact(drag_rect, ui.id().with("titlebar-drag"), drag);
    if response.drag_started() {
        ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    if response.double_clicked() {
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
    }
}

fn window_button(ui: &mut egui::Ui, label: &str, close: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(46.0, 32.0), egui::Sense::click());
    let hovered = response.hovered();
    let bg = if close && hovered {
        egui::Color32::from_rgb(0xC4, 0x2B, 0x51)
    } else if hovered {
        colors::PANEL_ALT
    } else {
        egui::Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, egui::Rounding::same(8.0), bg);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(15.0),
        colors::SOFT,
    );
    response.clicked()
}

/// 左侧栏：7 个导航项 + 底部状态。
pub fn sidebar(ui: &mut egui::Ui, controller: &mut HaloController) {
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, egui::Rounding::ZERO, colors::SIDEBAR);
    ui.add_space(16.0);
    ui.horizontal(|ui| {
        ui.add_space(18.0);
        ui.label(egui::RichText::new("HALO").size(13.0).color(colors::MUTED));
    });
    ui.add_space(12.0);
    let current = controller.page();
    for page in Page::ALL {
        if nav_button(ui, page, current == page) {
            controller.set_page(page);
        }
    }
    ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.add_space(18.0);
            // 圆点后必须是两个 ASCII 空格（计划 §1.5）。
            let online = controller.device().connected;
            let (text, color) = if online {
                ("●  设备在线", colors::GREEN)
            } else {
                ("●  设备离线", colors::MUTED)
            };
            ui.label(egui::RichText::new(text).color(color).size(12.0));
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(18.0);
            ui.label(
                egui::RichText::new(format!("v{}", halo_core::APP_VERSION))
                    .size(11.0)
                    .color(colors::MUTED),
            );
        });
    });
}

fn nav_button(ui: &mut egui::Ui, page: Page, selected: bool) -> bool {
    let width = (ui.available_width() - 24.0).max(1.0);
    let (allocated, response) =
        ui.allocate_exact_size(egui::vec2(width, theme::NAV_HEIGHT), egui::Sense::click());
    let rect = egui::Rect::from_min_size(
        allocated.min,
        egui::vec2((allocated.width() - 12.0).max(1.0), allocated.height() - 6.0),
    );
    let hovered = response.hovered();
    if selected {
        let shape = theme::gradient_mesh(rect, [colors::nav_selected_a(), colors::nav_selected_b(), colors::nav_selected_b()]);
        ui.painter().add(egui::Shape::Rect(egui::epaint::RectShape::new(
            rect,
            egui::Rounding::same(12.0),
            colors::nav_selected_b(),
            egui::Stroke::NONE,
        )));
        ui.painter().add(shape);
        ui.painter().rect_stroke(
            rect,
            egui::Rounding::same(12.0),
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0x2E, 0xB8, 0xEC)),
        );
    } else if hovered {
        ui.painter().rect_filled(
            rect,
            egui::Rounding::same(12.0),
            egui::Color32::from_rgba_unmultiplied(0x15, 0x2F, 0x50, 160),
        );
    }
    let text_color = if selected {
        colors::TEXT
    } else {
        egui::Color32::from_rgb(0xAA, 0xB9, 0xCF)
    };
    ui.painter().text(
        egui::pos2(rect.left() + 18.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        page.title(),
        egui::FontId::proportional(14.0),
        text_color,
    );
    response.clicked()
}

/// 玻璃卡：三段线性渐变 + 描边 + 18 px 圆角。
///
/// 背景用占位形状先压入绘制队列，等内容量出尺寸后再替换，保证渐变在内容之下。
pub fn glass_card(ui: &mut egui::Ui, aurora: bool, add: impl FnOnce(&mut egui::Ui)) {
    let placeholder = ui.painter().add(egui::Shape::Noop);
    let frame = egui::Frame::none().inner_margin(egui::Margin::same(theme::CARD_MARGIN));
    let response = frame.show(ui, add);
    let rect = response.response.rect;
    let (stops, border) = if aurora {
        (colors::aurora_stops(), colors::AURORA_BORDER)
    } else {
        (colors::glass_stops(), colors::GLASS_BORDER)
    };
    let painter = ui.painter();
    painter.set(placeholder, theme::gradient_mesh(rect, stops));
    for mask in theme::corner_masks(rect, theme::CARD_RADIUS, colors::WINDOW) {
        painter.add(mask);
    }
    painter.rect_stroke(
        rect,
        egui::Rounding::same(theme::CARD_RADIUS),
        egui::Stroke::new(1.0_f32, border),
    );
}

/// 标题行：左标题 + 右状态点（对应原版 CardTitle / Green / Muted）。
pub fn card_title(ui: &mut egui::Ui, title: &str, status: Option<(&str, bool)>) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(title)
                .size(17.0)
                .color(colors::TEXT)
                .strong(),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if let Some((text, online)) = status {
                let color = if online { colors::GREEN } else { colors::MUTED };
                ui.label(
                    egui::RichText::new(format!("●  {text}"))
                        .color(color)
                        .size(12.0),
                );
            }
        });
    });
}

/// 分段标题。
pub fn section(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(14.0)
            .color(colors::TEXT)
            .strong(),
    );
}

/// 次文字。
pub fn soft(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).size(12.0).color(colors::SOFT));
}

/// 主按钮。
pub fn primary_button(ui: &mut egui::Ui, label: &str) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(150.0, theme::BUTTON_HEIGHT), egui::Sense::click());
    let hovered = response.hovered();
    ui.painter().rect_filled(
        rect,
        egui::Rounding::same(theme::BUTTON_RADIUS),
        egui::Color32::from_rgb(0x41, 0x6F, 0xF4),
    );
    ui.painter().add(theme::gradient_mesh(
        rect,
        [
            egui::Color32::from_rgb(0x6D, 0x5F, 0xF7),
            egui::Color32::from_rgb(0x41, 0x6F, 0xF4),
            egui::Color32::from_rgb(0x24, 0xBD, 0xE3),
        ],
    ));
    ui.painter().rect_stroke(
        rect,
        egui::Rounding::same(theme::BUTTON_RADIUS),
        egui::Stroke::new(
            1.0_f32,
            if hovered {
                egui::Color32::from_rgb(0x9E, 0xE8, 0xFF)
            } else {
                egui::Color32::from_rgb(0x70, 0xCF, 0xFF)
            },
        ),
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(13.0),
        egui::Color32::WHITE,
    );
    response.clicked()
}

/// 普通按钮。
pub fn button(ui: &mut egui::Ui, label: &str) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(110.0, theme::BUTTON_HEIGHT), egui::Sense::click());
    let hovered = response.hovered();
    ui.painter().rect_filled(
        rect,
        egui::Rounding::same(theme::BUTTON_RADIUS),
        if hovered {
            egui::Color32::from_rgba_unmultiplied(43, 72, 116, 220)
        } else {
            egui::Color32::from_rgba_unmultiplied(30, 54, 91, 185)
        },
    );
    ui.painter().rect_stroke(
        rect,
        egui::Rounding::same(theme::BUTTON_RADIUS),
        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0x31, 0x54, 0x78)),
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(13.0),
        colors::SOFT,
    );
    response.clicked()
}

/// 危险按钮（品红底）。
pub fn danger_button(ui: &mut egui::Ui, label: &str) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(130.0, theme::BUTTON_HEIGHT), egui::Sense::click());
    ui.painter().rect_filled(
        rect,
        egui::Rounding::same(theme::BUTTON_RADIUS),
        colors::danger_bg(),
    );
    ui.painter().rect_stroke(
        rect,
        egui::Rounding::same(theme::BUTTON_RADIUS),
        egui::Stroke::new(1.0_f32, colors::DANGER_BORDER),
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(13.0),
        colors::TEXT,
    );
    response.clicked()
}

/// PixelBarPreview：30 段 LED 插值 + 梯形底座 + 桌面反光（计划 §1.5 绘制步骤）。
pub fn pixel_bar_preview(ui: &mut egui::Ui, height: f32, connected: bool) {
    let width = ui.available_width().max(1.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let painter = ui.painter();

    // 1. 背景：三色标线性渐变（左上 → 右下）。
    let mut mesh = egui::Mesh::default();
    let colors = [
        egui::Color32::from_rgba_unmultiplied(20, 89, 125, 90),
        egui::Color32::from_rgba_unmultiplied(40, 33, 100, 50),
        egui::Color32::from_rgba_unmultiplied(129, 22, 165, 105),
    ];
    mesh.colored_vertex(rect.left_top(), colors[0]);
    mesh.colored_vertex(rect.right_top(), colors[1]);
    mesh.colored_vertex(rect.right_bottom(), colors[2]);
    mesh.colored_vertex(rect.left_bottom(), colors[1]);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(egui::Shape::mesh(mesh));

    // 2. 灯条外壳。
    let bar = egui::Rect::from_min_size(
        egui::pos2(
            rect.left() + rect.width() * 0.08,
            rect.top() + rect.height() * 0.34,
        ),
        egui::vec2(rect.width() * 0.84, rect.height() * 0.28),
    );
    painter.rect_filled(bar, egui::Rounding::same(9.0), egui::Color32::from_rgb(6, 11, 21));
    painter.rect_stroke(
        bar,
        egui::Rounding::same(9.0),
        egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(0x43, 0x52, 0x75)),
    );

    // 3. 30 段 LED。
    let inner = bar.shrink2(egui::vec2(10.0, 9.0));
    const LEDS: usize = 30;
    const GAP: f32 = 3.0;
    let led_w = ((inner.width() - GAP * (LEDS as f32 - 1.0)) / LEDS as f32).max(0.5);
    let palette = [
        egui::Color32::from_rgb(0x26, 0xE7, 0xE1),
        egui::Color32::from_rgb(0x34, 0xA9, 0xFF),
        egui::Color32::from_rgb(0x76, 0x5C, 0xF7),
        egui::Color32::from_rgb(0xE4, 0x44, 0xD2),
    ];
    for index in 0..LEDS {
        let ratio = index as f32 / (LEDS as f32 - 1.0);
        let seg = ((ratio * 3.0) as usize).min(2);
        let local = ratio * 3.0 - seg as f32;
        let color = palette[seg].lerp_to_gamma(palette[seg + 1], local);
        let x = inner.left() + index as f32 * (led_w + GAP);
        let led = egui::Rect::from_min_size(
            egui::pos2(x, inner.top()),
            egui::vec2(led_w, inner.height()),
        );
        let dim = if connected {
            color
        } else {
            color.linear_multiply(0.25)
        };
        painter.rect_filled(led, egui::Rounding::same(1.5), dim);
    }

    // 4. 底座梯形。
    let cx = rect.center().x;
    let base_y = bar.bottom();
    painter.add(egui::Shape::convex_polygon(
        vec![
            egui::pos2(cx - 25.0, base_y),
            egui::pos2(cx - 10.0, base_y + 24.0),
            egui::pos2(cx + 10.0, base_y + 24.0),
            egui::pos2(cx + 25.0, base_y),
        ],
        egui::Color32::from_rgb(0x17, 0x24, 0x3A),
        egui::Stroke::NONE,
    ));

    // 5. 桌面反光。
    painter.line_segment(
        [
            egui::pos2(bar.left() + 25.0, base_y + 34.0),
            egui::pos2(bar.right() - 25.0, base_y + 34.0),
        ],
        egui::Stroke::new(
            10.0_f32,
            egui::Color32::from_rgba_unmultiplied(56, 143, 236, 70),
        ),
    );
}

/// 自定义滑动条：6 px 轨道 + 16 px 白色滑块 + 青紫渐变。
pub fn slider(
    ui: &mut egui::Ui,
    value: &mut i64,
    range: std::ops::RangeInclusive<i64>,
    width: f32,
) -> bool {
    let width = width.max(40.0);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, 22.0), egui::Sense::click_and_drag());
    let (low, high) = (*range.start(), *range.end());
    let span = (high - low).max(1) as f32;
    let track = egui::Rect::from_center_size(rect.center(), egui::vec2(rect.width(), 6.0));
    ui.painter().rect_filled(
        track,
        egui::Rounding::same(3.0),
        egui::Color32::from_rgb(0x20, 0x36, 0x53),
    );

    let mut changed = false;
    if response.clicked() || response.dragged() {
        if let Some(pos) = response.interact_pointer_pos() {
            let t = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            let next = low + (t * span).round() as i64;
            if next != *value {
                *value = next;
                changed = true;
            }
        }
    }
    let t = ((*value - low) as f32 / span).clamp(0.0, 1.0);
    let fill = egui::Rect::from_min_size(track.min, egui::vec2(track.width() * t, track.height()));
    ui.painter().rect_filled(
        fill,
        egui::Rounding::same(3.0),
        egui::Color32::from_rgb(0x5E, 0x8F, 0xEE),
    );
    let handle = egui::pos2(track.left() + track.width() * t, track.center().y);
    ui.painter().circle_filled(handle, 8.0, egui::Color32::WHITE);
    ui.painter().circle_stroke(
        handle,
        8.0,
        egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(0x79, 0xCF, 0xF1)),
    );
    changed
}

/// 18×18 圆角复选框。
pub fn checkbox(ui: &mut egui::Ui, checked: &mut bool, label: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::click());
    let mut changed = false;
    if response.clicked() {
        *checked = !*checked;
        changed = true;
    }
    let painter = ui.painter();
    if *checked {
        painter.rect_filled(
            rect,
            egui::Rounding::same(5.0),
            egui::Color32::from_rgb(0x72, 0x5C, 0xF5),
        );
        painter.rect_stroke(
            rect,
            egui::Rounding::same(5.0),
            egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(0x9A, 0x86, 0xFF)),
        );
    } else {
        painter.rect_filled(rect, egui::Rounding::same(5.0), colors::PANEL_ALT);
        painter.rect_stroke(
            rect,
            egui::Rounding::same(5.0),
            egui::Stroke::new(1.0_f32, colors::STROKE),
        );
    }
    ui.label(egui::RichText::new(label).size(12.0).color(colors::SOFT));
    changed
}
