//! 屏幕页（对齐原版「像素屏」页）：自定义文字卡 + 场景卡，两张卡上下排。
//!
//! 自定义文字：一行输入框 +「发送到屏幕」+「选择屏幕纯色」（点开才展开纯色行）。
//! 文字效果（静态 / 滚动 / 上下切换）由歌词页的「文字效果」决定，本页不再重复一组按钮。
//! 字符上限本来就是设备侧的规则：静态布局 16 字、滚动布局 32 字（计划 §2.5）；
//! 这里在前端就拦住超限，避免发出会被设备拒绝的帧。
//!
//! 场景网格（F11/F13/F32）只读本地目录与 TempoHub 缓存里的资源文件：索引里的
//! preview_url / resource_url 是联网地址，这里一律不碰；没有本地资源文件的场景不显示。
//! 「下发到设备」在卡顶说明行（F32）：选中且可下发时才亮，行内二次确认之后才走
//! `controller.apply_scene`，守卫（连接 / 型号 / 保留号 / 文件长度）都在 controller 里，本页只负责画原因。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui;

use halo_core::protocol::constants::{
    TextColor, TextLayout, UiPreset, A106_SCROLL_TEXT_MAX_CHARACTERS,
    A106_STATIC_TEXT_MAX_CHARACTERS,
};
use halo_core::scene_index::SceneEntry;

use crate::controller::{HaloController, ScreenTask};
use crate::scene_fetch;
use crate::ui::pages::page_title;
use crate::ui::pages::scene_library::{self, SceneLibrary};
use crate::ui::theme::{self, colors};
use crate::ui::widgets::{self, Chip};

/// 「发送到屏幕」的定宽（与右侧次按钮成组）。
const SEND_BUTTON_WIDTH: f32 = 112.0;
/// 「选择屏幕纯色」的定宽。
const SOLID_BUTTON_WIDTH: f32 = 124.0;
/// 「选择屏幕纯色」展开态，只存在本页 egui memory。
const SOLID_ROW_ID: &str = "halo-screen-solid-row";

pub fn show(ui: &mut egui::Ui, controller: &mut HaloController) {
    page_title(ui, "像素屏", "");

    let connected = controller.device().connected;
    if !controller.screen_status.is_empty() {
        widgets::muted(ui, &controller.screen_status);
    }
    text_card(ui, controller, connected);

    ui.add_space(theme::PAGE_SPACING);
    // 场景卡吃掉剩余高度：网格在卡内滚动，不跟着 189 个场景跑到页面最下面。
    let height = (ui.available_height() - 2.0).max(420.0);
    scene_card(ui, controller, height);
}

fn text_card(ui: &mut egui::Ui, controller: &mut HaloController, connected: bool) {
    ui.horizontal_wrapped(|ui| {
        for (label, value) in [
            ("左对齐", TextLayout::Left),
            ("居中", TextLayout::Center),
            ("右对齐", TextLayout::Right),
            ("向左滚动", TextLayout::ScrollRightToLeft),
            ("向右滚动", TextLayout::ScrollLeftToRight),
        ] {
            if widgets::choice_button(ui, label, controller.draft().text_layout == value) {
                controller.draft_mut().text_layout = value;
            }
        }
    });
    ui.add_space(theme::space::S);
    let layout = controller.draft().text_layout;
    let color = controller.draft().text_color;
    let limit = if layout.is_scroll() {
        A106_SCROLL_TEXT_MAX_CHARACTERS
    } else {
        A106_STATIC_TEXT_MAX_CHARACTERS
    };

    widgets::panel(ui, |ui| {
        let chip = if connected {
            ("已连接", Chip::Online)
        } else {
            ("设备离线", Chip::Offline)
        };
        widgets::card_header(ui, "自定义文字", Some(chip));
        ui.add_space(theme::space::M);

        let mut buffer = controller.draft().custom_text.clone();

        let mut send = false;
        let mut toggle_solid = false;

        let gap = ui.spacing().item_spacing.x;
        ui.horizontal(|ui| {
            let buttons = SEND_BUTTON_WIDTH + SOLID_BUTTON_WIDTH + gap * 2.0;
            let edit_width = (ui.available_width() - buttons).max(160.0);
            let response = ui.add(
                egui::TextEdit::singleline(&mut buffer)
                    .desired_width(edit_width)
                    .hint_text("你好，Halo")
                    .font(theme::body(14.0)),
            );
            if response.changed() {
                controller.draft_mut().custom_text = buffer.clone();
            }
            ui.add_space(gap);
            let valid = connected
                && !controller.screen_busy()
                && !buffer.trim().is_empty()
                && buffer.chars().count() <= limit;
            ui.add_enabled_ui(valid, |ui| {
                send = widgets::primary_button_sized(ui, "发送到屏幕", SEND_BUTTON_WIDTH);
            });
            toggle_solid = widgets::button_sized(ui, "选择屏幕纯色", SOLID_BUTTON_WIDTH);
        });

        ui.add_space(theme::space::S);
        let count = buffer.chars().count();
        if count > 0 {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(format!("{count} / {limit} 字"))
                        .font(theme::number(11.0))
                        .color(if count > limit {
                            colors::DANGER
                        } else {
                            colors::MUTED
                        }),
                );
            });
        }

        let solid_id = egui::Id::new(SOLID_ROW_ID);
        let mut solid_open = ui
            .data(|data| data.get_temp::<bool>(solid_id))
            .unwrap_or(false);
        if toggle_solid {
            solid_open = !solid_open;
        }
        if solid_open {
            ui.add_space(theme::space::M);
            solid_row(ui, controller, connected && !controller.screen_busy());
        }
        ui.data_mut(|data| data.insert_temp(solid_id, solid_open));

        if send {
            controller.send_custom_text(&buffer, layout, color);
        }
        if !buffer.trim().is_empty() {
            ui.add_space(theme::space::L);
            matrix_preview(ui, &buffer, color, layout);
        }
        if !connected {
            ui.add_space(theme::space::S);
            widgets::muted(ui, "连接音响后可发送；文字写入会中断当前歌词。");
        }
    });
}

