//! 设计 token 与全局样式：Night Console（夜航控制台）。
//!
//! 依据 docs/ui/DESIGN_DIRECTION.md §2/§3：近黑石墨底、1px 细线、唯一琥珀行动色，
//! 30 段 LED 光谱是界面唯一彩色元素（紫蓝渐变与玻璃拟态全部移除）。
//! 页面里不写颜色/尺寸字面量，一律从这里取，改方向只改这一处。

#![allow(dead_code)]

use eframe::egui;

/// 窗口清屏色 = ink #07090D（不透明；无边框窗口自己画圆角）。
pub const WINDOW_CLEAR: [f32; 4] = [7.0 / 255.0, 9.0 / 255.0, 13.0 / 255.0, 1.0];

/// 窗口圆角（DWM 直角溢出用自绘遮罩处理）。
pub const WINDOW_RADIUS: f32 = 12.0;

pub const TITLEBAR_HEIGHT: f32 = 56.0;
pub const SIDEBAR_WIDTH: f32 = 196.0;
pub const PAGE_MARGIN: f32 = 28.0;
pub const PAGE_SPACING: f32 = 16.0;
pub const CARD_MARGIN: f32 = 24.0;
pub const CARD_RADIUS: f32 = 16.0;
pub const CONTROL_RADIUS: f32 = 10.0;
pub const NAV_HEIGHT: f32 = 44.0;
pub const CONTROL_HEIGHT: f32 = 32.0;
pub const PRIMARY_HEIGHT: f32 = 36.0;
pub const ROW_HEIGHT: f32 = 44.0;
pub const FOCUS_WIDTH: f32 = 2.0;
pub const CHECKBOX_SIZE: f32 = 16.0;

/// 4 px 基准间距：4 / 8 / 12 / 16 / 24 / 32。
pub mod space {
    pub const XS: f32 = 4.0;
    pub const S: f32 = 8.0;
    pub const M: f32 = 12.0;
    pub const L: f32 = 16.0;
    pub const XL: f32 = 24.0;
    pub const XXL: f32 = 32.0;
}

pub mod colors {
    use eframe::egui::Color32;

    pub const INK: Color32 = Color32::from_rgb(0x07, 0x09, 0x0D);
    pub const SURFACE: Color32 = Color32::from_rgb(0x0E, 0x12, 0x18);
    pub const RAISED: Color32 = Color32::from_rgb(0x15, 0x1B, 0x24);
    pub const RAISED_HOVER: Color32 = Color32::from_rgb(0x1B, 0x23, 0x2E);
    pub const HAIRLINE: Color32 = Color32::from_rgb(0x23, 0x2B, 0x36);
    pub const HAIRLINE_STRONG: Color32 = Color32::from_rgb(0x35, 0x40, 0x4E);
    pub const TEXT: Color32 = Color32::from_rgb(0xED, 0xF2, 0xF8);
    pub const SOFT: Color32 = Color32::from_rgb(0xA9, 0xB4, 0xC3);
    // 设计稿为 #6B7686，实测对 ink 仅 4.33:1；抬到 #737E8B 才过 4.5:1 正文对比度门槛。
    pub const MUTED: Color32 = Color32::from_rgb(0x73, 0x7E, 0x8B);
    /// 唯一行动色：主按钮、当前页、焦点环。
    pub const ACCENT: Color32 = Color32::from_rgb(0xF2, 0xA3, 0x3C);
    pub const ACCENT_HOVER: Color32 = Color32::from_rgb(0xFF, 0xB8, 0x5E);
    pub const ACCENT_DIM: Color32 = Color32::from_rgb(0x5A, 0x3D, 0x18);
    /// 设备在线、进度、实时值。
    pub const SIGNAL: Color32 = Color32::from_rgb(0x5A, 0xD1, 0xE6);
    pub const DANGER: Color32 = Color32::from_rgb(0xE2, 0x60, 0x6E);
    pub const DANGER_BG: Color32 = Color32::from_rgb(0x2A, 0x16, 0x1A);
    pub const SUCCESS: Color32 = Color32::from_rgb(0x43, 0xCE, 0x97);

    /// LED 光谱四色：只用于 LED 光谱条与场景预览，不做背景色。
    pub const LED: [Color32; 4] = [
        Color32::from_rgb(0x26, 0xE7, 0xE1),
        Color32::from_rgb(0x34, 0xA9, 0xFF),
        Color32::from_rgb(0x76, 0x5C, 0xF7),
        Color32::from_rgb(0xE4, 0x44, 0xD2),
    ];

    pub const TRANSPARENT: Color32 = Color32::TRANSPARENT;

    /// 半透明叠加（hover 底色之类），a 为 0..=255。
    pub fn with_alpha(base: Color32, alpha: u8) -> Color32 {
        Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), alpha)
    }
}

