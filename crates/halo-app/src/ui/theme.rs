//! 主题：14 色调色板、字体、圆角与间距常量（计划 §2.2、reports/spec_lyrics_ui.md §6）。

#![allow(dead_code)]

use eframe::egui;

/// 窗口清屏色（半透明，配合装饰关闭时的圆角遮罩）。
pub const WINDOW_CLEAR: [f32; 4] = [0.0196, 0.051, 0.1137, 0.0];

pub const TITLEBAR_HEIGHT: f32 = 68.0;
pub const SIDEBAR_WIDTH: f32 = 208.0;
pub const PAGE_MARGIN: f32 = 26.0;
pub const PAGE_SPACING: f32 = 16.0;
pub const CARD_MARGIN: f32 = 20.0;
pub const CARD_RADIUS: f32 = 18.0;
pub const SURFACE_RADIUS: f32 = 15.0;
pub const BUTTON_RADIUS: f32 = 11.0;
pub const NAV_HEIGHT: f32 = 50.0;
pub const BUTTON_HEIGHT: f32 = 40.0;

const fn rgb(hex: u32) -> egui::Color32 {
    egui::Color32::from_rgb(
        ((hex >> 16) & 0xFF) as u8,
        ((hex >> 8) & 0xFF) as u8,
        (hex & 0xFF) as u8,
    )
}

fn rgba(hex: u32, alpha: u8) -> egui::Color32 {
    let c = rgb(hex);
    egui::Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
}

/// 原版 14 色 COLORS。
pub mod colors {
    use super::rgba;
    use eframe::egui::Color32;

    pub const WINDOW: Color32 = Color32::from_rgb(0x05, 0x0D, 0x1D);
    pub const SIDEBAR: Color32 = Color32::from_rgb(0x07, 0x12, 0x25);
    pub const PANEL: Color32 = Color32::from_rgb(0x0D, 0x1B, 0x34);
    pub const PANEL_ALT: Color32 = Color32::from_rgb(0x10, 0x24, 0x42);
    pub const STROKE: Color32 = Color32::from_rgb(0x28, 0x46, 0x6B);
    pub const STROKE_BRIGHT: Color32 = Color32::from_rgb(0x3B, 0x78, 0xA5);
    pub const TEXT: Color32 = Color32::from_rgb(0xF4, 0xF7, 0xFF);
    pub const SOFT: Color32 = Color32::from_rgb(0xB9, 0xC7, 0xDB);
    pub const MUTED: Color32 = Color32::from_rgb(0x7D, 0x91, 0xAE);
    pub const CYAN: Color32 = Color32::from_rgb(0x31, 0xD8, 0xF3);
    pub const PURPLE: Color32 = Color32::from_rgb(0x8B, 0x5C, 0xF6);
    pub const GREEN: Color32 = Color32::from_rgb(0x35, 0xE4, 0xA4);
    pub const PINK: Color32 = Color32::from_rgb(0xE6, 0x4C, 0x9D);
    pub const WARNING: Color32 = Color32::from_rgb(0xF3, 0xC9, 0x69);

    /// GlassCard 三段渐变（135°）。
    pub fn glass_stops() -> [Color32; 3] {
        [
            rgba(0x152F50, 218),
            rgba(0x0F2242, 228),
            rgba(0x1B1449, 210),
        ]
    }

    /// AuroraCard：左下青绿 → 右上紫。
    pub fn aurora_stops() -> [Color32; 3] {
        [
            rgba(0x0A445B, 225),
            rgba(0x0F2345, 235),
            rgba(0x33145D, 225),
        ]
    }

    pub const GLASS_BORDER: Color32 = Color32::from_rgb(0x31, 0x5D, 0x88);
    pub const AURORA_BORDER: Color32 = Color32::from_rgb(0x42, 0x6D, 0xB1);
    pub const DANGER_BORDER: Color32 = Color32::from_rgb(0xC8, 0x55, 0x91);

    pub fn danger_bg() -> Color32 {
        rgba(0x7E2553, 190)
    }

    pub fn nav_selected_a() -> Color32 {
        rgba(0x3F42A1, 210)
    }

    pub fn nav_selected_b() -> Color32 {
        rgba(0x401F6B, 185)
    }
}