/// 「选择屏幕纯色」展开后的整屏填色行。
fn solid_row(ui: &mut egui::Ui, controller: &mut HaloController, connected: bool) {
    widgets::section_label(ui, "屏幕纯色");
    ui.add_space(theme::space::XS);
    ui.add_enabled_ui(connected, |ui| {
        ui.horizontal(|ui| {
            for (name, rgb) in SOLID_COLORS {
                if solid_tile(ui, name, rgb) {
                    controller.set_pixel_color(rgb.0, rgb.1, rgb.2);
                }
            }
        });
    });
    if !connected {
        ui.add_space(theme::space::XS);
        widgets::muted(ui, "连接音响后可发送整屏纯色。");
    }
}

// ---------------------------------------------------------------------------
// 场景：本地资源目录 + 分类网格（F11 / F13）
//
// 只读本地文件：索引里的 preview_url / resource_url 是联网地址，这里绝不去碰；
// 选中结果只留在本页 egui memory 里；下发走底部的二次确认条（F12）。
// ---------------------------------------------------------------------------

/// 资源目录输入框的内容（保存前不写设置，切页回来还在）。
const SCENE_DIR_BUFFER_ID: &str = "halo-scene-directory-buffer";
/// 最近一次扫描结果，避免每帧读盘。
const SCENE_SCAN_ID: &str = "halo-scene-scan";
/// 选中的场景 file_name；空串表示没选。只存在本页 egui memory。
const SCENE_SELECTION_ID: &str = "halo-scene-selection";
/// 分类筛选（u8）；没存 = 全部。
const SCENE_CATEGORY_ID: &str = "halo-scene-category";
/// 下发二次确认态：值是待确认的 file_name（空串 = 没有确认态）。
const SCENE_APPLY_CONFIRM_ID: &str = "halo-scene-apply-confirm";
/// 「设置资源目录」展开态。
const SCENE_DIR_EDIT_ID: &str = "halo-scene-directory-editing";

/// 「导入 TempoHub」按钮宽度。
const IMPORT_BUTTON_WIDTH: f32 = 176.0;
/// 「清除预览缓存」按钮宽度。
const CLEAR_BUTTON_WIDTH: f32 = 112.0;
/// 「下发到设备」按钮宽度（F32：从卡底搬到卡顶，和上面两颗同一行）。
const SEND_SCENE_BUTTON_WIDTH: f32 = 112.0;
/// 确认态的「取消」按钮宽度。
const CANCEL_BUTTON_WIDTH: f32 = 60.0;

/// 场景卡最小宽度：两列时每格至少这么宽，再窄就退成一列。
const SCENE_CELL_MIN_WIDTH: f32 = 320.0;
/// 场景卡图片区相对卡宽的比例（截图里预览图约占卡片 2/3 高）。
const SCENE_IMAGE_RATIO: f32 = 0.30;
/// 场景卡图片区最小高度。
const SCENE_IMAGE_MIN_HEIGHT: f32 = 96.0;
/// 场景卡图片区最大高度。
const SCENE_IMAGE_MAX_HEIGHT: f32 = 150.0;
/// 图片下方的说明行高度（「场景 01」）。
const SCENE_CAPTION_HEIGHT: f32 = 34.0;
/// 预览图解码后的最长边；102 张 × 320×120 × 4B ≈ 16 MB 上限。
const SCENE_PREVIEW_MAX_SIDE: u32 = 320;
/// 每帧最多解码几张预览图，避免首次进页一次解码 189 张卡住界面。
const SCENE_PREVIEW_PER_FRAME: usize = 4;

/// 一次目录扫描的缓存：目录 / 导入缓存没变就不重新读索引。
struct SceneScan {
    dir: String,
    cache: PathBuf,
    library: Option<Arc<SceneLibrary>>,
    error: Option<String>,
}

impl SceneScan {
    /// 有资源目录就读它；没有资源目录时用内置索引 + TempoHub 导入缓存。
    fn scan(dir: String, cache: PathBuf) -> Self {
        let result = if dir.is_empty() {
            scene_library::bundled_index().map(|index| SceneLibrary::from_index(index, &cache))
        } else {
            SceneLibrary::load_with_cache(Path::new(&dir), &cache)
        };
        match result {
            Ok(library) => Self {
                dir,
                cache,
                library: Some(Arc::new(library)),
                error: None,
            },
            Err(error) => Self {
                dir,
                cache,
                library: None,
                error: Some(error),
            },
        }
    }

    /// 卡片头部的状态胶囊。
    fn chip(&self) -> (&'static str, Chip) {
        match (&self.library, &self.error) {
            (_, Some(_)) => ("索引不可用", Chip::Danger),
            (Some(library), None) if library.missing_count() == 0 => ("资源就绪", Chip::Online),
            (Some(library), None) if library.present_count() == 0 => ("无本地资源", Chip::Offline),
            (Some(_), None) => ("部分资源", Chip::Accent),
            (None, None) => ("未配置目录", Chip::Offline),
        }
    }
}