/// 展示字体族（雅黑 Bold；缺失时回落常规字重，族名始终存在）。
pub const DISPLAY_FAMILY: &str = "halo-display";

/// 展示字体（页面标题、曲名）。
pub fn display(size: f32) -> egui::FontId {
    egui::FontId::new(scaled(size), egui::FontFamily::Name(DISPLAY_FAMILY.into()))
}

/// 正文字体。
pub fn body(size: f32) -> egui::FontId {
    egui::FontId::new(scaled(size), egui::FontFamily::Proportional)
}

/// 等宽数字（时间、音量、固件版本），避免数值跳动。
pub fn number(size: f32) -> egui::FontId {
    egui::FontId::new(scaled(size), egui::FontFamily::Monospace)
}

/// 1px 分隔线。
pub fn hairline() -> egui::Stroke {
    egui::Stroke::new(1.0_f32, colors::HAIRLINE)
}

/// 安装字体与全局样式。调用一次（每帧调用会重建字体图集）。
pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(build_fonts(None));
    apply_style(ctx);
}

fn apply_style(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = colors::INK;
    visuals.window_fill = colors::SURFACE;
    visuals.extreme_bg_color = colors::INK;
    visuals.faint_bg_color = colors::RAISED;
    visuals.code_bg_color = colors::RAISED;
    visuals.override_text_color = Some(colors::TEXT);
    visuals.selection.bg_fill = colors::with_alpha(colors::ACCENT, 90);
    visuals.selection.stroke = egui::Stroke::new(1.0_f32, colors::ACCENT);
    visuals.window_stroke = hairline();
    visuals.window_rounding = egui::Rounding::same(CARD_RADIUS);
    visuals.menu_rounding = egui::Rounding::same(CARD_RADIUS);
    // 方向要求：不使用投影。
    visuals.popup_shadow = egui::epaint::Shadow::NONE;
    visuals.window_shadow = egui::epaint::Shadow::NONE;
    visuals.widgets.noninteractive.bg_fill = colors::SURFACE;
    visuals.widgets.noninteractive.bg_stroke = hairline();
    visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, colors::TEXT);
    visuals.widgets.noninteractive.rounding = egui::Rounding::same(CONTROL_RADIUS);
    visuals.widgets.inactive.bg_fill = colors::RAISED;
    visuals.widgets.inactive.weak_bg_fill = colors::RAISED;
    visuals.widgets.inactive.bg_stroke = hairline();
    visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, colors::SOFT);
    visuals.widgets.inactive.rounding = egui::Rounding::same(CONTROL_RADIUS);
    visuals.widgets.hovered.bg_fill = colors::RAISED_HOVER;
    visuals.widgets.hovered.weak_bg_fill = colors::RAISED_HOVER;
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, colors::HAIRLINE_STRONG);
    visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0_f32, colors::TEXT);
    visuals.widgets.hovered.rounding = egui::Rounding::same(CONTROL_RADIUS);
    visuals.widgets.active.bg_fill = colors::RAISED_HOVER;
    visuals.widgets.active.weak_bg_fill = colors::RAISED_HOVER;
    visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0_f32, colors::ACCENT);
    visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0_f32, colors::TEXT);
    visuals.widgets.active.rounding = egui::Rounding::same(CONTROL_RADIUS);
    visuals.widgets.open.bg_fill = colors::RAISED;
    visuals.widgets.open.bg_stroke = egui::Stroke::new(1.0_f32, colors::HAIRLINE_STRONG);
    visuals.widgets.open.fg_stroke = egui::Stroke::new(1.0_f32, colors::TEXT);
    visuals.widgets.open.rounding = egui::Rounding::same(CONTROL_RADIUS);
    style.visuals = visuals;

    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.interact_size = egui::vec2(theme_min_interact(), theme_min_interact());
    style.spacing.indent = 16.0;

    // 字号阶梯：26/22 展示、18 标题、14 正文、12 说明、13/22 等宽。
    style.text_styles = [
        (egui::TextStyle::Heading, display(20.0)),
        (egui::TextStyle::Body, body(14.0)),
        (egui::TextStyle::Button, body(14.0)),
        (egui::TextStyle::Small, body(12.0)),
        (egui::TextStyle::Monospace, number(13.0)),
    ]
    .into();
    ctx.set_style(style);
}

const fn theme_min_interact() -> f32 {
    32.0
}