/// 安装全局样式与字体。
pub fn install(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    // 默认字体已含拉丁字母；中文需要系统雅黑，缺失时退回默认（计划 §2.2）。
    if let Some((name, data)) = load_system_yahei() {
        fonts
            .font_data
            .insert(name.clone(), egui::FontData::from_owned(data));
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, name.clone());
        fonts
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default()
            .push(name);
    }
    ctx.set_fonts(fonts);

    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.panel_fill = colors::WINDOW;
    style.visuals.window_fill = colors::WINDOW;
    style.visuals.override_text_color = Some(colors::TEXT);
    style.visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, colors::STROKE);
    style.visuals.widgets.inactive.bg_fill = rgba(0x1E365B, 185);
    style.visuals.widgets.inactive.bg_stroke =
        egui::Stroke::new(1.0_f32, colors::STROKE_BRIGHT);
    style.visuals.widgets.hovered.bg_fill = rgba(0x2B4874, 220);
    style.visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, colors::STROKE_BRIGHT);
    style.visuals.widgets.active.bg_fill = colors::PURPLE;
    style.visuals.selection.bg_fill = colors::PURPLE;
    style.visuals.window_rounding = egui::Rounding::same(SURFACE_RADIUS);
    style.spacing.item_spacing = egui::vec2(10.0, 8.0);
    style.spacing.button_padding = egui::vec2(17.0, 8.0);
    ctx.set_style(style);
}

fn load_system_yahei() -> Option<(String, Vec<u8>)> {
    let candidates = [
        "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\msyhbd.ttc",
        "C:\\Windows\\Fonts\\simhei.ttf",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            return Some(("Microsoft YaHei UI".to_string(), bytes));
        }
    }
    None
}

/// 注册用户自带字体（进程私有语义在 Win32 侧另做，这里只喂给 egui）。
pub fn install_custom_font(ctx: &egui::Context, bytes: &[u8]) {
    let mut fonts = egui::FontDefinitions::default();
    fonts
        .font_data
        .insert("custom".to_string(), egui::FontData::from_owned(bytes.to_vec()));
    fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default()
        .insert(0, "custom".to_string());
    ctx.set_fonts(fonts);
}

/// 画窗口背景（圆角遮罩，避免 DWM 直角溢出）。
pub fn paint_background(ctx: &egui::Context) {
    let screen = ctx.screen_rect();
    let painter = ctx.layer_painter(egui::LayerId::background());
    painter.rect_filled(
        screen.shrink(0.5),
        egui::Rounding::same(SURFACE_RADIUS),
        colors::WINDOW,
    );
}

/// 三段线性渐变的网格形状（左→右），用于卡片背景。
pub fn gradient_mesh(rect: egui::Rect, stops: [egui::Color32; 3]) -> egui::Shape {
    const STEPS: usize = 24;
    let mut mesh = egui::Mesh::default();
    for index in 0..=STEPS {
        let t = index as f32 / STEPS as f32;
        let color = stop_color(stops, t);
        let x = egui::lerp(rect.left()..=rect.right(), t);
        mesh.colored_vertex(egui::pos2(x, rect.top()), color);
        mesh.colored_vertex(egui::pos2(x, rect.bottom()), color);
        if index < STEPS {
            let base = (index * 2) as u32;
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base + 1, base + 3, base + 2);
        }
    }
    egui::Shape::mesh(mesh)
}

fn stop_color(stops: [egui::Color32; 3], t: f32) -> egui::Color32 {
    if t <= 0.58 {
        stops[0].lerp_to_gamma(stops[1], (t / 0.58).clamp(0.0, 1.0))
    } else {
        stops[1].lerp_to_gamma(stops[2], ((t - 0.58) / 0.42).clamp(0.0, 1.0))
    }
}

/// 四个圆角的遮罩（用窗口底色填充圆角外的区域，得到真正的圆角）。
pub fn corner_masks(rect: egui::Rect, radius: f32, fill: egui::Color32) -> Vec<egui::Shape> {
    const SEGMENTS: usize = 6;
    let r = radius.min(rect.width() * 0.5).min(rect.height() * 0.5);
    let corners = [
        (rect.left_top(), 1.0f32, 1.0f32),
        (rect.right_top(), -1.0, 1.0),
        (rect.right_bottom(), -1.0, -1.0),
        (rect.left_bottom(), 1.0, -1.0),
    ];
    let mut shapes = Vec::new();
    for (corner, sx, sy) in corners {
        let center = egui::pos2(corner.x + sx * r, corner.y + sy * r);
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(corner, fill);
        for step in 0..=SEGMENTS {
            let angle = std::f32::consts::FRAC_PI_2 * (step as f32 / SEGMENTS as f32);
            let point = egui::pos2(
                center.x - sx * r * angle.cos(),
                center.y - sy * r * angle.sin(),
            );
            mesh.colored_vertex(point, fill);
            if step < SEGMENTS {
                mesh.add_triangle(0, step as u32 + 1, step as u32 + 2);
            }
        }
        shapes.push(egui::Shape::mesh(mesh));
    }
    shapes
}
