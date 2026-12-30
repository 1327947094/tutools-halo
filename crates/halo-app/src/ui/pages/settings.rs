//! 设置与诊断页：启动 / 外观 / 歌词与设备 / 诊断四组行式布局。
//!
//! 布局依据 docs/ui/DESIGN_DIRECTION.md §4「设置」：每行 44 px，左标题（13.5 px TEXT）
//! + 一行说明（12 px MUTED），右控件右对齐；任意窗口宽度不出现横向溢出。
//!
//! 每个控件都落在真实设置字段上（crates/halo-core/src/config.rs 的 AppSettings），
//! 注释里写清「写哪个字段、调哪个系统接口」；做不到真实生效的控件不放。

use std::path::{Path, PathBuf};

use eframe::egui;

use halo_players::registry::PLAYER_OPTIONS;

use crate::controller::HaloController;
use crate::ui::pages::page_title;
use crate::ui::theme::{self, colors};
use crate::ui::widgets;

/// 文本输入框的跨帧缓冲键：放在 egui 临时存储里，用户点「保存 / 添加」才写进设置。
const ARTWORK_PATH_ID: &str = "settings-artwork-path";
const FONT_PATH_ID: &str = "settings-font-path";
const SCENE_DIR_ID: &str = "settings-scene-directory";
const LYRIC_ADD_ID: &str = "settings-lyric-add";
/// 「恢复默认设置」的二次确认展开状态。
const RESET_CONFIRM_ID: &str = "settings-reset-confirm";
/// 重连间隔滑杆「拖动中、尚未落盘」的脏标记。
const RECONNECT_DIRTY_ID: &str = "settings-reconnect-dirty";
/// 卸载入口检测结果的缓存键（每 5 秒最多读一次盘，见 cached_uninstaller）。
const UNINSTALL_CACHE_ID: &str = "settings-uninstall-cache";

pub fn show(ui: &mut egui::Ui, controller: &mut HaloController) {
    // Night Console 是纯深色界面，但 eframe 会把系统主题原样交给 egui：系统设为浅色时
    // egui 会换成默认浅色样式，输入框、下拉框、滚动条全变白。本页进入时校正一次
    // （深色时什么也不做）；style 是按主题现取的，所以本帧后续控件立刻用深色样式。
    if ui.ctx().theme() != egui::Theme::Dark {
        ui.ctx().set_theme(egui::Theme::Dark);
    }

    page_title(ui, "设置与诊断", "");
    let id = ui.id().with("settings-section");
    let mut section = ui.data(|data| data.get_temp::<usize>(id)).unwrap_or(0);
    ui.horizontal_wrapped(|ui| {
        for (index, title) in ["启动", "外观", "歌词与设备", "诊断"].iter().enumerate() {
            if widgets::choice_button(ui, title, section == index) {
                section = index;
            }
        }
    });
    ui.data_mut(|data| data.insert_temp(id, section));
    ui.add_space(theme::space::M);
    match section {
        1 => appearance_panel(ui, controller),
        2 => lyrics_panel(ui, controller),
        3 => diagnostics_panel(ui, controller),
        _ => startup_panel(ui, controller),
    }
    ui.add_space(theme::space::M);
    let status = controller.status().to_string();
    widgets::muted(ui, &format!("状态：{status}"));
}

// ---------------------------------------------------------------------------
// 行式布局
// ---------------------------------------------------------------------------

/// 行内第二行文字的样式：说明用 muted，路径/版本用等宽。
enum Line<'a> {
    Muted(&'a str),
    Mono(&'a str),
}

/// 一行 44 px：左侧标题 + 说明，右侧控件右对齐。
///
/// control_width 是给右侧控件预留的列宽，左右两列因此不会互相挤压 —— 这是旧版
/// 设置页 B4（横向溢出 / 控件重叠）的根因修复。
fn row(
    ui: &mut egui::Ui,
    title: &str,
    line: Line<'_>,
    control_width: f32,
    control: impl FnOnce(&mut egui::Ui),
) {
    let width = ui.available_width().max(320.0);
    let (row_rect, _) =
        ui.allocate_exact_size(egui::vec2(width, theme::ROW_HEIGHT), egui::Sense::hover());
    let label_width = (width - control_width - theme::space::L).max(140.0);
    let label_rect =
        egui::Rect::from_min_size(row_rect.min, egui::vec2(label_width, theme::ROW_HEIGHT));
    // 右列是从行尾往前推 control_width 的固定矩形：控件贴右，输入框左边缘也落在同一条竖线上，
    // 不随左列文字长短漂移。
    let control_rect = egui::Rect::from_min_max(
        egui::pos2(row_rect.max.x - control_width, row_rect.min.y),
        row_rect.max,
    );
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(label_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
        |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add_space(theme::space::XS);
            ui.label(
                egui::RichText::new(title)
                    .font(theme::body(13.5))
                    .color(colors::TEXT),
            );
            match line {
                Line::Muted(text) => {
                    ui.add(
                        egui::Label::new(egui::RichText::new(text).size(12.0).color(colors::MUTED))
                            .truncate(),
                    )
                    .on_hover_text(text);
                }
                Line::Mono(text) => {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(text)
                                .font(theme::number(12.0))
                                .color(colors::SOFT),
                        )
                        .truncate(),
                    )
                    .on_hover_text(text);
                }
            }
        },
    );
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(control_rect)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
        control,
    );
}