/// 读一次 TempoHub 缓存，把预览与场景资源导入 `cache`；返回给状态栏的一行中文。
fn import_tempohub(selected: &Path, cache: &Path) -> Result<String, String> {
    let root = halo_core::tempohub::find_cache_root(selected).ok_or_else(|| {
        format!(
            "这个目录里没有 TempoHub 缓存（缺 resources/resource_cache_record_file）：{}",
            selected.display()
        )
    })?;
    let index = scene_library::bundled_index()?;
    let previews = halo_core::tempohub::import_previews(&root, &index, &cache.join("previews"))
        .map_err(|err| err.to_string())?;
    let resources = halo_core::tempohub::import_resources(&root, &index, &cache.join("resources"))
        .map_err(|err| err.to_string())?;
    Ok(format!(
        "已读取 {}/{} 个预览（新增 {}，复用 {}，缺 {}）；场景资源 {} 个。",
        previews.available(),
        index.len(),
        previews.written,
        previews.reused,
        previews.missing,
        resources.available()
    ))
}

fn clear_previews(cache: &Path) -> Result<String, String> {
    let previews = cache.join(scene_library::PREVIEW_DIR_NAME);
    match std::fs::remove_dir_all(previews) {
        Ok(()) => Ok("已清除预览，已下载的场景资源仍可使用".into()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok("预览缓存为空".into()),
        Err(err) => Err(format!("清除预览缓存失败 · {err}")),
    }
}

fn scene_card(ui: &mut egui::Ui, controller: &mut HaloController, height: f32) {
    let mut inner = widgets::panel_fixed(ui, height);
    let ui = &mut inner;
    {
        let scan_id = egui::Id::new(SCENE_SCAN_ID);
        // 胶囊与说明用的是上一帧的扫描结果：本帧的导入 / 重扫要到下面才发生。
        let previous = ui.data(|data| data.get_temp::<Arc<SceneScan>>(scan_id));
        let chip = previous
            .as_ref()
            .map_or(("未读取", Chip::Offline), |scan| scan.chip());
        widgets::card_header(ui, "TempoHub 场景", Some(chip));
        ui.add_space(theme::space::M);

        let stored_dir = controller
            .settings()
            .appearance
            .scene_preview_directory
            .trim()
            .to_string();
        let cache_dir = controller
            .data_dir()
            .map(|dir| dir.join(scene_library::TEMPOHUB_CACHE_DIR))
            .unwrap_or_else(|| std::env::temp_dir().join(scene_library::TEMPOHUB_CACHE_DIR));

        let mut description = match previous.as_ref().and_then(|scan| {
            scan.library.as_ref().map(|library| {
                (
                    library.preview_count(),
                    library.scene_count(),
                    library.present_count(),
                )
            })
        }) {
            Some((previews, total, _)) if previews < total => format!(
                "已读取 {previews} / {total} 个预览。缺少的预览请在 TempoHub 打开对应分类后重新读取。"
            ),
            Some((previews, total, _)) => format!("已读取 {previews} / {total} 个预览。"),
            None => "还没有读取预览。点「导入 TempoHub」选择 TempoHub 的安装或缓存目录。"
                .to_string(),
        };

        // 下发按钮从卡底搬到这一行（用户要求）：选中且可下发时才亮，二次确认也在这颗按钮上。
        let selection: String = ui
            .data(|data| data.get_temp(egui::Id::new(SCENE_SELECTION_ID)))
            .unwrap_or_default();
        let library = previous.as_ref().and_then(|scan| scan.library.as_ref());
        let selected_entry: Option<SceneEntry> =
            library.and_then(|library| library.index().by_file_name(&selection).cloned());
        let has_file = match (library, selected_entry.as_ref()) {
            (Some(library), Some(entry)) => library.has_file(&entry.file_name),
            _ => false,
        };
        // 没有本地文件但索引里给了 resource_url 时，点下发会先下载（原版行为），所以不算拦路。
        let downloadable = selected_entry.as_ref().is_some_and(|entry| {
            entry
                .resource_url
                .as_deref()
                .is_some_and(|url| !url.trim().is_empty())
        });
        // 时钟 / 频谱这类没有资源文件的分类走设备内置预设（原版 `set_preset(category, resource_id)`）。
        let preset = selected_entry.as_ref().and_then(preset_for).is_some();
        if !has_file && downloadable && !preset {
            description = "确认写入后将联网下载此场景资源。".into();
        }
        let eligible = controller.scene_apply_eligibility(
            has_file || downloadable || preset,
            selected_entry.as_ref().map(|entry| entry.scene),
        );
        let confirm_id = egui::Id::new(SCENE_APPLY_CONFIRM_ID);
        let target = (
            selection.clone(),
            controller.device().connection_epoch,
            stored_dir.clone(),
        );
        let mut confirming: Option<(String, u64, String)> = ui
            .data(|data| data.get_temp(confirm_id))
            .unwrap_or_default();
        if selection.is_empty()
            || confirming.as_ref() != Some(&target)
            || eligible.is_err()
            || controller.screen_busy()
            || controller.rescan_scenes
        {
            confirming = None;
        }
        let confirming_this = confirming.is_some();

        let mut import = false;
        let mut clear = false;
        let mut edit_dir = false;
        let busy = controller.screen_busy();
        let mut confirm_click = false;
        let mut cancel_click = false;
        let gap = ui.spacing().item_spacing.x;
        let mut buttons =
            IMPORT_BUTTON_WIDTH + CLEAR_BUTTON_WIDTH + SEND_SCENE_BUTTON_WIDTH + gap * 3.0;
        if confirming_this {
            buttons += CANCEL_BUTTON_WIDTH + gap;
        }
        ui.horizontal(|ui| {
            let text_width = (ui.available_width() - buttons).max(180.0);
            ui.allocate_ui_with_layout(
                egui::vec2(text_width, 0.0),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(&description)
                                .size(12.0)
                                .color(colors::MUTED),
                        )
                        .wrap(),
                    );
                    if ui
                        .add(egui::Link::new(
                            egui::RichText::new("本地资源目录")
                                .size(12.0)
                                .color(colors::ACCENT)
                                .underline(),
                        ))
                        .on_hover_text("不用 TempoHub 时，也可以直接指定本地场景目录")
                        .clicked()
                    {
                        edit_dir = true;
                    }
                },
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                if busy {
                    ui.disable();
                }
                clear = widgets::button_sized(ui, "清除预览缓存", CLEAR_BUTTON_WIDTH);
                import = widgets::primary_button_sized(ui, "导入 TempoHub", IMPORT_BUTTON_WIDTH);
                if confirming_this && eligible.is_ok() {
                    cancel_click = widgets::button_sized(ui, "取消", CANCEL_BUTTON_WIDTH);
                    confirm_click = widgets::danger_button(ui, "确认写入");
                } else if eligible.is_ok() {
                    if widgets::primary_button_sized(ui, "下发到设备", SEND_SCENE_BUTTON_WIDTH)
                    {
                        confirming = Some(target);
                        ui.ctx().request_repaint();
                    }
                } else {
                    let reason = eligible
                        .as_ref()
                        .err()
                        .map(String::as_str)
                        .unwrap_or_default();
                    ui.add_enabled_ui(false, |ui| {
                        widgets::primary_button_sized(ui, "下发到设备", SEND_SCENE_BUTTON_WIDTH);
                    })
                    .response
                    .on_disabled_hover_text(reason);
                }
            });
        });

        if cancel_click {
            confirming = None;
            ui.ctx().request_repaint();
        }
        if confirm_click && eligible.is_ok() && !busy {
            if let Some(entry) = selected_entry {
                let local = library
                    .filter(|lib| lib.has_file(&entry.file_name))
                    .map(|lib| lib.file_path(&entry.file_name));
                if let (None, Some((preset, scene))) = (&local, preset_for(&entry)) {
                    controller.select_preset(preset, scene);
                } else {
                    let cache = cache_dir.clone();
                    let epoch = controller.device().connection_epoch;
                    controller.start_screen_task("正在准备场景资源…", move || {
                        let payload = match local {
                            Some(path) => scene_fetch::read_resource(&path, &entry)?,
                            None => scene_fetch::ensure_resource(&cache, &entry)?.1,
                        };
                        Ok(ScreenTask::Prepared {
                            epoch,
                            category: entry.category,
                            scene: entry.scene,
                            payload,
                        })
                    });
                }
            }
            confirming = None;
            ui.ctx().request_repaint();
        }
        ui.data_mut(|data| data.insert_temp(confirm_id, confirming));

        let buffer_id = egui::Id::new(SCENE_DIR_BUFFER_ID);
        let (mut buffer, base) = ui
            .data(|data| data.get_temp::<(String, String)>(buffer_id))
            .unwrap_or_else(|| (stored_dir.clone(), stored_dir.clone()));
        if base != stored_dir {
            buffer = stored_dir.clone();
        }

        let edit_id = egui::Id::new(SCENE_DIR_EDIT_ID);
        let mut editing = ui
            .data(|data| data.get_temp::<bool>(edit_id))
            .unwrap_or(false);
        if edit_dir {
            editing = !editing;
        }
        if editing {
            ui.add_space(theme::space::S);
            ui.horizontal(|ui| {
                let gap = ui.spacing().item_spacing.x;
                let edit_width = (ui.available_width() - 80.0 - gap).max(160.0);
                ui.add(
                    egui::TextEdit::singleline(&mut buffer)
                        .desired_width(edit_width)
                        .hint_text(r"C:\Pictures\Scenes")
                        .font(theme::body(12.0)),
                );
                if widgets::button_sized(ui, "保存", 80.0) {
                    let trimmed = buffer.trim().to_string();
                    controller.settings_mut().appearance.scene_preview_directory = trimmed.clone();
                    if controller.save_settings() {
                        controller.set_status(if trimmed.is_empty() {
                            "已清空场景目录".to_string()
                        } else {
                            format!("场景目录已保存：{trimmed}")
                        });
                    }
                }
            });
            ui.add_space(theme::space::XS);
            widgets::muted(
                ui,
                "预览从本地读取。确认写入后，缺少的场景资源可能需要联网下载。",
            );
        }
        ui.data_mut(|data| data.insert_temp(edit_id, editing));
        ui.data_mut(|data| data.insert_temp(buffer_id, (buffer.clone(), stored_dir.clone())));

        let rescan = std::mem::take(&mut controller.rescan_scenes);
        if import {
            let initial = if stored_dir.is_empty() {
                None
            } else {
                Some(PathBuf::from(&stored_dir))
            };
            if let Some(picked) = crate::folder_picker::open_folder_dialog(
                "选择 EDIFIER TempoHub 安装或缓存目录",
                initial.as_deref(),
            ) {
                let cache = cache_dir.clone();
                controller.start_screen_task("正在读取 TempoHub 预览…", move || {
                    import_tempohub(&picked, &cache).map(ScreenTask::CacheUpdated)
                });
            }
        }
        if clear {
            let cache = cache_dir.clone();
            controller.start_screen_task("正在清除预览…", move || {
                clear_previews(&cache).map(ScreenTask::CacheUpdated)
            });
        }

        let dir = controller
            .settings()
            .appearance
            .scene_preview_directory
            .trim()
            .to_string();
        let scan = match ui.data(|data| data.get_temp::<Arc<SceneScan>>(scan_id)) {
            Some(scan) if !rescan && scan.dir == dir && scan.cache == cache_dir => scan,
            _ => {
                let scan = Arc::new(SceneScan::scan(dir, cache_dir.clone()));
                ui.data_mut(|data| data.insert_temp(scan_id, Arc::clone(&scan)));
                scan
            }
        };

        ui.add_space(theme::space::L);
        match (&scan.library, &scan.error) {
            (Some(library), _) => scene_library_body(ui, library),
            (None, error) => {
                // 没读到数据时列表就是空的：只在顶部保留一行原因，不再画居中的空态大段文字。
                if let Some(error) = error {
                    widgets::inline_error(ui, error);
                    ui.add_space(theme::space::S);
                }
                let height = (ui.available_height() - 4.0).max(80.0);
                ui.allocate_space(egui::vec2(ui.available_width(), height));
            }
        }
    }
}