/// 沙箱/字体缺失时的兜底：始终返回可用的 FontDefinitions。
fn build_fonts(custom: Option<(&str, Vec<u8>)>) -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    let regular = read_first(&[
        "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\simhei.ttf",
    ]);
    let bold = read_first(&["C:\\Windows\\Fonts\\msyhbd.ttc"]).or_else(|| regular.clone());
    let mono = read_first(&[
        "C:\\Windows\\Fonts\\consola.ttf",
        "C:\\Windows\\Fonts\\CascadiaMono.ttf",
    ]);

    let regular_name = match regular {
        Some(bytes) => {
            fonts.font_data.insert(
                "halo-regular".to_string(),
                egui::FontData::from_owned(bytes),
            );
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "halo-regular".to_string());
            "halo-regular".to_string()
        }
        None => "Ubuntu-Light".to_string(),
    };
    let display_name = match bold {
        Some(bytes) => {
            fonts
                .font_data
                .insert("halo-bold".to_string(), egui::FontData::from_owned(bytes));
            "halo-bold".to_string()
        }
        None => regular_name.clone(),
    };
    fonts.families.insert(
        egui::FontFamily::Name(DISPLAY_FAMILY.into()),
        vec![display_name, regular_name.clone()],
    );
    // Consolas 没有中文字形：日志正文走 theme::number()（Monospace 族），
    // 没有 CJK 回退时中文会整片渲染成豆腐块（□）。把装了 msyh 的 halo-regular
    // 插在等宽字形之后——拉丁仍是 Consolas，中文字形落到雅黑。
    let mono_installed = if let Some(bytes) = mono {
        fonts
            .font_data
            .insert("halo-mono".to_string(), egui::FontData::from_owned(bytes));
        true
    } else {
        false
    };
    // 只有字体真的装进去了才可以引用，否则 egui 会因为找不到字形名 panic。
    let has_cjk_fallback = fonts.font_data.contains_key("halo-regular");
    let mono_family = fonts
        .families
        .entry(egui::FontFamily::Monospace)
        .or_default();
    if mono_installed {
        mono_family.insert(0, "halo-mono".to_string());
    }
    if has_cjk_fallback {
        let index = if mono_installed { 1 } else { mono_family.len() };
        mono_family.insert(index.min(mono_family.len()), "halo-regular".to_string());
    }
    if let Some((name, bytes)) = custom {
        fonts
            .font_data
            .insert(name.to_string(), egui::FontData::from_owned(bytes));
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, name.to_string());
    }
    fonts
}

fn read_first(paths: &[&str]) -> Option<Vec<u8>> {
    for path in paths {
        if let Ok(bytes) = std::fs::read(path) {
            if !bytes.is_empty() {
                return Some(bytes);
            }
        }
    }
    None
}

/// 注册用户自带字体（进程私有语义在 Win32 侧另做，这里只喂给 egui）。
pub fn install_custom_font(ctx: &egui::Context, name: &str, bytes: &[u8]) {
    ctx.set_fonts(build_fonts(Some((name, bytes.to_vec()))));
    apply_style(ctx);
}

/// 画窗口背景：ink 底 + 圆角遮罩 + 1px 外框（无边框窗口的边界定义）。
pub fn paint_background(ctx: &egui::Context) {
    let screen = ctx.screen_rect();
    let painter = ctx.layer_painter(egui::LayerId::background());
    let rect = screen.shrink(0.5);
    painter.rect_filled(rect, egui::Rounding::same(WINDOW_RADIUS), colors::INK);
    painter.rect_stroke(
        rect,
        egui::Rounding::same(WINDOW_RADIUS),
        egui::Stroke::new(1.0_f32, colors::HAIRLINE),
    );
    for shape in corner_masks(rect, WINDOW_RADIUS, colors::INK) {
        painter.add(shape);
    }
}

/// 圆角遮罩：用窗口底色填掉圆角外的四角（透明窗口下得到真正的圆角）。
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contrast_tokens_stay_in_night_console_range() {
        // 正文 text/ink ≈ 15:1，soft/ink ≈ 8.5:1，muted/ink ≥ 4.5:1（设计 §2 的硬指标）。
        for (label, color) in [
            ("text", colors::TEXT),
            ("soft", colors::SOFT),
            ("muted", colors::MUTED),
            ("accent", colors::ACCENT),
        ] {
            let ratio = contrast_ratio(color, colors::INK);
            assert!(
                ratio >= 4.5,
                "{label} 对 ink 的对比度只有 {ratio:.2}:1，低于 4.5"
            );
        }
    }

    #[test]
    fn spacing_scale_is_4px_based() {
        for value in [
            space::XS,
            space::S,
            space::M,
            space::L,
            space::XL,
            space::XXL,
        ] {
            assert_eq!(value % 4.0, 0.0);
        }
    }

    fn contrast_ratio(a: egui::Color32, b: egui::Color32) -> f32 {
        let la = luminance(a);
        let lb = luminance(b);
        let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    fn luminance(color: egui::Color32) -> f32 {
        fn channel(value: u8) -> f32 {
            let c = value as f32 / 255.0;
            if c <= 0.039_28 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
    }
}

thread_local! {
    static FONT_SCALE: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
}

pub fn set_font_scale(percent: i64) {
    FONT_SCALE.set(percent.clamp(80, 125) as f32 / 100.0);
}

fn scaled(size: f32) -> f32 {
    size * FONT_SCALE.get()
}