/// 保存设置，并把成功说明写进状态栏。
fn commit(controller: &mut HaloController, ok: impl Into<String>) {
    if controller.save_settings() {
        controller.set_status(ok);
    }
}

/// 等宽数字 + 中文单位拼成一个标签。
///
/// theme::number 用的是 Monospace 字族，里面没有中文字形，直接渲染「2 秒」会掉成
/// 方框；所以数字走等宽、单位走正文字体，各用各的 FontId 拼成一段 LayoutJob。
fn number_with_unit(
    value: impl std::fmt::Display,
    unit: &str,
    size: f32,
    value_color: egui::Color32,
    unit_color: egui::Color32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.append(
        &value.to_string(),
        0.0,
        egui::TextFormat {
            font_id: theme::number(size),
            color: value_color,
            ..Default::default()
        },
    );
    job.append(
        unit,
        0.0,
        egui::TextFormat {
            font_id: theme::body(size),
            color: unit_color,
            ..Default::default()
        },
    );
    job
}

// ---------------------------------------------------------------------------
// 启动
// ---------------------------------------------------------------------------

/// 开机自启：写 / 删 HKCU\Software\Microsoft\Windows\CurrentVersion\Run 下的
/// Tutools-Halo 值（halo-win/src/startup.rs；值内容自带 --autostart 参数，
/// 所以这里只传 exe 路径，不自己拼参数）。
#[cfg(windows)]
fn apply_startup(enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|err| format!("取不到可执行文件路径：{err}"))?;
    let exe = exe
        .to_str()
        .ok_or_else(|| "可执行文件路径不是有效 UTF-8".to_string())?;
    if halo_win::startup::set_enabled(enabled, exe) {
        Ok(())
    } else {
        Err("写入注册表 Run 键失败".to_string())
    }
}

#[cfg(not(windows))]
fn apply_startup(_enabled: bool) -> Result<(), String> {
    Err("当前平台没有开机自启实现".to_string())
}

fn startup_panel(ui: &mut egui::Ui, controller: &mut HaloController) {
    widgets::panel(ui, |ui| {
        widgets::card_header(ui, "启动", None);
        ui.add_space(theme::space::S);

        // 开机自启 → start_with_windows，同时真正写注册表；写失败就不改设置。
        let mut start_with_windows = controller.settings().start_with_windows;
        row(
            ui,
            "开机自启",
            Line::Muted("写 HKCU Run 键，带 --autostart 启动"),
            96.0,
            |ui| {
                if widgets::switch(ui, &mut start_with_windows) {
                    match apply_startup(start_with_windows) {
                        Ok(()) => {
                            controller.settings_mut().start_with_windows = start_with_windows;
                            let note = if start_with_windows {
                                "开机自启已开启：已写入 HKCU Run 键"
                            } else {
                                "开机自启已关闭：已删除 HKCU Run 键的值"
                            };
                            commit(controller, note);
                        }
                        Err(err) => controller.set_status(format!("开机自启设置失败：{err}")),
                    }
                }
            },
        );

        // 自动连接 → device.auto_connect（启动时由 controller.autoconnect 读）。
        let mut auto_connect = controller.settings().device.auto_connect;
        row(
            ui,
            "自动连接上一个音响",
            Line::Muted("启动时连回上次那台（下次启动生效）"),
            96.0,
            |ui| {
                if widgets::switch(ui, &mut auto_connect) {
                    controller.settings_mut().device.auto_connect = auto_connect;
                    let note = if auto_connect {
                        "已开启自动连接：下次启动会连回上次的音响"
                    } else {
                        "已关闭自动连接：启动时不再自动连设备"
                    };
                    commit(controller, note);
                }
            },
        );

        let connected = controller.device().connected;
        let hint = if !connected {
            "请先连接音响"
        } else if controller.screen_busy() {
            "正在处理屏幕操作…"
        } else if controller.screen_status.starts_with("测试") {
            &controller.screen_status
        } else {
            "关灯时屏幕变黑，开灯后恢复时钟和歌词同步"
        }
        .to_owned();
        row(
            ui,
            "灯光与屏幕测试",
            Line::Muted(&hint),
            172.0,
            |ui| {
                ui.add_enabled_ui(connected && !controller.screen_busy(), |ui| {
                    if widgets::button(ui, "开灯") {
                        controller.test_system_display(true);
                    }
                    if widgets::button(ui, "关灯") {
                        controller.test_system_display(false);
                    }
                });
            },
        );

        // 重连间隔 → device.reconnect_seconds（1–60 秒，等宽数字在右侧）。
        let reconnect_id = egui::Id::new(RECONNECT_DIRTY_ID);
        let mut seconds = controller
            .settings()
            .device
            .reconnect_seconds
            .round()
            .clamp(1.0, 60.0) as i64;
        row(
            ui,
            "重连间隔",
            Line::Muted("断线后每隔几秒重试连接"),
            288.0,
            |ui| {
                ui.label(number_with_unit(
                    format!("{seconds:>2}"),
                    " 秒",
                    13.0,
                    colors::TEXT,
                    colors::SOFT,
                ));
                if widgets::slider(ui, &mut seconds, 1..=60, 180.0) {
                    controller.settings_mut().device.reconnect_seconds = seconds as f64;
                    ui.data_mut(|data| data.insert_temp(reconnect_id, true));
                }
            },
        );
        // 拖动过程中每帧重写 settings.json 太重：松手（或键盘调整后）再落盘。
        let dirty = ui
            .data(|data| data.get_temp::<bool>(reconnect_id))
            .unwrap_or(false);
        if dirty && !ui.input(|input| input.pointer.primary_down()) {
            let value = controller.settings().device.reconnect_seconds.round() as i64;
            // 松手落盘的同时热更新工作线程，已排队的重试按新间隔重排。
            controller.set_reconnect_interval(value as f64);
            commit(controller, format!("重连间隔：{value} 秒"));
            ui.data_mut(|data| data.insert_temp(reconnect_id, false));
        }

        // 启动时最小化 → AppSettings::minimize_on_start。
        // 注意：config.rs 把这个字段挂在设置根上（和 start_with_windows 一组），
        // window 组里只有窗口几何与字体，所以写的是根字段而不是 window 下的同名字段。
        // 它由窗口层在创建主窗口时读取，改完是「下次启动生效」。
        let mut minimize_on_start = controller.settings().minimize_on_start;
        row(
            ui,
            "启动时最小化",
            Line::Muted("启动后只留在任务栏；下次启动生效"),
            96.0,
            |ui| {
                if widgets::switch(ui, &mut minimize_on_start) {
                    controller.settings_mut().minimize_on_start = minimize_on_start;
                    let note = if minimize_on_start {
                        "已开启启动时最小化：下次启动只留在任务栏"
                    } else {
                        "已关闭启动时最小化：下次启动正常展开窗口"
                    };
                    commit(controller, note);
                }
            },
        );

        // 关闭时收起到托盘 → window.close_to_tray。托盘由窗口层提供（F03），
        // 托盘不可用时窗口层直接关窗口；这里只落用户偏好，不猜托盘是否已经起来。
        let mut close_to_tray = controller.settings().window.close_to_tray;
        row(
            ui,
            "关闭时收起到托盘",
            Line::Muted("托盘不可用时窗口直接关闭"),
            96.0,
            |ui| {
                if widgets::switch(ui, &mut close_to_tray) {
                    controller.settings_mut().window.close_to_tray = close_to_tray;
                    let note = if close_to_tray {
                        "已开启关闭时收起：点关闭按钮后留在托盘"
                    } else {
                        "已关闭关闭时收起：点关闭按钮后退出程序"
                    };
                    commit(controller, note);
                }
            },
        );
    });
}