/// 索引读成功后的正文：统计、缺失提示、筛选、网格。
fn scene_library_body(ui: &mut egui::Ui, library: &SceneLibrary) {
    let index = library.index();
    let search_id = ui.id().with("scene-search");
    let mut search = ui
        .data(|d| d.get_temp::<String>(search_id))
        .unwrap_or_default();
    ui.add(
        egui::TextEdit::singleline(&mut search)
            .hint_text("搜索场景名称或文件名")
            .desired_width(ui.available_width()),
    );
    let query = search.trim().to_lowercase();
    ui.data_mut(|d| d.insert_temp(search_id, search));
    let category_id = egui::Id::new(SCENE_CATEGORY_ID);
    let mut category: Option<u8> = ui.data(|data| data.get_temp(category_id)).unwrap_or(None);
    let gap = ui.spacing().item_spacing.x;
    let chip_width = ((ui.available_width() - gap * 4.0) / 5.0)
        .floor()
        .max(120.0);
    ui.horizontal_wrapped(|ui| {
        let read = library.preview_count();
        let total = library.scene_count();
        if category_chip(
            ui,
            chip_width,
            "全部",
            &format!("已读取 {read}/{total}"),
            category.is_none(),
        )
        .clicked()
        {
            category = None;
        }
        for value in index.categories() {
            let scenes = index.scenes_in_category(value);
            let total = scenes.len();
            let read = scenes
                .iter()
                .filter(|entry| library.has_preview(&entry.file_name))
                .count();
            if category_chip(
                ui,
                chip_width,
                &category_label(value),
                &format!("已读取 {read}/{total}"),
                category == Some(value),
            )
            .clicked()
            {
                category = Some(value);
            }
        }
    });
    ui.data_mut(|data| data.insert_temp(category_id, category));

    // 只列读得到预览（或有本地资源）的场景：没有预览、也没有资源的场景连图都画不出来。
    // 资源缺失不再挡路 —— 点下发时会按 resource_url 下载（见 scene_fetch）。
    let visible: Vec<(usize, &SceneEntry)> = index
        .scenes()
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            query.is_empty()
                || entry.file_name.to_lowercase().contains(&query)
                || scene_display_name(&entry.file_name)
                    .to_lowercase()
                    .contains(&query)
        })
        .filter(|(_, entry)| match category {
            Some(value) => entry.category == value,
            None => true,
        })
        .filter(|(_, entry)| {
            library.has_preview(&entry.file_name) || library.has_file(&entry.file_name)
        })
        .collect();

    let available = index
        .scenes()
        .iter()
        .filter(|entry| library.has_preview(&entry.file_name) || library.has_file(&entry.file_name))
        .count();

    ui.add_space(theme::space::M);
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(format!("显示 {} / {available} 个场景", visible.len()))
                .size(11.5)
                .color(colors::MUTED),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new("停止歌词同步后才能下发场景；下发后设备会停在场景画面。")
                    .size(11.5)
                    .color(colors::MUTED),
            );
        });
    });
    ui.add_space(theme::space::S);

    let selection_id = egui::Id::new(SCENE_SELECTION_ID);
    let mut selection = ui
        .data(|data| data.get_temp::<String>(selection_id))
        .unwrap_or_default();
    let mut loader = PreviewLoader {
        ctx: ui.ctx().clone(),
        budget: SCENE_PREVIEW_PER_FRAME,
    };
    // 网格在卡内滚动：189 个场景不把卡片撑高，高度吃到卡底（下发按钮在卡顶，不再留位置）。
    let grid_height = (ui.available_height() - 8.0).max(100.0);
    egui::ScrollArea::vertical()
        .id_salt("halo-scene-grid")
        .auto_shrink([false, false])
        .max_height(grid_height)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if visible.is_empty() && !query.is_empty() {
                widgets::empty_state(ui, "没有匹配的场景", "请修改关键词或切换分类");
            } else if visible.is_empty() {
                widgets::empty_state(
                    ui,
                    "还没有可显示的场景",
                    "点上面的「导入 TempoHub」把本机预览读进来",
                );
            } else {
                draw_scene_grid(ui, library, &visible, &mut selection, &mut loader);
            }
        });

    // 选中的文件在新索引里没了就清掉，免得下发时找不到文件。
    if !selection.is_empty()
        && !visible
            .iter()
            .any(|(_, entry)| entry.file_name == selection)
    {
        selection.clear();
    }
    ui.data_mut(|data| data.insert_temp(selection_id, selection.clone()));
}

