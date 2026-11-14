//! 屏幕页：自定义文字（32×8 点阵预览）+ 纯色 + 场景网格。
//!
//! 字符上限本来就是设备侧的规则：静态布局 16 字、滚动布局 32 字（计划 §2.5）。
//! 这里在前端就拦住超限，避免发出会被设备拒绝的帧。
//!
//! 场景网格（F11/F13）只读本地目录里的索引与资源文件：索引里的 preview_url /
//! resource_url 是联网地址，这里一律不碰；选中结果只留在本页 egui memory。
//! F12 的下发条在场景卡底部：行内二次确认之后才走 `controller.apply_scene`，
//! 守卫（连接 / 型号 / 保留号 / 文件长度）都在 controller 里，本页只负责画原因。

use std::path::Path;
use std::sync::Arc;

use eframe::egui;

use halo_core::protocol::constants::{
    TextColor, TextLayout, UiPreset, A106_SCROLL_TEXT_MAX_CHARACTERS,
    A106_STATIC_TEXT_MAX_CHARACTERS,
};
use halo_core::scene_index::SceneEntry;

use crate::controller::HaloController;
use crate::ui::pages::page_title;
use crate::ui::pages::scene_library::SceneLibrary;
use crate::ui::theme::{self, colors};
use crate::ui::widgets::{self, Chip};

pub fn show(ui: &mut egui::Ui, controller: &mut HaloController) {
    page_title(ui, "屏幕", "自定义文字 · 纯色 · 场景");

    let connected = controller.device().connected;
    let gap = theme::PAGE_SPACING;
    let left = (ui.available_width() - gap) * 7.0 / 12.0;
    let right = (ui.available_width() - gap) - left;

    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(left, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| text_card(ui, controller, connected),
        );
        ui.add_space(gap);
        ui.allocate_ui_with_layout(
            egui::vec2(right, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| solid_card(ui, controller, connected),
        );
    });

    ui.add_space(theme::PAGE_SPACING);
    scene_card(ui, controller);
}

fn text_card(ui: &mut egui::Ui, controller: &mut HaloController, connected: bool) {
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
        let response = ui.add(
            egui::TextEdit::singleline(&mut buffer)
                .desired_width(ui.available_width())
                .hint_text("输入要显示在点阵屏上的文字")
                .font(theme::body(14.0)),
        );
        if response.changed() {
            controller.draft_mut().custom_text = buffer.clone();
        }
        let count = buffer.chars().count();
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!("{count} / {limit} 字"))
                    .font(theme::number(11.0))
                    .color(if count > limit {
                        colors::DANGER
                    } else {
                        colors::MUTED
                    }),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(if layout.is_scroll() {
                        "滚动布局上限 32 字"
                    } else {
                        "静态布局上限 16 字"
                    })
                    .size(11.0)
                    .color(colors::MUTED),
                );
            });
        });

        ui.add_space(theme::space::M);
        widgets::section_label(ui, "文字效果");
        ui.add_space(theme::space::XS);
        ui.horizontal_wrapped(|ui| {
            for candidate in TextLayout::ALL {
                if widgets::choice_button(ui, layout_label(candidate), candidate == layout) {
                    controller.draft_mut().text_layout = candidate;
                }
            }
        });

        ui.add_space(theme::space::M);
        widgets::section_label(ui, "文字颜色");
        ui.add_space(theme::space::XS);
        ui.horizontal_wrapped(|ui| {
            for candidate in [
                TextColor::White,
                TextColor::Red,
                TextColor::Green,
                TextColor::Blue,
                TextColor::Yellow,
                TextColor::Cyan,
                TextColor::Magenta,
            ] {
                if color_swatch(ui, candidate, candidate == color) {
                    controller.draft_mut().text_color = candidate;
                }
            }
        });

        ui.add_space(theme::space::L);
        matrix_preview(ui, &buffer, color);

        ui.add_space(theme::space::L);
        ui.horizontal(|ui| {
            let valid = connected && !buffer.trim().is_empty() && count <= limit;
            ui.add_enabled_ui(valid, |ui| {
                if widgets::primary_button(ui, "发送到屏幕") {
                    controller.send_custom_text(&buffer, layout, color);
                    controller.set_status("已发送自定义文字");
                }
            });
            if widgets::button(ui, "退出歌词模式") {
                controller.leave_lyric_mode();
            }
        });
        if !connected {
            ui.add_space(theme::space::S);
            widgets::muted(ui, "连接音响后可发送；文字写入会中断当前歌词。");
        }
    });
}