// ---------------------------------------------------------------------------
// 外观
// ---------------------------------------------------------------------------

fn appearance_panel(ui: &mut egui::Ui, controller: &mut HaloController) {
    widgets::panel(ui, |ui| {
        widgets::card_header(ui, "外观", None);
        ui.add_space(theme::space::S);

        // 封面来源 → appearance.artwork_mode，取值 player / custom / off。
        let mode = controller.settings().appearance.artwork_mode.clone();
        let mut selected = match mode.as_str() {
            "custom" => 1,
            "off" => 2,
            _ => 0,
        };
        row(
            ui,
            "封面来源",
            Line::Muted("播放器封面、自选图片或关闭"),
            264.0,
            |ui| {
                if widgets::segmented(ui, &mut selected, &["播放器封面", "自定义图片", "关闭"])
                {
                    let keys = ["player", "custom", "off"];
                    let labels = ["播放器封面", "自定义图片", "关闭"];
                    controller.settings_mut().appearance.artwork_mode = keys[selected].to_string();
                    controller.apply_artwork();
                    commit(controller, format!("封面来源：{}", labels[selected]));
                }
            },
        );

        // 选了「自定义图片」才出现路径行 → appearance.custom_artwork_file。
        if selected == 1 {
            let artwork_id = egui::Id::new(ARTWORK_PATH_ID);
            let saved_path = controller.settings().appearance.custom_artwork_file.clone();
            let mut buffer = ui
                .data(|data| data.get_temp::<String>(artwork_id))
                .unwrap_or_else(|| saved_path.clone());
            let mut save = false;
            row(
                ui,
                "图片路径",
                Line::Muted("仅本地图片；保存后写入外观设置"),
                500.0,
                |ui| {
                    if widgets::button(ui, "保存") {
                        save = true;
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut buffer)
                            .desired_width(ui.available_width())
                            .hint_text("C:\\Pictures\\cover.png")
                            .font(theme::body(12.0)),
                    );
                },
            );
            if save {
                let trimmed = buffer.trim().to_string();
                controller.settings_mut().appearance.custom_artwork_file = trimmed.clone();
                controller.apply_artwork();
                let note = if trimmed.is_empty() {
                    "已清空封面图片路径".to_string()
                } else if std::path::Path::new(&trimmed).is_file() {
                    format!("封面图片路径已保存：{trimmed}")
                } else {
                    format!("封面图片路径已保存（该文件当前不存在）：{trimmed}")
                };
                commit(controller, note);
            }
            ui.data_mut(|data| data.insert_temp(artwork_id, buffer));
        }

        // 当前字体只读展示（window.font_family 由设置文件决定）。
        let family = controller.settings().window.font_family.clone();
        row(
            ui,
            "当前字体",
            Line::Muted("只读；来自 window.font_family"),
            220.0,
            |ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&family)
                            .font(theme::number(12.0))
                            .color(colors::SOFT),
                    )
                    .truncate(),
                );
            },
        );

        // 自定义字体的族名：window.custom_font_file 有值时显示族名。
        // halo_win::fonts 目前只有 register_private（family_name 是 F04 的活），所以先退到
        // 文件名主干并标「族名解析待 F04」—— 本文件不调用仓库里还不存在的 API。
        let custom_font = controller.settings().window.custom_font_file.clone();
        let family_label = font_family_label(&custom_font);
        let font_line = if custom_font.trim().is_empty() {
            Line::Muted("未设置自定义字体，当前用系统字体")
        } else {
            Line::Mono(&custom_font)
        };
        row(ui, "字体族名", font_line, 320.0, |ui| {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&family_label)
                        .font(theme::body(12.5))
                        .color(colors::SOFT),
                )
                .truncate(),
            )
            .on_hover_text(&family_label);
        });

        let mut scale = controller.settings().window.font_scale_percent;
        row(
            ui,
            "字体缩放",
            Line::Muted("调整界面字号，默认 110%"),
            240.0,
            |ui| {
                ui.label(format!("{scale}%"));
                if widgets::slider(ui, &mut scale, 80..=125, 155.0) {
                    controller.settings_mut().window.font_scale_percent = scale;
                    commit(controller, "字体缩放已更新");
                }
            },
        );

        // 自定义字体文件 → window.custom_font_file；应用时把字节喂给 egui 字体图集。
        let font_id = egui::Id::new(FONT_PATH_ID);
        let saved_font = controller.settings().window.custom_font_file.clone();
        let mut buffer = ui
            .data(|data| data.get_temp::<String>(font_id))
            .unwrap_or_else(|| saved_font.clone());
        let mut apply = false;
        row(
            ui,
            "自定义字体文件",
            Line::Muted("本地 .ttf/.otf；应用后立即替换界面字体"),
            500.0,
            |ui| {
                if widgets::button(ui, "应用") {
                    apply = true;
                }
                ui.add(
                    egui::TextEdit::singleline(&mut buffer)
                        .desired_width(ui.available_width())
                        .hint_text("C:\\Windows\\Fonts\\your-font.ttf")
                        .font(theme::body(12.0)),
                );
            },
        );
        if apply {
            let trimmed = buffer.trim().to_string();
            if trimmed.is_empty() {
                controller.set_status("请先填写字体文件路径");
            } else {
                match std::fs::read(&trimmed) {
                    Ok(bytes) if bytes.is_empty() => controller.set_status("字体文件是空的"),
                    Ok(bytes) => {
                        // 只喂给 egui 的字体图集（theme::install_custom_font），不改系统字体。
                        theme::install_custom_font(ui.ctx(), "custom-font", &bytes);
                        controller.settings_mut().window.custom_font_file = trimmed.clone();
                        commit(controller, format!("字体已应用：{trimmed}"));
                    }
                    Err(err) => controller.set_status(format!("读取字体失败：{err}")),
                }
            }
        }
        ui.data_mut(|data| data.insert_temp(font_id, buffer));

        // 场景目录 → appearance.scene_preview_directory（只读本地文件，不联网）。
        let scene_id = egui::Id::new(SCENE_DIR_ID);
        let saved_scene = controller
            .settings()
            .appearance
            .scene_preview_directory
            .clone();
        let mut buffer = ui
            .data(|data| data.get_temp::<String>(scene_id))
            .unwrap_or_else(|| saved_scene.clone());
        let mut save = false;
        row(
            ui,
            "场景目录",
            Line::Muted("本地导入，写入缺失资源时可能联网"),
            500.0,
            |ui| {
                if widgets::button(ui, "保存") {
                    save = true;
                }
                ui.add(
                    egui::TextEdit::singleline(&mut buffer)
                        .desired_width(ui.available_width())
                        .hint_text("C:\\Pictures\\Scenes")
                        .font(theme::body(12.0)),
                );
            },
        );
        if save {
            let trimmed = buffer.trim().to_string();
            controller.settings_mut().appearance.scene_preview_directory = trimmed.clone();
            let note = if trimmed.is_empty() {
                "已清空场景目录".to_string()
            } else if std::path::Path::new(&trimmed).is_dir() {
                format!("场景目录已保存：{trimmed}")
            } else {
                format!("场景目录已保存（该目录当前不存在）：{trimmed}")
            };
            commit(controller, note);
        }
        ui.data_mut(|data| data.insert_temp(scene_id, buffer));
    });
}