/// 网格：两列（够宽时），不够宽退成一列；每张卡是「大预览图 + 下方居中说明」。
fn draw_scene_grid(
    ui: &mut egui::Ui,
    library: &SceneLibrary,
    visible: &[(usize, &SceneEntry)],
    selection: &mut String,
    loader: &mut PreviewLoader,
) {
    let gap = ui.spacing().item_spacing.x;
    let width = ui.available_width();
    let columns = if (width - gap) / 2.0 >= SCENE_CELL_MIN_WIDTH {
        2
    } else {
        1
    };
    let cell_width = ((width - gap * (columns as f32 - 1.0)) / columns as f32)
        .floor()
        .max(1.0);
    for row in visible.chunks(columns) {
        ui.horizontal(|ui| {
            for &(ordinal, entry) in row {
                let response = scene_cell(
                    ui,
                    library,
                    loader,
                    selection,
                    ordinal + 1,
                    entry,
                    cell_width,
                );
                if response
                    .on_hover_text(format!(
                        "{}\n分类 {} · 场景 {} · 第 {} 张",
                        entry.file_name,
                        entry.category,
                        entry.scene,
                        ordinal + 1
                    ))
                    .clicked()
                {
                    *selection = entry.file_name.clone();
                }
            }
        });
        ui.add_space(theme::space::S);
    }
}

