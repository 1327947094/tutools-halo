//! 概览页：一屏回答「设备在不在、在放什么、歌词同步到哪一行」。
//!
//! 布局照原始 Python 应用的控制中心：标题 + 三张固定高度卡片
//! （正在播放 7/12、Halo PixelBar 5/12、通栏歌词预览），整页不滚动。
//! 卡片高度按窗口可用高度分配，最小窗口 1040x680 也放得下。

use eframe::egui;

use crate::artwork;
use crate::controller::HaloController;
use crate::player_worker::PlayerView;
use crate::ui::pages::page_title;
use crate::ui::theme::{self, colors};
use crate::ui::widgets::{self, Chip};

pub fn show(ui: &mut egui::Ui, controller: &mut HaloController) {
    page_title(ui, "控制中心", "设备 · 播放器 · 歌词同步");

    let gap = theme::PAGE_SPACING;
    // 用「内容区底边 - 当前光标」算可用高度，避免把窗口外边距重复算进来。
    let available = (ui.max_rect().bottom() - ui.cursor().min.y - 16.0).max(200.0);
    let lyrics_height = (available * 0.25).clamp(132.0, 176.0);
    let row_height = (available - lyrics_height - gap).max(220.0);

    widgets::columns(ui, &[7.0, 5.0], gap, |columns| {
        player_panel(&mut columns[0], controller, row_height);
        device_panel(&mut columns[1], controller, row_height);
    });

    ui.add_space(gap);
    lyrics_panel(ui, controller, (available - row_height - gap).max(96.0));
}