// ---------------------------------------------------------------------------
// 歌词与设备
// ---------------------------------------------------------------------------

/// 歌词目录的一行：路径单行截断（悬停看全路径）+ 右侧「移除」。返回 true 表示要移除。
fn directory_row(ui: &mut egui::Ui, path: &str) -> bool {
    let width = ui.available_width().max(240.0);
    let mut remove = false;
    ui.allocate_ui_with_layout(
        egui::vec2(width, 32.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.allocate_ui_with_layout(
                egui::vec2((width - 104.0).max(120.0), 32.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(path)
                                .font(theme::body(12.5))
                                .color(colors::SOFT),
                        )
                        .truncate(),
                    )
                    .on_hover_text(path);
                },
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                remove = widgets::small_button(ui, "移除");
            });
        },
    );
    remove
}

fn lyrics_panel(ui: &mut egui::Ui, controller: &mut HaloController) {
    widgets::panel(ui, |ui| {
        widgets::card_header(ui, "歌词与设备", None);
        ui.add_space(theme::space::S);

        // 歌词来源 → lyrics.source；选中后立刻让播放器线程换适配器并保存。
        let source_key = controller.settings().lyrics.source.clone();
        let source_label = PLAYER_OPTIONS
            .iter()
            .find(|option| option.key == source_key)
            .map(|option| option.label)
            .unwrap_or("Windows 媒体会话");
        row(
            ui,
            "歌词来源",
            Line::Muted("播放器适配器；切换后立即生效"),
            280.0,
            |ui| {
                egui::ComboBox::from_id_salt("settings-lyrics-source")
                    .selected_text(
                        egui::RichText::new(source_label)
                            .size(13.0)
                            .color(colors::SOFT),
                    )
                    .width(250.0)
                    .show_ui(ui, |ui| {
                        for option in PLAYER_OPTIONS {
                            if ui
                                .selectable_label(option.key == source_key.as_str(), option.label)
                                .clicked()
                            {
                                controller.select_player(option.key);
                            }
                        }
                    });
            },
        );

        widgets::separator(ui);

        // 歌词目录 → lyrics.lrc_directories；增删后调 apply_lyric_directories 让
        // 播放器线程换一份目录匹配器（controller.rs 里已接好这条通道）。
        let directories = controller.settings().lyrics.lrc_directories.clone();
        row(
            ui,
            "歌词目录",
            Line::Muted("扫描其中的 .lrc 文件；只读本地文件"),
            120.0,
            |ui| {
                ui.label(number_with_unit(
                    directories.len(),
                    " 个目录",
                    12.0,
                    colors::MUTED,
                    colors::MUTED,
                ));
            },
        );

        if directories.is_empty() {
            widgets::empty_state(
                ui,
                "还没有歌词目录",
                "在下面填写一个本地目录，添加后重新扫描歌词",
            );
        } else {
            let mut remove: Option<usize> = None;
            for (index, directory) in directories.iter().enumerate() {
                if directory_row(ui, directory) {
                    remove = Some(index);
                }
            }
            if let Some(index) = remove {
                let removed = controller
                    .settings_mut()
                    .lyrics
                    .lrc_directories
                    .remove(index);
                controller.apply_lyric_directories();
                commit(controller, format!("已移除歌词目录：{removed}"));
            }
        }

        // 添加目录：先查重、再查存在性，然后 push + 重新扫描。
        let add_id = egui::Id::new(LYRIC_ADD_ID);
        let mut buffer = ui
            .data(|data| data.get_temp::<String>(add_id))
            .unwrap_or_default();
        let mut add = false;
        row(
            ui,
            "添加目录",
            Line::Muted("填写本地目录，添加后重新扫描 .lrc"),
            500.0,
            |ui| {
                if widgets::button(ui, "添加") {
                    add = true;
                }
                ui.add(
                    egui::TextEdit::singleline(&mut buffer)
                        .desired_width(ui.available_width())
                        .hint_text("C:\\Music\\Lyrics")
                        .font(theme::body(12.0)),
                );
            },
        );
        if add {
            let trimmed = buffer.trim().to_string();
            if trimmed.is_empty() {
                controller.set_status("请先填写歌词目录路径");
            } else if controller
                .settings()
                .lyrics
                .lrc_directories
                .iter()
                .any(|directory| directory == &trimmed)
            {
                controller.set_status("该目录已经在列表里");
            } else if !std::path::Path::new(&trimmed).is_dir() {
                controller.set_status(format!("目录不存在：{trimmed}"));
            } else {
                controller
                    .settings_mut()
                    .lyrics
                    .lrc_directories
                    .push(trimmed.clone());
                controller.apply_lyric_directories();
                commit(controller, format!("已添加歌词目录：{trimmed}"));
            }
        }
        ui.data_mut(|data| data.insert_temp(add_id, buffer));
    });
}

