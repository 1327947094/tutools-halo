//! 播放器图标前端：后台从已安装 exe 提图标，UI 只读纹理缓存。
//!
//! 图标来源是用户机器上的播放器可执行文件（见 halo-win::player_icons），
//! 不打包第三方 logo、不联网。提取失败时退回本项目的默认样式。

use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Mutex, OnceLock};

use eframe::egui;

use crate::ui::theme::{self, colors};

/// 播放器 key → 中文名（与 halo-players::registry 的显示名保持一致）。
pub fn label(key: &str) -> &'static str {
    match key {
        "demo" => "内置演示",
        "qqmusic" => "QQ音乐",
        "netease" => "网易云音乐",
        "kugou" => "酷狗音乐",
        "kuwo" => "酷我音乐",
        "soda" => "汽水音乐",
        "lxmusic" => "洛雪音乐",
        "windows" => "系统媒体",
        _ => "播放器",
    }
}

struct IconPayload {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

enum Entry {
    Loading(Receiver<Option<IconPayload>>),
    Ready(egui::TextureHandle),
    Failed,
}

static CACHE: OnceLock<Mutex<HashMap<String, Entry>>> = OnceLock::new();

fn cache() -> &'static Mutex<HashMap<String, Entry>> {
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn spawn_load(key: &str) -> Entry {
    let (sender, receiver) = channel();
    let owned = key.to_string();
    let spawned = std::thread::Builder::new()
        .name("halo-player-icon".to_string())
        .spawn(move || {
            #[cfg(windows)]
            let icon = halo_win::player_icons::player_icon(&owned).map(|icon| IconPayload {
                width: icon.width,
                height: icon.height,
                rgba: icon.rgba,
            });
            #[cfg(not(windows))]
            let icon = {
                let _ = &owned;
                None
            };
            let _ = sender.send(icon);
        });
    if spawned.is_err() {
        Entry::Failed
    } else {
        Entry::Loading(receiver)
    }
}

/// 取图标纹理；第一次调用会起后台线程，未完成时请求下一帧重绘。
pub fn icon_texture(ctx: &egui::Context, key: &str) -> Option<egui::TextureHandle> {
    if key.is_empty() || key == "demo" {
        return None;
    }
    let mut guard = cache().lock().ok()?;
    let entry = match guard.remove(key) {
        Some(entry) => entry,
        None => spawn_load(key),
    };
    match entry {
        Entry::Ready(texture) => {
            guard.insert(key.to_string(), Entry::Ready(texture.clone()));
            Some(texture)
        }
        Entry::Failed => {
            guard.insert(key.to_string(), Entry::Failed);
            None
        }
        Entry::Loading(receiver) => match receiver.try_recv() {
            Ok(Some(payload)) => {
                let image = egui::ColorImage::from_rgba_unmultiplied(
                    [payload.width as usize, payload.height as usize],
                    &payload.rgba,
                );
                let texture = ctx.load_texture(
                    format!("player-icon-{key}"),
                    image,
                    egui::TextureOptions::LINEAR,
                );
                guard.insert(key.to_string(), Entry::Ready(texture.clone()));
                Some(texture)
            }
            Ok(None) => {
                guard.insert(key.to_string(), Entry::Failed);
                None
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                guard.insert(key.to_string(), Entry::Failed);
                None
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                guard.insert(key.to_string(), Entry::Loading(receiver));
                drop(guard);
                ctx.request_repaint_after(std::time::Duration::from_millis(120));
                None
            }
        },
    }
}

/// 画一个矢量音符：字体里没有 ♪ 时用它当默认样式（msyh 缺 U+266A）。
pub fn paint_note(painter: &egui::Painter, center: egui::Pos2, size: f32, color: egui::Color32) {
    let head = center + egui::vec2(-size * 0.14, size * 0.24);
    let radius = size * 0.15;
    painter.circle_filled(head, radius, color);
    let stem_top = head + egui::vec2(radius * 0.9, -size * 0.62);
    painter.line_segment(
        [head + egui::vec2(radius * 0.9, 0.0), stem_top],
        egui::Stroke::new((size * 0.07).max(1.5), color),
    );
    painter.line_segment(
        [stem_top, stem_top + egui::vec2(size * 0.18, size * 0.12)],
        egui::Stroke::new((size * 0.07).max(1.5), color),
    );
}

/// 把图标画进给定矩形；没有图标返回 false，由调用方画默认样式。
pub fn paint_icon_at(ui: &egui::Ui, key: &str, rect: egui::Rect) -> bool {
    let Some(texture) = icon_texture(ui.ctx(), key) else {
        return false;
    };
    ui.painter().image(
        texture.id(),
        rect,
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        egui::Color32::WHITE,
    );
    true
}

/// 歌词页空态用的播放器标记：图标（或默认样式）+ 名称。
pub fn player_mark(ui: &mut egui::Ui, key: &str, size: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(size, size + 26.0),
        egui::Sense::hover(),
    );
    let icon_rect = egui::Rect::from_min_size(rect.min, egui::vec2(size, size));
    let rounding = egui::Rounding::same(theme::CONTROL_RADIUS);
    ui.painter().rect_filled(icon_rect, rounding, colors::RAISED);
    ui.painter().rect_stroke(icon_rect, rounding, theme::hairline());
    let inset = egui::Rect::from_center_size(
        icon_rect.center(),
        egui::vec2(size * 0.62, size * 0.62),
    );
    if !paint_icon_at(ui, key, inset) {
        paint_note(ui.painter(), icon_rect.center(), size * 0.46, colors::MUTED);
    }
    ui.painter().text(
        egui::pos2(rect.center().x, icon_rect.bottom() + 6.0),
        egui::Align2::CENTER_TOP,
        label(key),
        theme::body(12.0),
        colors::SOFT,
    );
    response
}