fn player_panel(ui: &mut egui::Ui, controller: &mut HaloController, height: f32) {
    let view = controller.player().clone();
    let connected = controller.device().connected;
    let player_key = controller.settings().lyrics.source.clone();
    let elapsed_ms = controller.player_view_at().elapsed().as_millis() as i64;
    let position = if view.playing && view.duration_ms > 0 {
        (view.position_ms + elapsed_ms).min(view.duration_ms)
    } else {
        view.position_ms
    };
    let has_track = view.has_track();

    let mut body = widgets::panel_fixed(ui, height);
    let inner_height = (height - theme::CARD_MARGIN * 2.0).max(1.0);
    let compact = inner_height < 340.0;
    if compact {
        // 紧凑档把控件间距归零，全部用显式 add_space：
        // egui 默认的 8 px item_spacing 在 1040×680 会把底部按钮挤出卡片。
        body.spacing_mut().item_spacing.y = 0.0;
    }

    body.horizontal(|ui| {
        ui.label(
            egui::RichText::new("正在播放")
                .font(theme::body(15.0))
                .color(colors::TEXT),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            widgets::spectrum_glyph(ui, 14.0, connected, view.playing);
        });
    });
    let (header_gap, footer_gap, controls_size) = if compact {
        (4.0, 4.0, 40.0)
    } else {
        (theme::space::L, theme::space::M, 56.0)
    };
    body.add_space(header_gap);

    if !has_track {
        // 没有曲目时把播放器图标放在卡片中央（原版「等待播放器」的构图）：
        // 图标仍然来自用户机器上的播放器 exe，取不到就画默认音符。
        let icon_size = (inner_height - 118.0).clamp(96.0, 150.0);
        body.add_space(((inner_height - 24.0 - icon_size - 56.0) / 2.0).max(0.0));
        body.vertical_centered(|ui| {
            artwork::cover_with_badge(
                ui,
                icon_size,
                &view.artwork_url,
                &view.artwork,
                &player_key,
                crate::player_icons::label(&player_key),
            );
            ui.add_space(theme::space::S);
            ui.label(
                egui::RichText::new("未检测到播放器")
                    .size(14.0)
                    .color(colors::SOFT),
            );
            ui.add_space(theme::space::XS);
            ui.label(
                egui::RichText::new("到「歌词」页切换来源，或先播放一首歌")
                    .size(12.0)
                    .color(colors::MUTED),
            );
        });
        if let Some(error) = view.error.as_deref() {
            body.add_space(theme::space::XS);
            body.add(
                egui::Label::new(egui::RichText::new(error).size(11.5).color(colors::DANGER))
                    .truncate(),
            );
        }
        return;
    }

    // 固定栈 = 标题行 + 上下间距 + 时间行 + 进度条 + 控制按钮 + 控件间距。
    let fixed_stack = 24.0
        + header_gap
        + footer_gap
        + 17.0
        + 20.0
        + controls_size
        + if compact { 28.0 } else { 56.0 };
    // 紧凑档按实测留 180 px 给固定栈（egui 的控件间距比理论值大），
    // 视觉尺寸在 1040×680 约 100 px，仍然认得出来是封面。
    let cover_size = if compact {
        (inner_height - 136.0).clamp(72.0, 216.0)
    } else {
        (inner_height - fixed_stack - 26.0).clamp(88.0, 216.0)
    };

    body.horizontal_top(|ui| {
        artwork::cover_with_badge(
            ui,
            cover_size,
            &view.artwork_url,
            &view.artwork,
            &player_key,
            crate::player_icons::label(&player_key),
        );
        ui.add_space(theme::space::L);
        ui.vertical(|ui| {
            ui.set_width(ui.available_width().max(120.0));
            if has_track {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(view.display_title())
                            .font(theme::display(22.0))
                            .color(colors::TEXT),
                    )
                    .truncate(),
                );
                ui.add_space(theme::space::S);
                let artist = if view.artist.is_empty() {
                    "未知艺术家".to_string()
                } else {
                    view.artist.clone()
                };
                ui.add(
                    egui::Label::new(egui::RichText::new(artist).size(13.0).color(colors::SOFT))
                        .truncate(),
                );
                if !view.album.is_empty() {
                    ui.add_space(2.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(view.album.clone())
                                .size(12.0)
                                .color(colors::MUTED),
                        )
                        .truncate(),
                    );
                }
                ui.add_space(theme::space::M);
                lyric_sync_row(ui, &view);
                ui.add_space(theme::space::XS);
                widgets::muted(ui, status_label(view.status));
            } else {
                widgets::empty_state(ui, "未检测到播放器", "到「歌词」页切换来源，或先播放一首歌");
            }
        });
    });

    body.add_space(footer_gap);
    body.horizontal(|ui| {
        ui.label(
            egui::RichText::new(format_time(position))
                .font(theme::number(12.0))
                .color(colors::MUTED),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new(format_time(view.duration_ms))
                    .font(theme::number(12.0))
                    .color(colors::MUTED),
            );
        });
    });
    if let Some(target) = body
        .add_enabled_ui(player_key != "kuwo", |ui| {
            widgets::media_progress(ui, position, view.duration_ms)
        })
        .inner
    {
        controller.player_seek(target);
    }

    body.add_space(footer_gap);
    body.horizontal(|ui| {
        let button_gap = if compact { 12.0 } else { 18.0 };
        let prev = if compact { 36.0 } else { 40.0 };
        let play = controls_size;
        let total = prev * 2.0 + play + button_gap * 2.0;
        ui.add_space(((ui.available_width() - total) / 2.0).max(0.0));

        if transport_button(ui, prev, Transport::Previous, false) {
            controller.player_previous();
        }
        ui.add_space(button_gap);
        if transport_button(ui, play, Transport::Play, view.playing) {
            controller.player_play_pause();
        }
        ui.add_space(button_gap);
        if transport_button(ui, prev, Transport::Next, false) {
            controller.player_next();
        }
    });

    if let Some(error) = view.error.as_deref() {
        body.add_space(if compact { 2.0 } else { theme::space::XS });
        body.add(
            egui::Label::new(egui::RichText::new(error).size(11.5).color(colors::DANGER))
                .truncate(),
        );
    }
}

fn lyric_sync_row(ui: &mut egui::Ui, view: &PlayerView) {
    let line_count = view.document.lines.len();
    ui.horizontal(|ui| {
        let (text, color) = if line_count > 0 {
            (format!("已加载 {line_count} 行歌词"), colors::SIGNAL)
        } else {
            ("暂无内嵌歌词".to_string(), colors::MUTED)
        };
        let (dot, _) = ui.allocate_exact_size(egui::vec2(7.0, 7.0), egui::Sense::hover());
        ui.painter().circle_filled(dot.center(), 3.0, color);
        ui.add_space(2.0);
        ui.label(egui::RichText::new(text).size(12.0).color(color));
    });
}