// ---------------------------------------------------------------------------
// 诊断：纯函数与系统调用
// ---------------------------------------------------------------------------

/// 自定义字体的族名展示文本。
///
/// halo-win 的 fonts 模块目前只导出 register_private（族名解析属 F04），所以这里退到
/// 文件名主干，并在文本里注明「族名解析待 F04」；等 family_name 落地后替换这一段即可。
fn font_family_label(custom_font_file: &str) -> String {
    let trimmed = custom_font_file.trim();
    if trimmed.is_empty() {
        return "系统字体".to_string();
    }
    let stem = Path::new(trimmed)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| trimmed.to_string());
    format!("{stem}（文件名）")
}

/// 「复制诊断摘要」的多行文本：版本、数据目录、设备状态、固件、最近一条错误、日志路径。
///
/// 纯函数（不读盘、不碰 UI），单测直接比对内容。
fn diagnostics_summary(
    version: &str,
    data_dir: &str,
    log_path: &str,
    status_text: &str,
    firmware: Option<&str>,
    last_error: Option<&str>,
) -> String {
    format!(
        "Tutools-Halo {version}\n\
         数据目录：{data_dir}\n\
         日志文件：{log_path}\n\
         连接状态：{status_text}\n\
         固件版本：{}\n\
         最近一条错误：{}",
        firmware.unwrap_or("未知"),
        last_error.unwrap_or("无"),
    )
}