fn solid_card(ui: &mut egui::Ui, controller: &mut HaloController, connected: bool) {
    widgets::panel(ui, |ui| {
        widgets::card_header(ui, "纯色", Some(("整屏", Chip::Offline)));
        ui.add_space(theme::space::M);
        widgets::muted(ui, "整屏填色会覆盖当前画面，用于校色与快速复位。");
        ui.add_space(theme::space::M);
        ui.add_enabled_ui(connected, |ui| {
            for pair in [0usize, 2] {
                ui.horizontal(|ui| {
                    let tile_width = (ui.available_width() - theme::space::S) / 2.0;
                    for (offset, &(name, rgb)) in SOLID_COLORS[pair..pair + 2].iter().enumerate() {
                        ui.allocate_ui_with_layout(
                            egui::vec2(tile_width, 56.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                if solid_tile(ui, name, rgb) {
                                    controller.set_pixel_color(rgb.0, rgb.1, rgb.2);
                                    controller.set_status("已发送整屏纯色");
                                }
                            },
                        );
                        if offset == 0 {
                            ui.add_space(theme::space::S);
                        }
                    }
                });
                if pair == 0 {
                    ui.add_space(theme::space::S);
                }
            }
        });
    });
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
/// 名称搜索词。
const SCENE_SEARCH_ID: &str = "halo-scene-search";
/// 分类筛选（u8）；没存 = 全部。
const SCENE_CATEGORY_ID: &str = "halo-scene-category";
/// 下发二次确认态：值是待确认的 file_name（空串 = 没有确认态）。
const SCENE_APPLY_CONFIRM_ID: &str = "halo-scene-apply-confirm";

/// 卡片最小宽度（需求里的 148）。
const SCENE_CELL_MIN_WIDTH: f32 = 148.0;
/// 卡片高度。
const SCENE_CELL_HEIGHT: f32 = 92.0;
/// 缩略图边长：卡片高 92，上下各留 8。
const SCENE_THUMB_SIZE: f32 = 76.0;
/// 预览图解码后的最长边；189 张 × 160² × 4B ≈ 19 MB 上限。
const SCENE_PREVIEW_MAX_SIDE: u32 = 160;
/// 每帧最多解码几张预览图，避免首次进页一次解码 189 张卡住界面。
const SCENE_PREVIEW_PER_FRAME: usize = 4;
/// 卡片名字最多显示几个字符（索引里的 file_name 是 32 位十六进制，太长）。
const SCENE_NAME_MAX_CHARS: usize = 12;

/// 一次目录扫描的缓存：目录没变就不重新读索引。
struct SceneScan {
    dir: String,
    library: Option<Arc<SceneLibrary>>,
    error: Option<String>,
}

impl SceneScan {
    fn scan(dir: String) -> Self {
        if dir.is_empty() {
            return Self {
                dir,
                library: None,
                error: None,
            };
        }
        match SceneLibrary::load(Path::new(&dir)) {
            Ok(library) => Self {
                dir,
                library: Some(Arc::new(library)),
                error: None,
            },
            Err(error) => Self {
                dir,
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

fn scene_card(ui: &mut egui::Ui, controller: &mut HaloController) {
    widgets::panel(ui, |ui| {
        let scan_id = egui::Id::new(SCENE_SCAN_ID);
        // 胶囊用的是上一帧的扫描结果：本帧的保存 / 重扫要到下面才发生。
        let chip = ui
            .data(|data| data.get_temp::<Arc<SceneScan>>(scan_id))
            .map_or(("未配置目录", Chip::Offline), |scan| scan.chip());
        widgets::card_header(ui, "场景", Some(chip));
        ui.add_space(theme::space::M);

        let buffer_id = egui::Id::new(SCENE_DIR_BUFFER_ID);
        let stored_dir = controller
            .settings()
            .appearance
            .scene_preview_directory
            .trim()
            .to_string();
        // 与设置页共用同一个设置值：那边改了目录，这里下一帧跟着刷新；编辑中未保存的文本不丢。
        let (mut buffer, base) = ui
            .data(|data| data.get_temp::<(String, String)>(buffer_id))
            .unwrap_or_else(|| (stored_dir.clone(), stored_dir.clone()));
        if base != stored_dir {
            buffer = stored_dir.clone();
        }
        let mut save = false;
        let mut rescan = false;

        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("资源目录")
                    .font(theme::body(13.0))
                    .color(colors::TEXT),
            );
            let gap = ui.spacing().item_spacing.x;
            let edit_width = (ui.available_width() - 166.0 - gap * 2.0).max(120.0);
            ui.add(
                egui::TextEdit::singleline(&mut buffer)
                    .desired_width(edit_width)
                    .hint_text(r"C:\Pictures\Scenes")
                    .font(theme::body(12.0)),
            );
            save = widgets::button(ui, "保存");
            rescan = widgets::button(ui, "重新扫描");
        });
        ui.data_mut(|data| data.insert_temp(buffer_id, (buffer.clone(), stored_dir.clone())));

        ui.add_space(theme::space::S);
        widgets::muted(
            ui,
            "只允许本地导入，不联网：资源文件放 <目录>/<文件名>，可选 <目录>/previews/<文件名>.png 作为本地预览图。",
        );

        if save {
            let trimmed = buffer.trim().to_string();
            controller.settings_mut().appearance.scene_preview_directory = trimmed.clone();
            controller.save_settings();
            if !controller.status().starts_with("保存设置失败") {
                controller.set_status(if trimmed.is_empty() {
                    "已清空场景目录".to_string()
                } else {
                    format!("场景目录已保存：{trimmed}")
                });
            }
        }

        // 目录变了就重扫；点「重新扫描」强制重扫（用来发现新增 / 删除的文件）。
        let dir = controller
            .settings()
            .appearance
            .scene_preview_directory
            .trim()
            .to_string();
        let scan = match ui.data(|data| data.get_temp::<Arc<SceneScan>>(scan_id)) {
            Some(scan) if !rescan && scan.dir == dir => scan,
            _ => {
                let scan = Arc::new(SceneScan::scan(dir));
                ui.data_mut(|data| data.insert_temp(scan_id, Arc::clone(&scan)));
                scan
            }
        };

        ui.add_space(theme::space::L);
        match (&scan.library, &scan.error) {
            (Some(library), _) => scene_library_body(ui, library, controller),
            (None, Some(error)) => {
                widgets::empty_state(
                    ui,
                    "无法加载场景索引",
                    "资源目录里应该有 A160 的 scene-preview-index-a160.json",
                );
                ui.add_space(theme::space::XS);
                widgets::inline_error(ui, error);
            }
            (None, None) => {
                widgets::empty_state(
                    ui,
                    "还没有配置场景资源目录",
                    "把 A160 的索引 JSON 和资源文件放进同一个本地目录，填到上面的「资源目录」再保存。",
                );
            }
        }
    });
}

/// 索引读成功后的正文：统计、缺失提示、筛选、网格、下发条。
fn scene_library_body(ui: &mut egui::Ui, library: &SceneLibrary, controller: &mut HaloController) {
    let index = library.index();
    widgets::muted(
        ui,
        &format!(
            "索引 {} · {} 个场景 / {} 个分类 · 固件 {} · 产品 {}",
            index_name(library),
            library.scene_count(),
            index.categories().len(),
            index.firmware_version(),
            index.product_id(),
        ),
    );
    widgets::muted(
        ui,
        &format!(
            "本地资源 {}/{} · 本地预览 {}/{}",
            library.present_count(),
            library.scene_count(),
            library.preview_count(),
            library.scene_count(),
        ),
    );
    let dir = library.dir().display().to_string();
    ui.add(
        egui::Label::new(
            egui::RichText::new(format!("目录 {dir}"))
                .size(12.0)
                .color(colors::MUTED),
        )
        .truncate(),
    )
    .on_hover_text(dir);
    if library.missing_count() > 0 {
        widgets::muted(
            ui,
            &format!(
                "缺 {} 个资源文件，例如：{}",
                library.missing_count(),
                library.missing_sample().join("、"),
            ),
        );
    }

    ui.add_space(theme::space::M);
    let search_id = egui::Id::new(SCENE_SEARCH_ID);
    let mut search = ui
        .data(|data| data.get_temp::<String>(search_id))
        .unwrap_or_default();
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("搜索")
                .font(theme::body(12.0))
                .color(colors::MUTED),
        );
        ui.add(
            egui::TextEdit::singleline(&mut search)
                .desired_width(ui.available_width())
                .hint_text("按文件名过滤")
                .font(theme::body(12.5)),
        );
    });
    ui.data_mut(|data| data.insert_temp(search_id, search.clone()));

    let category_id = egui::Id::new(SCENE_CATEGORY_ID);
    let mut category: Option<u8> = ui.data(|data| data.get_temp(category_id)).unwrap_or(None);
    ui.add_space(theme::space::S);
    ui.horizontal_wrapped(|ui| {
        if widgets::choice_button(
            ui,
            &format!("全部 {}", library.scene_count()),
            category.is_none(),
        ) {
            category = None;
        }
        for value in index.categories() {
            let count = index.scenes_in_category(value).len();
            let label = format!("{} {count}", category_label(value));
            if widgets::choice_button(ui, &label, category == Some(value)) {
                category = Some(value);
            }
        }
    });
    ui.data_mut(|data| data.insert_temp(category_id, category));

    let query = search.trim().to_lowercase();
    let visible: Vec<(usize, &SceneEntry)> = index
        .scenes()
        .iter()
        .enumerate()
        .filter(|(_, entry)| match category {
            Some(value) => entry.category == value,
            None => true,
        })
        .filter(|(_, entry)| {
            query.is_empty() || entry.file_name.to_ascii_lowercase().contains(&query)
        })
        .collect();

    ui.add_space(theme::space::XS);
    widgets::muted(
        ui,
        &format!("显示 {} / {} 个场景", visible.len(), library.scene_count()),
    );
    ui.add_space(theme::space::S);

    let selection_id = egui::Id::new(SCENE_SELECTION_ID);
    let mut selection = ui
        .data(|data| data.get_temp::<String>(selection_id))
        .unwrap_or_default();
    let mut loader = PreviewLoader {
        ctx: ui.ctx().clone(),
        budget: SCENE_PREVIEW_PER_FRAME,
    };
    if visible.is_empty() {
        widgets::empty_state(ui, "没有匹配的场景", "换一个关键词，或把分类切回「全部」");
    } else {
        draw_scene_grid(ui, library, &visible, &mut selection, &mut loader);
    }

    // 选中的文件在新索引里没了就清掉，免得底部提示与实际不符。
    if !selection.is_empty() && index.by_file_name(&selection).is_none() {
        selection.clear();
    }
    ui.data_mut(|data| data.insert_temp(selection_id, selection.clone()));

    let selected_entry = index
        .scenes()
        .iter()
        .find(|entry| entry.file_name == selection);
    scene_apply_bar(ui, controller, library, selected_entry);
}

