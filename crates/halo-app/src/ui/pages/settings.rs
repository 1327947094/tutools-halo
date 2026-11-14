//! 设置与诊断页：启动 / 外观 / 歌词与设备 / 诊断四组行式布局。
//!
//! 布局依据 docs/ui/DESIGN_DIRECTION.md §4「设置」：每行 44 px，左标题（13.5 px TEXT）
//! + 一行说明（12 px MUTED），右控件右对齐；任意窗口宽度不出现横向溢出。
//!
//! 每个控件都落在真实设置字段上（crates/halo-core/src/config.rs 的 AppSettings），
//! 注释里写清「写哪个字段、调哪个系统接口」；做不到真实生效的控件不放。

use eframe::egui;

use halo_core::config::AppSettings;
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

pub fn show(ui: &mut egui::Ui, controller: &mut HaloController) {
    // Night Console 是纯深色界面，但 eframe 会把系统主题原样交给 egui：系统设为浅色时
    // egui 会换成默认浅色样式，输入框、下拉框、滚动条全变白。本页进入时校正一次
    // （深色时什么也不做）；style 是按主题现取的，所以本帧后续控件立刻用深色样式。
    if ui.ctx().theme() != egui::Theme::Dark {
        ui.ctx().set_theme(egui::Theme::Dark);
    }

    page_title(ui, "设置与诊断", "启动 · 外观 · 歌词与设备 · 诊断");

    startup_panel(ui, controller);
    ui.add_space(theme::PAGE_SPACING);
    appearance_panel(ui, controller);
    ui.add_space(theme::PAGE_SPACING);
    lyrics_panel(ui, controller);
    ui.add_space(theme::PAGE_SPACING);
    diagnostics_panel(ui, controller);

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
///
/// save_settings 失败时已经把错误写进状态栏（controller.rs 里以「保存设置失败」开头），
/// 这时不能用成功文案把它盖掉。
fn commit(controller: &mut HaloController, ok: impl Into<String>) {
    controller.save_settings();
    if !controller.status().starts_with("保存设置失败") {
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
            commit(controller, format!("重连间隔：{value} 秒"));
            ui.data_mut(|data| data.insert_temp(reconnect_id, false));
        }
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
                if widgets::segmented(ui, &mut selected, &["播放器封面", "自定义图片", "关闭"]) {
                    let keys = ["player", "custom", "off"];
                    let labels = ["播放器封面", "自定义图片", "关闭"];
                    controller.settings_mut().appearance.artwork_mode = keys[selected].to_string();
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
            Line::Muted("只允许本地导入，不联网"),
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
            controller
                .settings_mut()
                .appearance
                .scene_preview_directory = trimmed.clone();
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
            .unwrap_or("内置演示");
        row(
            ui,
            "歌词来源",
            Line::Muted("播放器适配器；切换后立即生效"),
            280.0,
            |ui| {
                egui::ComboBox::from_id_salt("settings-lyrics-source")
                    .selected_text(egui::RichText::new(source_label).size(13.0).color(colors::SOFT))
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
// 诊断
// ---------------------------------------------------------------------------

fn diagnostics_panel(ui: &mut egui::Ui, controller: &mut HaloController) {
    widgets::panel(ui, |ui| {
        widgets::card_header(ui, "诊断", None);
        ui.add_space(theme::space::S);

        // 数据目录：settings.json 的父目录（--data-dir 可覆盖）。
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
            Line::Muted("清空全部偏好；字体立即复位，窗口尺寸下次启动生效"),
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
            *controller.settings_mut() = AppSettings::default();
            // 默认是「不随机启动」：注册表 Run 键要一起清掉，否则设置与实际行为不一致。
            if let Err(err) = apply_startup(false) {
                controller.set_status(format!("已恢复默认设置，但清理开机自启失败：{err}"));
            }
            // 默认歌词目录立刻生效；播放器来源随下次启动切回「内置演示」。
            controller.apply_lyric_directories();
            // 字体复位成系统字体（theme::install 会重新装默认字体与样式）。
            theme::install(ui.ctx());
            for key in [ARTWORK_PATH_ID, FONT_PATH_ID, SCENE_DIR_ID, LYRIC_ADD_ID] {
                ui.data_mut(|data| data.insert_temp(egui::Id::new(key), String::new()));
            }
            commit(controller, "已恢复默认设置：字体已复位，窗口尺寸下次启动生效");
            confirming = false;
            ui.ctx().request_repaint();
        }
        ui.memory_mut(|memory| memory.data.insert_temp(confirm_id, confirming));
    });
}