fn scene_cell(
    ui: &mut egui::Ui,
    library: &SceneLibrary,
    loader: &mut PreviewLoader,
    selection: &str,
    ordinal: usize,
    entry: &SceneEntry,
    width: f32,
) -> egui::Response {
    let image_height =
        (width * SCENE_IMAGE_RATIO).clamp(SCENE_IMAGE_MIN_HEIGHT, SCENE_IMAGE_MAX_HEIGHT);
    let cell = egui::vec2(width, image_height + SCENE_CAPTION_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(cell, egui::Sense::click());
    let selected = selection == entry.file_name;
    if !ui.clip_rect().intersects(rect) {
        // 视口外的卡片只占位：不画、也不解码预览图。
        return response;
    }

    let has_preview = library.has_preview(&entry.file_name);
    let texture = if has_preview {
        loader.texture(&library.preview_path(&entry.file_name))
    } else {
        None
    };
    let has_file = library.has_file(&entry.file_name);
    let hover =
        ui.ctx()
            .animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.12);

    let rounding = egui::Rounding::same(theme::CONTROL_RADIUS);
    let image_rounding = egui::Rounding::same(8.0);
    let image = egui::Rect::from_min_size(
        rect.min + egui::vec2(6.0, 6.0),
        egui::vec2(rect.width() - 12.0, image_height - 12.0),
    );
    {
        let painter = ui.painter();
        let fill = if selected {
            colors::RAISED_HOVER
        } else {
            colors::RAISED.lerp_to_gamma(colors::RAISED_HOVER, hover)
        };
        let stroke = if selected {
            egui::Stroke::new(theme::FOCUS_WIDTH, colors::ACCENT)
        } else if hover > 0.5 {
            egui::Stroke::new(1.0_f32, colors::HAIRLINE_STRONG)
        } else {
            theme::hairline()
        };
        painter.rect_filled(rect, rounding, fill);
        painter.rect_stroke(rect, rounding, stroke);

        painter.rect_filled(image, image_rounding, colors::INK);
        match &texture {
            Some(texture) => {
                // 按原图比例缩放（contain）：场景图有 8:1、3.75:1、1.34:1 好几种，
                // 铺满会把 256×32 的点阵图纵向拉长，看着变形。
                let target = image.shrink(1.0);
                let fitted = fit_rect(target, texture.size_vec2());
                painter.with_clip_rect(image).image(
                    texture.id(),
                    fitted,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            }
            None => {
                painter.text(
                    image.center(),
                    egui::Align2::CENTER_CENTER,
                    format!("cat {:02} · scn {:02}", entry.category, entry.scene),
                    theme::number(11.0),
                    colors::SOFT,
                );
            }
        }
        painter.rect_stroke(image, image_rounding, theme::hairline());

        painter.text(
            egui::pos2(
                rect.center().x,
                image.bottom() + SCENE_CAPTION_HEIGHT * 0.5 + 2.0,
            ),
            egui::Align2::CENTER_CENTER,
            format!("场景 {:02}", ordinal),
            theme::body(12.5),
            if selected { colors::TEXT } else { colors::SOFT },
        );

        if selected {
            let center = egui::pos2(image.right() - 10.0, image.top() + 10.0);
            painter.circle_filled(center, 8.0, colors::ACCENT);
            let check = egui::Stroke::new(1.6_f32, colors::INK);
            painter.line_segment(
                [
                    egui::pos2(center.x - 3.4, center.y + 0.2),
                    egui::pos2(center.x - 1.0, center.y + 2.6),
                ],
                check,
            );
            painter.line_segment(
                [
                    egui::pos2(center.x - 1.0, center.y + 2.6),
                    egui::pos2(center.x + 3.6, center.y - 2.8),
                ],
                check,
            );
        }
    }

    if !has_file {
        // 三种缺资源状态：能下载的、设备内置的、真的没有的（原版会提示先在 TempoHub 打开该分类）。
        let (label, kind) = if entry
            .resource_url
            .as_deref()
            .is_some_and(|url| !url.trim().is_empty())
        {
            ("需下载", Chip::Neutral)
        } else if preset_for(entry).is_some() {
            ("内置", Chip::Neutral)
        } else {
            ("无资源", Chip::Danger)
        };
        let chip_rect = egui::Rect::from_min_size(
            egui::pos2(image.left() + 8.0, image.bottom() - 8.0 - 24.0),
            egui::vec2(56.0, 24.0),
        );
        let mut chip_ui = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("scene-missing-chip", entry.file_name.as_str()))
                .max_rect(chip_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        widgets::status_chip(&mut chip_ui, label, kind);
    }

    response
}

/// 本地预览图纹理缓存：按（路径 + 大小 + mtime）命中，每帧限量解码。
struct PreviewLoader {
    ctx: egui::Context,
    budget: usize,
}

impl PreviewLoader {
    fn texture(&mut self, path: &Path) -> Option<egui::TextureHandle> {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        let modified = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |delta| delta.as_millis() as u64);
        let key = egui::Id::new((
            "halo-scene-preview",
            path.to_string_lossy().into_owned(),
            meta.len(),
            modified,
        ));
        if let Some(cached) = self
            .ctx
            .data(|data| data.get_temp::<Option<egui::TextureHandle>>(key))
        {
            return cached;
        }
        if self.budget == 0 {
            return None;
        }
        self.budget -= 1;
        let handle = decode_preview(path).map(|image| {
            self.ctx.load_texture(
                format!("scene-preview:{}", path.display()),
                image,
                egui::TextureOptions::LINEAR,
            )
        });
        self.ctx
            .data_mut(|data| data.insert_temp(key, handle.clone()));
        handle
    }
}