/// 安装器生成的卸载程序名：unins000.exe / unins001.exe / uninstall.exe（大小写不敏感）。
fn is_uninstaller_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("unins") && lower.ends_with(".exe")
}

/// 在安装目录和数据目录的上一级里找卸载程序。
///
/// 安装器（installer/tutools-halo.iss）把 unins000.exe 放在 exe 同目录；历史布局把
/// uninstall.exe 放在数据目录的上一级。两处都没有就返回 None —— 开发构建属于这种。
fn find_uninstaller(exe_dir: &Path, data_dir: &Path) -> Option<PathBuf> {
    if let Some(parent) = data_dir.parent() {
        let candidate = parent.join("uninstall.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let mut found: Vec<PathBuf> = std::fs::read_dir(exe_dir)
        .ok()?
        .flatten()
        .filter(|entry| {
            entry
                .file_type()
                .map(|kind| kind.is_file())
                .unwrap_or(false)
        })
        .filter(|entry| is_uninstaller_name(&entry.file_name().to_string_lossy()))
        .map(|entry| entry.path())
        .collect();
    // 正常情况下只有一个 unins*.exe；多份时按名字取最小的那个，结果稳定。
    found.sort();
    found.into_iter().next()
}

/// 分发配置所在的 assets 目录。
///
/// 打包后是 exe 同级的 assets/（installer 脚本把 distribution.json 拷到 {app}\assets）；
/// 直接跑 target/debug 的调试构建时回退到 crates/halo-app/assets，开发机读同一份配置。
fn assets_dir(exe_dir: &Path) -> PathBuf {
    let beside_exe = exe_dir.join("assets");
    if beside_exe
        .join(halo_services::distribution::CONFIG_FILE_NAME)
        .is_file()
    {
        return beside_exe;
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    if repo
        .join(halo_services::distribution::CONFIG_FILE_NAME)
        .is_file()
    {
        return repo;
    }
    beside_exe
}

/// 真正读盘的卸载入口检测：分发配置说「不提供应用内卸载」就直接 None。
///
/// distribution::load 自己会在配置缺失/损坏时降级为官网默认值，不会 panic。
fn detected_uninstaller(exe_dir: &Path, data_dir: &Path) -> Option<PathBuf> {
    let features = halo_services::distribution::load(&assets_dir(exe_dir));
    if !features.show_uninstall() {
        return None;
    }
    find_uninstaller(exe_dir, data_dir)
}

/// 卸载入口检测结果的 5 秒缓存。
///
/// 检测要 read_dir 一遍 exe 目录（target/debug 里有几十个文件）再读 distribution.json，
/// 每帧都做没必要；用 egui 临时存储缓存 5 秒，开发时往目录里丢个 unins000.exe 也能很快出现。
fn cached_uninstaller(ui: &egui::Ui, exe_dir: &Path, data_dir: &Path) -> Option<PathBuf> {
    const TTL: std::time::Duration = std::time::Duration::from_secs(5);
    type Cache = (std::time::Instant, Option<PathBuf>);
    let key = egui::Id::new(UNINSTALL_CACHE_ID);
    let now = std::time::Instant::now();
    if let Some((checked_at, cached)) = ui.data(|data| data.get_temp::<Cache>(key)) {
        if now.duration_since(checked_at) < TTL {
            return cached;
        }
    }
    let found = detected_uninstaller(exe_dir, data_dir);
    ui.data_mut(|data| data.insert_temp(key, (now, found.clone())));
    found
}

/// 用系统文件管理器打开目录；目录不存在时先建出来（首次运行还没有 logs/）。
#[cfg(windows)]
#[allow(clippy::zombie_processes)] // explorer.exe 独立于本进程，不需要等它退出。
pub(super) fn open_directory(path: &Path) -> Result<(), String> {
    std::fs::create_dir_all(path).map_err(|err| format!("创建目录失败：{err}"))?;
    std::process::Command::new("explorer")
        .arg(path.as_os_str())
        .spawn()
        .map(|_child| ())
        .map_err(|err| format!("调用资源管理器失败：{err}"))
}

#[cfg(not(windows))]
pub(super) fn open_directory(_path: &Path) -> Result<(), String> {
    Err("当前平台没有打开文件管理器的实现".to_string())
}

/// 启动安装器自带的卸载程序（unins*.exe）。
///
/// 卸载器自己负责结束本进程并清理文件；这里只负责把它拉起来，失败写进状态栏。
#[cfg(windows)]
#[allow(clippy::zombie_processes)] // 卸载器会先要求本进程退出，不能等它。
fn launch_uninstaller(path: &Path) -> Result<(), String> {
    std::process::Command::new(path)
        .spawn()
        .map(|_child| ())
        .map_err(|err| format!("启动卸载程序失败：{err}"))
}

#[cfg(not(windows))]
fn launch_uninstaller(_path: &Path) -> Result<(), String> {
    Err("当前平台没有卸载程序调用实现".to_string())
}

fn diagnostics_panel(ui: &mut egui::Ui, controller: &mut HaloController) {
    widgets::panel(ui, |ui| {
        widgets::card_header(ui, "诊断", None);
        ui.add_space(theme::space::S);

        // 数据目录：settings.json 的父目录（--data-dir 可覆盖）。
        if let Some(error) = &controller.tray_error {
            widgets::inline_error(ui, &format!("托盘不可用 · {error}"));
            widgets::muted(ui, "已保留主窗口，点击关闭将退出应用。");
        }
        let config_path = controller.store().path().to_path_buf();
        let data_dir = config_path
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(|| config_path.clone());
        let data_text = data_dir.display().to_string();
        row(ui, "数据目录", Line::Mono(&data_text), 112.0, |ui| {
            if widgets::small_button(ui, "复制") {
                ui.ctx().copy_text(data_text.clone());
                controller.set_status(format!("已复制数据目录：{data_text}"));
            }
        });

        let config_text = config_path.display().to_string();
        row(ui, "配置文件", Line::Mono(&config_text), 112.0, |ui| {
            if widgets::small_button(ui, "复制") {
                ui.ctx().copy_text(config_text.clone());
                controller.set_status(format!("已复制配置文件路径：{config_text}"));
            }
        });

        // 连接状态：只读设备快照（connected / status_text / firmware / last_error）。
        // 「刷新状态」才发一次 RefreshState，不自动重连，也不改任何设置。
        let (connected, status_text, firmware, last_error) = {
            let device = controller.device();
            (
                device.connected,
                device.status_text.clone(),
                device.firmware.clone(),
                device.last_error.clone(),
            )
        };
        let device_detail = format!(
            "固件 {} · 最近错误：{}",
            firmware.as_deref().unwrap_or("未知"),
            last_error.as_deref().unwrap_or("无")
        );
        row(
            ui,
            "连接状态",
            Line::Muted(&device_detail),
            240.0,
            |ui| {
                if ui
                    .add_enabled_ui(connected, |ui| widgets::small_button(ui, "刷新状态"))
                    .inner
                {
                    controller.refresh_device();
                    controller.set_status("已请求刷新设备状态");
                }
                widgets::status_chip(
                    ui,
                    &status_text,
                    if connected {
                        widgets::Chip::Online
                    } else {
                        widgets::Chip::Offline
                    },
                );
            },
        );

        // 日志文件：main.rs 固定写 <data_dir>/logs/halo.log；目录可能还没建，打开前补建。
        let logs_dir = data_dir.join("logs");
        let log_path = logs_dir.join("halo.log");
        let log_text = log_path.display().to_string();
        row(ui, "日志文件", Line::Mono(&log_text), 200.0, |ui| {
            if widgets::small_button(ui, "打开日志目录") {
                match open_directory(&logs_dir) {
                    Ok(()) => {
                        controller.set_status(format!("已打开日志目录：{}", logs_dir.display()))
                    }
                    Err(err) => controller.set_status(format!("打开日志目录失败：{err}")),
                }
            }
        });

        // 诊断摘要：版本 / 数据目录 / 设备状态 / 最近错误 / 日志路径，一次性进剪贴板。
        let summary = diagnostics_summary(
            halo_core::APP_VERSION,
            &data_text,
            &log_text,
            &status_text,
            firmware.as_deref(),
            last_error.as_deref(),
        );
        row(
            ui,
            "诊断摘要",
            Line::Muted("版本、数据目录、设备状态、最近错误与日志路径"),
            180.0,
            |ui| {
                if widgets::small_button(ui, "复制诊断摘要") {
                    ui.ctx().copy_text(summary.clone());
                    controller.set_status("已复制诊断摘要");
                }
            },
        );

        // 卸载入口：只有「分发配置允许应用内卸载」且真的找到 unins*.exe 才出现。
        // 开发构建（target/debug）没有安装器，这里只留一行 muted 说明。
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf));
        let uninstaller = exe_dir
            .as_deref()
            .and_then(|dir| cached_uninstaller(ui, dir, &data_dir));
        match uninstaller {
            Some(uninstaller) => row(
                ui,
                "卸载",
                Line::Muted("运行安装器自带的卸载程序"),
                220.0,
                |ui| {
                    if widgets::danger_button(ui, "卸载 Tutools-Halo") {
                        match launch_uninstaller(&uninstaller) {
                            Ok(()) => controller
                                .set_status(format!("已启动卸载程序：{}", uninstaller.display())),
                            Err(err) => controller.set_status(err),
                        }
                    }
                },
            ),
            None => row(
                ui,
                "卸载",
                Line::Muted("未检测到安装器，开发构建不提供卸载"),
                0.0,
                |_ui| {},
            ),
        }

        // 版本：程序版本 + 界面框架说明。egui / eframe 没有导出运行时版本常量，
        // 这里的 0.29 与 crates/halo-app/Cargo.toml 的依赖版本保持一致，升级时同步改这行。
        row(
            ui,
            "版本",
            Line::Muted("Tutools-Halo · eframe / egui 0.29（glow 后端）"),
            160.0,
            |ui| {
                ui.label(
                    egui::RichText::new(halo_core::APP_VERSION)
                        .font(theme::number(13.0))
                        .color(colors::TEXT),
                );
            },
        );

        widgets::separator(ui);

        // 恢复默认设置：行内二次确认（点一次变成「确认恢复 / 取消」，再点才写）。
        let confirm_id = egui::Id::new(RESET_CONFIRM_ID);
        let mut confirming = ui
            .memory(|memory| memory.data.get_temp::<bool>(confirm_id))
            .unwrap_or(false);
        let mut restore = false;
        let mut cancel = false;
        row(
            ui,
            "恢复默认设置",
            Line::Muted("清空全部偏好；字体立即复位，窗口尺寸与窗口行为下次启动生效"),
            260.0,
            |ui| {
                if confirming {
                    if widgets::danger_button(ui, "确认恢复") {
                        restore = true;
                    }
                    if widgets::button(ui, "取消") {
                        cancel = true;
                    }
                } else if widgets::danger_button(ui, "恢复默认设置") {
                    confirming = true;
                }
            },
        );

        if cancel {
            confirming = false;
            controller.set_status("已取消恢复默认设置");
            // 按钮状态是本帧画完才改的，补一次重绘，下一帧就收起二次确认。
            ui.ctx().request_repaint();
        }
        if restore {
            controller.apply_defaults();
            let note = match apply_startup(false) {
                Ok(()) => "已恢复默认设置，窗口尺寸下次启动生效".to_string(),
                Err(err) => format!("已恢复默认设置，但清理开机自启失败：{err}"),
            };
            // 字体复位成系统字体（theme::install 会重新装默认字体与样式）。
            theme::install(ui.ctx());
            for key in [ARTWORK_PATH_ID, FONT_PATH_ID, SCENE_DIR_ID, LYRIC_ADD_ID] {
                ui.data_mut(|data| data.insert_temp(egui::Id::new(key), String::new()));
            }
            commit(controller, note);
            confirming = false;
            ui.ctx().request_repaint();
        }
        ui.memory_mut(|memory| memory.data.insert_temp(confirm_id, confirming));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_summary_lists_every_fact() {
        let text = diagnostics_summary(
            "0.1.0",
            "C:\\Users\\me\\AppData\\Roaming\\Tutools-Halo",
            "C:\\Users\\me\\AppData\\Roaming\\Tutools-Halo\\logs\\halo.log",
            "未连接",
            None,
            None,
        );
        assert!(text.contains("Tutools-Halo 0.1.0"));
        assert!(text.contains("数据目录：C:\\Users\\me\\AppData\\Roaming\\Tutools-Halo"));
        assert!(text.contains("日志文件："));
        assert!(text.contains("连接状态：未连接"));
        assert!(text.contains("固件版本：未知"));
        assert!(text.contains("最近一条错误：无"));
        assert_eq!(text.lines().count(), 6);
    }

    #[test]
    fn diagnostics_summary_keeps_firmware_and_last_error() {
        let text = diagnostics_summary(
            "9.9.9",
            "D:\\data",
            "D:\\data\\logs\\halo.log",
            "已连接",
            Some("1.2.3"),
            Some("下发歌词超时"),
        );
        assert!(text.contains("Tutools-Halo 9.9.9"));
        assert!(text.contains("固件版本：1.2.3"));
        assert!(text.contains("最近一条错误：下发歌词超时"));
        assert_eq!(text.lines().count(), 6);
    }

    #[test]
    fn font_family_label_falls_back_to_file_stem() {
        assert_eq!(font_family_label("  "), "系统字体");
        assert_eq!(
            font_family_label("C:/Windows/Fonts/MyFont-Bold.otf"),
            "MyFont-Bold（文件名）"
        );
    }

    #[test]
    fn uninstaller_names_are_recognised() {
        assert!(is_uninstaller_name("unins000.exe"));
        assert!(is_uninstaller_name("UNINSTALL.EXE"));
        assert!(!is_uninstaller_name("halo.exe"));
        assert!(!is_uninstaller_name("unins000.exe.bak"));
    }

    /// 建一个只属于本测试的临时目录（和 distribution.rs 的测试同一套做法）。
    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock is after the unix epoch")
            .as_nanos();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("f06-settings-test-tmp")
            .join(format!("{}-{nanos}-{tag}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn find_uninstaller_ignores_plain_build_dirs() {
        let dir = temp_dir("plain");
        let data_dir = dir.join("data");
        std::fs::create_dir_all(&data_dir).expect("create data dir");
        // 开发构建：exe 目录只有构建产物，数据目录上一级也没有 uninstall.exe。
        std::fs::write(dir.join("halo.exe"), b"fake").expect("write fake exe");
        assert_eq!(find_uninstaller(&dir, &data_dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn find_uninstaller_picks_unins_exe_beside_exe() {
        let dir = temp_dir("unins");
        let data_dir = dir.join("data");
        std::fs::create_dir_all(&data_dir).expect("create data dir");
        std::fs::write(dir.join("halo.exe"), b"fake").expect("write fake exe");
        std::fs::write(dir.join("unins000.exe"), b"fake").expect("write fake uninstaller");
        assert_eq!(
            find_uninstaller(&dir, &data_dir),
            Some(dir.join("unins000.exe"))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