/// 底部下发条：分类 / 场景 / 文件状态 + 「下发到设备」+ 行内二次确认。
///
/// 能不能下发由 `controller.scene_apply_eligibility` 说了算（纯函数 + 设备快照）；
/// 这里只把 Err 画成一行 muted 原因。二次确认是防误触的唯一闸门：确认之后才调
/// `controller.apply_scene`，成功/失败都落到状态栏，然后收起确认态。
fn scene_apply_bar(
    ui: &mut egui::Ui,
    controller: &mut HaloController,
    library: &SceneLibrary,
    entry: Option<&SceneEntry>,
) {
    ui.add_space(theme::space::S);
    widgets::separator(ui);

    // 按钮状态先算：不可下发时保持禁用（不是隐藏），原因写在下面一行。
    let has_file = entry.is_some_and(|entry| library.has_file(&entry.file_name));
    let scene = entry.map(|entry| entry.scene);
    let blocked = controller.scene_apply_eligibility(has_file, scene);

    let confirm_id = egui::Id::new(SCENE_APPLY_CONFIRM_ID);
    let mut confirming = ui
        .data(|data| data.get_temp::<String>(confirm_id))
        .unwrap_or_default();

    ui.horizontal(|ui| {
        match entry {
            Some(entry) => {
                ui.label(
                    egui::RichText::new(format!(
                        "分类 {:02} · 场景 {:02}",
                        entry.category, entry.scene
                    ))
                    .font(theme::number(12.5))
                    .color(colors::TEXT),
                );
                ui.label(
                    egui::RichText::new(scene_display_name(&entry.file_name))
                        .font(theme::body(12.5))
                        .color(colors::SOFT),
                )
                .on_hover_text(entry.file_name.clone());
                let (text, color) = if has_file {
                    ("本地资源已就位", colors::SUCCESS)
                } else {
                    ("缺本地文件", colors::DANGER)
                };
                ui.label(egui::RichText::new(text).size(11.5).color(color));
            }
            None => widgets::muted(ui, "尚未选择场景"),
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if blocked.is_ok() {
                if widgets::primary_button(ui, "下发到设备") {
                    confirming = entry
                        .map(|entry| entry.file_name.clone())
                        .unwrap_or_default();
                }
            } else {
                ui.add_enabled_ui(false, |ui| {
                    widgets::primary_button(ui, "下发到设备");
                });
            }
        });
    });

    if let Some(entry) = entry {
        if confirming == entry.file_name {
            ui.add_space(theme::space::S);
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("确认把这份场景写入设备！")
                        .font(theme::body(12.5))
                        .color(colors::DANGER),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::danger_button(ui, "确认写入") {
                        let path = library.dir().join(&entry.file_name);
                        match controller.apply_scene(entry.category, entry.scene, &path) {
                            Ok(()) => controller.set_status(format!(
                                "已下发场景 {:02}/{:02}：{}",
                                entry.category,
                                entry.scene,
                                scene_display_name(&entry.file_name)
                            )),
                            Err(message) => controller.set_status(message),
                        }
                        confirming.clear();
                        // 按钮态是本帧画完才改的，补一次重绘，下一帧就收起确认行。
                        ui.ctx().request_repaint();
                    }
                    if widgets::button(ui, "取消") {
                        confirming.clear();
                        ui.ctx().request_repaint();
                    }
                });
            });
        }
    }

    if let Err(reason) = &blocked {
        ui.add_space(theme::space::XS);
        widgets::muted(ui, &format!("不能下发：{reason}"));
    }

    // 确认态只活在 egui memory：切页即丢，也不进 settings。
    ui.data_mut(|data| data.insert_temp(confirm_id, confirming));
}