fn device_panel(ui: &mut egui::Ui, controller: &mut HaloController, height: f32) {
    let connected = controller.device().connected;
    let detail = controller.device().detail_text.clone();
    let devices = controller.device().devices.clone();
    let selected = controller.device().selected.clone();
    let error = controller.device().last_error.clone();
    let playing = controller.player().playing;
    let clock = controller.device().clock_status.clone();
    let mut body = widgets::panel_fixed(ui, height);
    let compact = height < 420.0;
    body.spacing_mut().item_spacing.y = if compact { 0.0 } else { 6.0 };
    let chip = if connected {
        ("已连接", Chip::Online)
    } else {
        ("离线", Chip::Offline)
    };
    widgets::card_header(&mut body, "Halo PixelBar", Some(chip));
    body.add_space(if compact { 4.0 } else { theme::space::M });

    // 均衡器吃掉卡内剩余高度；下方固定栈约 240 px（选择框/VID/状态/按钮/同步）。
    // 按钮与同步区整体比状态行低 20 px（视觉分隔），各信息行间距也比默认略大，
    // reserve 一并加回，避免把底部顶出卡片。
    let reserve = if compact { 203.0 } else { 246.0 };
    let equalizer_height = (body.available_height() - reserve).clamp(48.0, 240.0);
    widgets::led_equalizer(&mut body, equalizer_height, connected, playing);
    body.add_space(if compact { 10.0 } else { theme::space::M });

    let current = selected
        .as_deref()
        .and_then(|id| devices.iter().find(|entry| entry.selection_id == id))
        .map(|entry| entry.label.clone())
        .unwrap_or_else(|| {
            if devices.is_empty() {
                "尚未扫描到音响".to_string()
            } else {
                "选择音响".to_string()
            }
        });
    egui::ComboBox::from_id_salt("overview-device-combo")
        .selected_text(egui::RichText::new(current).size(13.0).color(colors::SOFT))
        .width(body.available_width())
        .show_ui(&mut body, |ui| {
            for entry in &devices {
                let picked = selected.as_deref() == Some(entry.selection_id.as_str());
                if ui.selectable_label(picked, entry.label.clone()).clicked() {
                    controller.connect_device(&entry.selection_id);
                }
            }
            if devices.is_empty() {
                ui.label(
                    egui::RichText::new("没有发现 Halo HID 接口")
                        .size(12.0)
                        .color(colors::MUTED),
                );
            }
        });

    body.add_space(8.0);
    if connected {
        widgets::muted(
            &mut body,
            if clock.is_empty() {
                "等待音响校时"
            } else {
                &clock
            },
        );
    } else {
        widgets::muted(&mut body, "通过 USB 连接音响后扫描");
    }
    body.add_space(6.0);
    let status_text = if connected {
        if detail.starts_with("已连接") {
            detail.clone()
        } else {
            format!("已连接  {detail}")
        }
    } else if detail.is_empty() {
        "未连接".to_string()
    } else {
        detail.clone()
    };
    body.add(
        egui::Label::new(
            egui::RichText::new(status_text)
                .size(12.0)
                .color(if connected {
                    colors::SUCCESS
                } else {
                    colors::MUTED
                }),
        )
        .truncate(),
    );

    body.add_space(if compact { 9.0 } else { theme::space::M });
    let scan_only =
        !connected && !controller.device().retrying && devices.is_empty() && selected.is_none();
    body.horizontal(|ui| {
        if connected {
            if widgets::danger_button(ui, "断开设备") {
                controller.toggle_connection();
            }
        } else if controller.device().retrying {
            if widgets::danger_button(ui, "停止重连") {
                controller.toggle_connection();
            }
        } else if widgets::primary_button(
            ui,
            if scan_only {
                "扫描音响"
            } else {
                "连接设备"
            },
        ) {
            controller.toggle_connection();
        }
        if connected {
            if widgets::button(ui, "校时") {
                controller.sync_clock();
            }
        } else if !scan_only && widgets::button(ui, "扫描") {
            controller.scan_devices();
        }
        if connected && widgets::button(ui, "刷新") {
            controller.refresh_device();
        }
    });

    body.add_space(if compact { 4.0 } else { theme::space::M });
    widgets::separator(&mut body);
    body.add_space(if compact { 4.0 } else { theme::space::S });
    body.horizontal(|ui| {
        widgets::section_label(ui, "同步控制");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut enabled = controller.settings().lyrics.sync_enabled;
            if widgets::checkbox(ui, &mut enabled, "启用") {
                controller.set_sync_enabled(enabled);
            }
        });
    });

    if let Some(error) = error {
        body.add_space(theme::space::S);
        widgets::inline_error(&mut body, &error);
    }
}