fn decode_preview(path: &Path) -> Option<egui::ColorImage> {
    let file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > halo_core::tempohub::MAX_IMAGE_BYTES as u64 {
        return None;
    }
    let reader = image::ImageReader::new(std::io::BufReader::new(file))
        .with_guessed_format()
        .ok()?;
    let decoded = crate::artwork::decode_limited(reader)?;
    if decoded.width() == 0 || decoded.height() == 0 {
        return None;
    }
    let scaled = decoded.thumbnail(SCENE_PREVIEW_MAX_SIDE, SCENE_PREVIEW_MAX_SIDE);
    let rgba = scaled.to_rgba8();
    let (width, height) = rgba.dimensions();
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [width as usize, height as usize],
        rgba.as_raw(),
    ))
}

/// 按原图比例把贴图缩进矩形里（contain，居中，不裁也不拉伸）。
fn fit_rect(target: egui::Rect, size: egui::Vec2) -> egui::Rect {
    if size.x <= 0.0 || size.y <= 0.0 || target.width() <= 0.0 || target.height() <= 0.0 {
        return target;
    }
    let scale = (target.width() / size.x).min(target.height() / size.y);
    egui::Rect::from_center_size(target.center(), egui::vec2(size.x * scale, size.y * scale))
}

/// 卡片名字 = 文件名去扩展名；索引里是 32 位十六进制，截到 12 个字符。
fn scene_display_name(file_name: &str) -> String {
    let stem = file_name
        .rsplit_once('.')
        .map_or(file_name, |(stem, _)| stem);
    let mut chars = stem.chars();
    let short: String = chars.by_ref().take(12).collect();
    if chars.next().is_some() {
        format!("{short}…")
    } else {
        short
    }
}

/// 索引里没有资源地址的场景（时钟、频谱）是设备内置画面：原版直接
/// `set_preset(category, resource_id)`，不需要下发任何文件。
fn preset_for(entry: &SceneEntry) -> Option<(UiPreset, u8)> {
    if entry
        .resource_url
        .as_deref()
        .is_some_and(|url| !url.trim().is_empty())
    {
        return None;
    }
    let preset = UiPreset::from_byte(entry.category)?;
    let scene = u8::try_from(entry.resource_id).ok()?;
    Some((preset, scene))
}

/// 分类胶囊：上行分类名、下行「已读取 N/M」，选中时琥珀描边。
fn category_chip(
    ui: &mut egui::Ui,
    width: f32,
    title: &str,
    detail: &str,
    selected: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 40.0), egui::Sense::click());
    let hover =
        ui.ctx()
            .animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.12);
    let painter = ui.painter();
    let rounding = egui::Rounding::same(10.0);
    let fill = if selected {
        colors::with_alpha(colors::ACCENT, 26)
    } else {
        colors::RAISED.lerp_to_gamma(colors::RAISED_HOVER, hover)
    };
    painter.rect_filled(rect, rounding, fill);
    painter.rect_stroke(
        rect,
        rounding,
        if selected {
            egui::Stroke::new(1.0_f32, colors::ACCENT)
        } else if hover > 0.5 {
            egui::Stroke::new(1.0_f32, colors::HAIRLINE_STRONG)
        } else {
            theme::hairline()
        },
    );
    painter.text(
        egui::pos2(rect.left() + 12.0, rect.top() + 12.0),
        egui::Align2::LEFT_CENTER,
        title,
        theme::body(12.5),
        if selected { colors::TEXT } else { colors::SOFT },
    );
    painter.text(
        egui::pos2(rect.left() + 12.0, rect.top() + 28.0),
        egui::Align2::LEFT_CENTER,
        detail,
        theme::number(10.5),
        colors::MUTED,
    );
    response
}