fn index_name(library: &SceneLibrary) -> String {
    library.index_path().file_name().map_or_else(
        || library.index_path().display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// 网格：按可用宽度决定 3 / 2 / 1 列，保证每格至少 148 宽、且不横向溢出。
fn draw_scene_grid(
    ui: &mut egui::Ui,
    library: &SceneLibrary,
    visible: &[(usize, &SceneEntry)],
    selection: &mut String,
    loader: &mut PreviewLoader,
) {
    let gap = ui.spacing().item_spacing.x;
    let width = ui.available_width();
    let columns = if (width - gap * 2.0) / 3.0 >= SCENE_CELL_MIN_WIDTH {
        3
    } else if (width - gap) / 2.0 >= SCENE_CELL_MIN_WIDTH {
        2
    } else {
        1
    };
    let cell_width = ((width - gap * (columns as f32 - 1.0)) / columns as f32)
        .floor()
        .max(1.0);
    let cell = egui::vec2(cell_width, SCENE_CELL_HEIGHT);
    for row in visible.chunks(columns) {
        ui.horizontal(|ui| {
            for &(ordinal, entry) in row {
                let response = scene_cell(ui, library, loader, selection, ordinal + 1, entry, cell);
                if response
                    .on_hover_text(format!(
                        "{}\n分类 {} · 场景 {}",
                        entry.file_name, entry.category, entry.scene
                    ))
                    .clicked()
                {
                    *selection = entry.file_name.clone();
                }
            }
        });
    }
}

fn scene_cell(
    ui: &mut egui::Ui,
    library: &SceneLibrary,
    loader: &mut PreviewLoader,
    selection: &str,
    ordinal: usize,
    entry: &SceneEntry,
    cell: egui::Vec2,
) -> egui::Response {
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
    let thumb_rounding = egui::Rounding::same(8.0);
    let thumb = egui::Rect::from_min_size(
        rect.min + egui::vec2(8.0, 8.0),
        egui::vec2(SCENE_THUMB_SIZE, SCENE_THUMB_SIZE),
    );
    let text_left = thumb.right() + 10.0;
    let text_clip = egui::Rect::from_min_max(
        egui::pos2(text_left, rect.top()),
        egui::pos2((rect.right() - 8.0).max(text_left + 1.0), rect.bottom()),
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

        painter.rect_filled(thumb, thumb_rounding, colors::INK);
        match &texture {
            Some(texture) => {
                painter.with_clip_rect(thumb).image(
                    texture.id(),
                    thumb.shrink(1.0),
                    cover_uv(texture.size_vec2()),
                    egui::Color32::WHITE,
                );
            }
            None => {
                let x = thumb.center().x;
                painter.text(
                    egui::pos2(x, thumb.top() + 20.0),
                    egui::Align2::CENTER_CENTER,
                    format!("cat {:02}", entry.category),
                    theme::number(9.0),
                    colors::SOFT,
                );
                painter.text(
                    egui::pos2(x, thumb.top() + 34.0),
                    egui::Align2::CENTER_CENTER,
                    format!("scn {:02}", entry.scene),
                    theme::number(9.0),
                    colors::SOFT,
                );
                painter.text(
                    egui::pos2(x, thumb.top() + 56.0),
                    egui::Align2::CENTER_CENTER,
                    format!("#{ordinal:03}"),
                    theme::number(9.0),
                    colors::MUTED,
                );
            }
        }
        painter.rect_stroke(thumb, thumb_rounding, theme::hairline());

        let text_painter = painter.with_clip_rect(text_clip);
        text_painter.text(
            egui::pos2(text_left, rect.top() + 24.0),
            egui::Align2::LEFT_CENTER,
            scene_display_name(&entry.file_name),
            theme::body(13.0),
            if selected { colors::TEXT } else { colors::SOFT },
        );
        text_painter.text(
            egui::pos2(text_left, rect.top() + 42.0),
            egui::Align2::LEFT_CENTER,
            format!("{:02}/{:02}", entry.category, entry.scene),
            theme::number(10.5),
            colors::MUTED,
        );
        if has_file && texture.is_none() {
            text_painter.text(
                egui::pos2(text_left, rect.top() + 68.0),
                egui::Align2::LEFT_CENTER,
                "本地已就位",
                theme::body(11.0),
                colors::SUCCESS,
            );
        }

        if selected {
            let center = egui::pos2(thumb.right() - 6.0, thumb.top() + 6.0);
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
        let chip_rect = egui::Rect::from_min_size(
            egui::pos2(text_left, rect.bottom() - 8.0 - 24.0),
            egui::vec2(text_clip.width().max(40.0), 24.0),
        );
        let mut chip_ui = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("scene-missing-chip", entry.file_name.as_str()))
                .max_rect(chip_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        widgets::status_chip(&mut chip_ui, "缺文件", Chip::Danger);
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
    let bytes = std::fs::read(path).ok()?;
    let decoded = image::load_from_memory(&bytes).ok()?;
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

/// 让贴图按 cover 方式铺满方形缩略图（居中裁切）。
fn cover_uv(size: egui::Vec2) -> egui::Rect {
    let mut uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    if size.x > size.y && size.x > 0.0 {
        let half = (1.0 - size.y / size.x) * 0.5;
        uv.min.x = half;
        uv.max.x = 1.0 - half;
    } else if size.y > size.x && size.y > 0.0 {
        let half = (1.0 - size.x / size.y) * 0.5;
        uv.min.y = half;
        uv.max.y = 1.0 - half;
    }
    uv
}

/// 卡片名字 = 文件名去扩展名；索引里是 32 位十六进制，截到 12 个字符。
fn scene_display_name(file_name: &str) -> String {
    let stem = file_name
        .rsplit_once('.')
        .map_or(file_name, |(stem, _)| stem);
    let mut chars = stem.chars();
    let short: String = chars.by_ref().take(SCENE_NAME_MAX_CHARS).collect();
    if chars.next().is_some() {
        format!("{short}…")
    } else {
        short
    }
}

fn category_label(category: u8) -> String {
    UiPreset::from_byte(category).map_or_else(
        || format!("分类 {category}"),
        |preset| preset_label(preset).to_string(),
    )
}

/// 32×8 点阵预览：先画文字，再用背景色画格线把文字切成像素块。
fn matrix_preview(ui: &mut egui::Ui, text: &str, color: TextColor) {
    let width = ui.available_width().clamp(200.0, 460.0);
    let height = width / 4.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let background = egui::Color32::from_rgb(0x04, 0x06, 0x0A);
    let painter = ui.painter();
    painter.rect_filled(rect, egui::Rounding::same(theme::CONTROL_RADIUS), background);
    painter.rect_stroke(rect, egui::Rounding::same(theme::CONTROL_RADIUS), theme::hairline());

    let cell = (rect.width() - 28.0) / 32.0;
    let matrix = egui::Rect::from_center_size(
        rect.center(),
        egui::vec2(cell * 32.0, cell * 8.0),
    );
    let (red, green, blue) = color.rgb();
    let shown = if text.trim().is_empty() { "HALO" } else { text };
    let font = theme::display((cell * 4.6).clamp(9.0, 28.0));
    painter.with_clip_rect(matrix).text(
        matrix.center(),
        egui::Align2::CENTER_CENTER,
        shown,
        font,
        egui::Color32::from_rgb(red, green, blue).gamma_multiply(0.92),
    );

    let gap = (cell * 0.16).max(1.0);
    let stroke = egui::Stroke::new(gap, background);
    for index in 1..32 {
        let x = matrix.left() + index as f32 * cell;
        painter.line_segment(
            [
                egui::pos2(x, matrix.top()),
                egui::pos2(x, matrix.bottom()),
            ],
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

fn color_swatch(ui: &mut egui::Ui, color: TextColor, selected: bool) -> bool {
    let font = theme::body(12.5);
    let label = color_label(color);
    let width = 28.0 + widgets::measure(ui, label, &font);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 28.0), egui::Sense::click());
    if response.clicked() {
        response.request_focus();
    }
    let (red, green, blue) = color.rgb();
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        egui::Rounding::same(8.0),
        if selected {
            colors::with_alpha(colors::ACCENT, 18)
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
        egui::pos2(rect.left() + 12.0, rect.center().y),
        4.5,
        egui::Color32::from_rgb(red, green, blue),
    );
    painter.text(
        egui::pos2(rect.left() + 22.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        if selected { colors::ACCENT } else { colors::SOFT },
    );
    response.clicked()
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

fn layout_label(layout: TextLayout) -> &'static str {
    match layout {
        TextLayout::Left => "左对齐",
        TextLayout::Center => "居中",
        TextLayout::Right => "右对齐",
        TextLayout::Stretch => "两端对齐",
        TextLayout::ScrollLeftToRight => "滚动 L→R",
        TextLayout::ScrollRightToLeft => "滚动 R→L",
        TextLayout::VerticalSwitch => "上下切换",
    }
}

fn color_label(color: TextColor) -> &'static str {
    match color {
        TextColor::White => "白",
        TextColor::Red => "红",
        TextColor::Green => "绿",
        TextColor::Blue => "蓝",
        TextColor::Yellow => "黄",
        TextColor::Cyan => "青",
        TextColor::Magenta => "品红",
    }
}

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