fn lyrics_panel(ui: &mut egui::Ui, controller: &mut HaloController, height: f32) {
    let view = controller.player().clone();
    let sent = controller.device().lyric_text.clone();

    let mut body = widgets::panel_fixed(ui, height);
    let chip = if !controller.settings().lyrics.sync_enabled {
        ("同步已关闭", Chip::Offline)
    } else if !controller.device().connected {
        ("等待连接", Chip::Offline)
    } else if !view.current_text.is_empty() && sent.as_deref() == Some(view.current_text.as_str()) {
        ("已下发", Chip::Online)
    } else {
        ("未下发", Chip::Offline)
    };
    widgets::card_header(&mut body, "歌词预览", Some(chip));

    let current = if view.current_text.is_empty() {
        "等待歌词…".to_string()
    } else {
        view.current_text.clone()
    };
    let next = if view.next_text.is_empty() {
        "（没有下一行）".to_string()
    } else {
        view.next_text.clone()
    };
    // 卡头已经占掉一行，剩余空间里把两行歌词放到视觉中心。
    let remaining = body.available_height();
    let stack = if height < 150.0 { 46.0 } else { 58.0 };
    body.add_space(((remaining - stack) / 2.0).max(0.0));
    let compact = height < 150.0;
    let current_size = if compact { 18.0 } else { 22.0 };
    let next_size = if compact { 13.0 } else { 15.0 };
    body.vertical_centered(|ui| {
        ui.add(
            egui::Label::new(
                egui::RichText::new(current)
                    .font(theme::display(current_size))
                    .color(colors::TEXT),
            )
            .truncate(),
        );
        ui.add_space(if compact { 4.0 } else { theme::space::S });
        ui.add(
            egui::Label::new(
                egui::RichText::new(next)
                    .font(theme::body(next_size))
                    .color(colors::MUTED),
            )
            .truncate(),
        );
    });
}

enum Transport {
    Previous,
    Play,
    Next,
}

fn transport_button(ui: &mut egui::Ui, size: f32, kind: Transport, playing: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::click());
    let hovered = response.hovered();
    let play_style = matches!(kind, Transport::Play);
    let fill = if play_style {
        if hovered {
            colors::ACCENT_HOVER
        } else {
            colors::ACCENT
        }
    } else if hovered {
        colors::RAISED_HOVER
    } else {
        colors::RAISED
    };
    let icon = if play_style {
        colors::INK
    } else {
        colors::TEXT
    };
    let painter = ui.painter();
    painter.circle_filled(rect.center(), size / 2.0, fill);
    if !play_style {
        painter.circle_stroke(rect.center(), size / 2.0, theme::hairline());
    }
    let center = rect.center();
    match kind {
        Transport::Play if playing => {
            let bar = size * 0.11;
            let height = size * 0.34;
            for offset in [-size * 0.13, size * 0.13] {
                painter.rect_filled(
                    egui::Rect::from_center_size(
                        center + egui::vec2(offset, 0.0),
                        egui::vec2(bar, height),
                    ),
                    egui::Rounding::same(1.0),
                    icon,
                );
            }
        }
        Transport::Play => {
            painter.add(egui::Shape::convex_polygon(
                vec![
                    center + egui::vec2(-size * 0.12, -size * 0.20),
                    center + egui::vec2(-size * 0.12, size * 0.20),
                    center + egui::vec2(size * 0.22, 0.0),
                ],
                icon,
                egui::Stroke::NONE,
            ));
        }
        Transport::Previous | Transport::Next => {
            let direction = if matches!(kind, Transport::Previous) {
                -1.0
            } else {
                1.0
            };
            let tip = center + egui::vec2(direction * size * 0.20, 0.0);
            let base = center + egui::vec2(-direction * size * 0.06, 0.0);
            painter.add(egui::Shape::convex_polygon(
                vec![
                    tip,
                    base + egui::vec2(0.0, -size * 0.18),
                    base + egui::vec2(0.0, size * 0.18),
                ],
                icon,
                egui::Stroke::NONE,
            ));
            painter.rect_filled(
                egui::Rect::from_center_size(
                    center + egui::vec2(-direction * size * 0.16, 0.0),
                    egui::vec2(size * 0.06, size * 0.30),
                ),
                egui::Rounding::same(1.0),
                icon,
            );
        }
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

fn status_label(status: halo_players::PlaybackStatus) -> &'static str {
    match status {
        halo_players::PlaybackStatus::Playing => "播放中",
        halo_players::PlaybackStatus::Paused => "已暂停",
        halo_players::PlaybackStatus::Stopped => "已停止",
        halo_players::PlaybackStatus::Unavailable => "未检测到播放器",
    }
}

fn format_time(milliseconds: i64) -> String {
    let seconds = milliseconds.max(0) / 1000;
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}