fn category_label(category: u8) -> String {
    UiPreset::from_byte(category).map_or_else(
        || format!("分类 {category}"),
        |preset| preset_label(preset).to_string(),
    )
}

/// 32×8 点阵预览：先画文字，再用背景色画格线把文字切成像素块。
pub(super) fn matrix_preview(ui: &mut egui::Ui, text: &str, color: TextColor, layout: TextLayout) {
    let width = ui.available_width().clamp(200.0, 460.0);
    let height = width / 4.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let background = egui::Color32::from_rgb(0x04, 0x06, 0x0A);
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        egui::Rounding::same(theme::CONTROL_RADIUS),
        background,
    );
    painter.rect_stroke(
        rect,
        egui::Rounding::same(theme::CONTROL_RADIUS),
        theme::hairline(),
    );

    let cell = (rect.width() - 28.0) / 32.0;
    let matrix = egui::Rect::from_center_size(rect.center(), egui::vec2(cell * 32.0, cell * 8.0));
    let (red, green, blue) = color.rgb();
    let shown = if text.trim().is_empty() { "HALO" } else { text };
    let font = theme::display((cell * 4.6).clamp(9.0, 28.0));
    let (position, alignment) = match layout {
        TextLayout::Left => (matrix.left_center(), egui::Align2::LEFT_CENTER),
        TextLayout::Right => (matrix.right_center(), egui::Align2::RIGHT_CENTER),
        _ if layout.is_scroll() => {
            let length = painter
                .layout_no_wrap(shown.to_owned(), font.clone(), colors::TEXT)
                .size()
                .x;
            let distance = matrix.width() + length;
            let offset = (ui.input(|i| i.time) * 64.0 % distance as f64) as f32;
            let x = if layout == TextLayout::ScrollRightToLeft {
                matrix.right() - offset
            } else {
                matrix.left() - length + offset
            };
            (egui::pos2(x, matrix.center().y), egui::Align2::LEFT_CENTER)
        }
        _ => (matrix.center(), egui::Align2::CENTER_CENTER),
    };
    painter.with_clip_rect(matrix).text(
        position,
        alignment,
        shown,
        font,
        egui::Color32::from_rgb(red, green, blue).gamma_multiply(0.92),
    );

    let gap = (cell * 0.16).max(1.0);
    let stroke = egui::Stroke::new(gap, background);
    for index in 1..32 {
        let x = matrix.left() + index as f32 * cell;
        painter.line_segment(
            [egui::pos2(x, matrix.top()), egui::pos2(x, matrix.bottom())],
            stroke,
        );
    }
    for index in 1..8 {
        let y = matrix.top() + index as f32 * cell;
        painter.line_segment(
            [egui::pos2(matrix.left(), y), egui::pos2(matrix.right(), y)],
            stroke,
        );
    }

    painter.text(
        egui::pos2(rect.right() - 12.0, rect.bottom() - 12.0),
        egui::Align2::RIGHT_BOTTOM,
        "32 × 8",
        theme::number(10.0),
        colors::MUTED,
    );
}

fn solid_tile(ui: &mut egui::Ui, name: &str, rgb: (u8, u8, u8)) -> bool {
    let width = ui.available_width().max(80.0);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 52.0), egui::Sense::click());
    let painter = ui.painter();
    painter.rect_filled(rect, egui::Rounding::same(8.0), colors::TRANSPARENT);
    painter.rect_stroke(rect, egui::Rounding::same(8.0), theme::hairline());
    painter.circle_filled(
        egui::pos2(rect.left() + 18.0, rect.center().y),
        10.0,
        egui::Color32::from_rgb(rgb.0, rgb.1, rgb.2),
    );
    painter.text(
        egui::pos2(rect.left() + 36.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        name,
        theme::body(13.0),
        colors::SOFT,
    );
    response.clicked()
}

const SOLID_COLORS: [(&str, (u8, u8, u8)); 4] = [
    ("暖白", (0xFF, 0xF2, 0xD6)),
    ("青", (0x26, 0xE7, 0xE1)),
    ("蓝", (0x34, 0xA9, 0xFF)),
    ("品红", (0xE4, 0x44, 0xD2)),
];

fn preset_label(preset: UiPreset) -> &'static str {
    match preset {
        UiPreset::Clock => "时钟",
        UiPreset::Game => "游戏",
        UiPreset::Work => "工作",
        UiPreset::Reading => "阅读",
        UiPreset::Cat => "猫",
        UiPreset::Dog => "狗",
        UiPreset::Meme => "梗图",
        UiPreset::Cyber => "赛博",
        UiPreset::Spectrum => "频谱",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_previews_preserves_scene_resources() {
        let dir = std::env::temp_dir().join(format!("halo-previews-{}", std::process::id()));
        let resource = dir.join("resources/example.bin");
        let image = dir.join("previews/example.png");
        std::fs::create_dir_all(resource.parent().unwrap()).unwrap();
        std::fs::create_dir_all(image.parent().unwrap()).unwrap();
        std::fs::write(&resource, b"resource").unwrap();
        std::fs::write(&image, b"preview").unwrap();
        clear_previews(&dir).unwrap();
        clear_previews(&dir).unwrap();
        assert!(!image.exists());
        assert_eq!(std::fs::read(resource).unwrap(), b"resource");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
