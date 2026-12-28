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
use std::time::Duration;

use crossbeam_channel::{unbounded, Receiver, Sender};
use eframe::egui;
use parking_lot::Mutex;

use halo_core::protocol::constants::{
    TextColor, UiPreset, A106_SCROLL_TEXT_MAX_CHARACTERS, A106_STATIC_TEXT_MAX_CHARACTERS,
};
use halo_core::scene_index::SceneEntry;

use crate::controller::HaloController;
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
    text_card(ui, controller, connected);

    ui.add_space(theme::PAGE_SPACING);
    // 场景卡吃掉剩余高度：网格在卡内滚动，不跟着 189 个场景跑到页面最下面。
    let height = (ui.available_height() - 2.0).max(420.0);
    scene_card(ui, controller, height);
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
        let count = buffer.chars().count();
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
            let valid = connected && !buffer.trim().is_empty() && count <= limit;
            ui.add_enabled_ui(valid, |ui| {
                send = widgets::primary_button_sized(ui, "发送到屏幕", SEND_BUTTON_WIDTH);
            });
            toggle_solid = widgets::button_sized(ui, "选择屏幕纯色", SOLID_BUTTON_WIDTH);
        });

        ui.add_space(theme::space::S);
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
            solid_row(ui, controller, connected);
        }
        ui.data_mut(|data| data.insert_temp(solid_id, solid_open));

        if send {
            controller.send_custom_text(&buffer, layout, color);
            controller.set_status("已发送自定义文字");
        }
        if !buffer.trim().is_empty() {
            ui.add_space(theme::space::L);
            matrix_preview(ui, &buffer, color);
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
                    controller.set_status("已发送整屏纯色");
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
/// 后台任务状态（场景下载 / TempoHub 导入）：只存在本页 egui memory。
const SCENE_TASKS_ID: &str = "halo-scene-background-tasks";

/// 「读取本机 TempoHub 预览」按钮宽度。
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
/// 预览图文件大小上限：先查 metadata 再读，避免异常大文件整份进内存。
/// 正常预览（≤750×560 的 png）远小于此。
const SCENE_PREVIEW_MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;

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

// ---------------------------------------------------------------------------
// 后台任务：场景下载 + TempoHub 导入
//
// 两件事都慢（网络下载 8 MiB / 189 条逐个读文件算哈希），以前在 egui 帧内同步
// 跑，界面直接冻结，「正在读取…」状态也画不出来。现在照封面 ArtworkLoader 的
// 模式：UI 帧内只投递任务、每帧非阻塞 poll 结果，慢活在后台线程。
//
// 同一时刻只许一个任务（下载与导入互斥）：两者都写同一份缓存目录，并行只会
// 互相踩；重复点击也因此起不了第二个任务。generation 用来丢弃过期结果——
// 理论上互斥后不会有过期结果，但线程启动失败回滚、将来放宽互斥时都靠它兜底。
//
// 取舍：用户切走页面或隐藏到托盘期间，任务在后台继续跑完，结果留在 channel
// 里，等回到本页的下一帧才应用（下发排队 / 状态文案 / 重扫网格）。不做取消：
// 下载与导入都是幂等的落盘动作，中途取消反而要处理半截文件。
// ---------------------------------------------------------------------------

/// 后台任务的种类；下载任务要带够下发所需的 entry 信息。
#[derive(Debug, Clone, PartialEq, Eq)]
enum SceneTaskKind {
    Download {
        category: u8,
        scene: u8,
        file_name: String,
    },
    Import,
}

/// 后台线程回送的结果，带发起时的 generation。
#[derive(Debug, PartialEq, Eq)]
enum SceneTaskOutcome {
    Downloaded {
        generation: u64,
        category: u8,
        scene: u8,
        file_name: String,
        result: Result<PathBuf, String>,
    },
    Imported {
        generation: u64,
        result: Result<String, String>,
    },
}

impl SceneTaskOutcome {
    fn generation(&self) -> u64 {
        match self {
            Self::Downloaded { generation, .. } | Self::Imported { generation, .. } => *generation,
        }
    }
}

struct SceneTaskInner {
    generation: u64,
    pending: Option<(u64, SceneTaskKind)>,
    sender: Sender<SceneTaskOutcome>,
    receiver: Receiver<SceneTaskOutcome>,
}

/// 场景页后台任务状态。`Arc` 共享，整份存进 egui temp data，每帧取出来 poll。
#[derive(Clone)]
struct SceneTasks {
    inner: Arc<Mutex<SceneTaskInner>>,
}

impl Default for SceneTasks {
    fn default() -> Self {
        let (sender, receiver) = unbounded();
        Self {
            inner: Arc::new(Mutex::new(SceneTaskInner {
                generation: 0,
                pending: None,
                sender,
                receiver,
            })),
        }
    }
}

impl SceneTasks {
    /// 正在进行的任务种类；`None` = 空闲。
    fn busy_kind(&self) -> Option<SceneTaskKind> {
        self.inner
            .lock()
            .pending
            .as_ref()
            .map(|(_, kind)| kind.clone())
    }

    /// 登记一个新任务。已有任务在跑时返回 `None`（调用方据此报错，不起新线程）；
    /// 成功返回 `(generation, 结果回送端)`。
    fn begin(&self, kind: SceneTaskKind) -> Option<(u64, Sender<SceneTaskOutcome>)> {
        let mut inner = self.inner.lock();
        if inner.pending.is_some() {
            return None;
        }
        inner.generation = inner.generation.wrapping_add(1);
        let generation = inner.generation;
        inner.pending = Some((generation, kind));
        Some((generation, inner.sender.clone()))
    }

    /// 线程没起起来时回滚登记，免得状态永远卡在「进行中」。
    fn cancel(&self, generation: u64) {
        let mut inner = self.inner.lock();
        if matches!(&inner.pending, Some((pending, _)) if *pending == generation) {
            inner.pending = None;
        }
    }

    /// 非阻塞收结果：只接受当前 pending 任务的 generation，过期结果丢弃；
    /// 接受后清掉 pending。返回本帧要应用的结果（至多一个）。
    fn poll(&self) -> Vec<SceneTaskOutcome> {
        let mut inner = self.inner.lock();
        let mut accepted = Vec::new();
        while let Ok(outcome) = inner.receiver.try_recv() {
            let is_current = matches!(
                &inner.pending,
                Some((generation, _)) if *generation == outcome.generation()
            );
            if is_current {
                inner.pending = None;
                accepted.push(outcome);
            }
            // 过期 generation：用户已发起新任务，旧结果不能覆盖新状态，直接丢。
        }
        accepted
    }
}

/// 「场景下发已排队」状态文案：本地文件与下载完成两条路共用。
fn queued_status(category: u8, scene: u8, file_name: &str) -> String {
    format!(
        "场景下发已排队 {category:02}/{scene:02}：{}",
        scene_display_name(file_name)
    )
}

/// 起后台线程下载场景资源；结果经 `tasks` 的 channel 回到 UI 帧里下发。
fn spawn_scene_download(
    tasks: &SceneTasks,
    cache_dir: PathBuf,
    entry: SceneEntry,
) -> Result<(), String> {
    let kind = SceneTaskKind::Download {
        category: entry.category,
        scene: entry.scene,
        file_name: entry.file_name.clone(),
    };
    let Some((generation, sender)) = tasks.begin(kind) else {
        return Err("已有场景任务正在进行，请等它完成".to_string());
    };
    let spawned = std::thread::Builder::new()
        .name("halo-scene-download".to_string())
        .spawn(move || {
            let result = scene_fetch::ensure_resource(&cache_dir, &entry);
            // 页面已不在（进程退出）时没人收，直接丢。
            let _ = sender.send(SceneTaskOutcome::Downloaded {
                generation,
                category: entry.category,
                scene: entry.scene,
                file_name: entry.file_name.clone(),
                result,
            });
        });
    match spawned {
        Ok(_) => Ok(()),
        Err(err) => {
            tasks.cancel(generation);
            Err(format!("场景下载线程启动失败：{err}"))
        }
    }
}

/// 起后台线程导入 TempoHub 预览/资源；结果经 `tasks` 的 channel 回到 UI 帧。
fn spawn_tempohub_import(
    tasks: &SceneTasks,
    selected: PathBuf,
    cache_dir: PathBuf,
) -> Result<(), String> {
    let Some((generation, sender)) = tasks.begin(SceneTaskKind::Import) else {
        return Err("已有场景任务正在进行，请等它完成".to_string());
    };
    let spawned = std::thread::Builder::new()
        .name("halo-tempohub-import".to_string())
        .spawn(move || {
            let result = import_tempohub(&selected, &cache_dir);
            let _ = sender.send(SceneTaskOutcome::Imported { generation, result });
        });
    match spawned {
        Ok(_) => Ok(()),
        Err(err) => {
            tasks.cancel(generation);
            Err(format!("TempoHub 导入线程启动失败：{err}"))
        }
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

        // 后台任务（下载 / 导入）：每帧先非阻塞收结果再画按钮，按钮的禁用态
        // 与状态文案因此和真实进度一致。切走页面 / 隐藏托盘期间本页不跑帧，
        // 结果留在 channel 里，回到本页的这一帧才应用（见 SceneTasks 上方注释）。
        let tasks_id = egui::Id::new(SCENE_TASKS_ID);
        let tasks: SceneTasks = ui.data(|data| data.get_temp(tasks_id)).unwrap_or_default();
        ui.data_mut(|data| data.insert_temp(tasks_id, tasks.clone()));
        let mut rescan = false;
        for outcome in tasks.poll() {
            match outcome {
                SceneTaskOutcome::Downloaded {
                    category,
                    scene,
                    file_name,
                    result,
                    ..
                } => match result.and_then(|path| controller.apply_scene(category, scene, &path)) {
                    // apply_scene 只是把命令排进设备线程，文案不能写成已下发。
                    Ok(()) => controller.set_status(queued_status(category, scene, &file_name)),
                    Err(message) => controller.set_status(message),
                },
                SceneTaskOutcome::Imported { result, .. } => {
                    match result {
                        Ok(message) => controller.set_status(message),
                        Err(error) => controller.set_status(error),
                    }
                    // 成功失败都重扫：失败也可能已导入一部分，网格要反映现状。
                    rescan = true;
                }
            }
            ui.ctx().request_repaint();
        }
        let busy_kind = tasks.busy_kind();
        let busy = busy_kind.is_some();
        if busy {
            // 进行中保持 10 fps 轮询结果，不靠空闲节拍的 1 s 兜底。
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }

        let description = match previous.as_ref().and_then(|scan| {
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
            None => "还没有读取预览。点「读取本机 TempoHub 预览」选择 TempoHub 的安装或缓存目录。"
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
        let eligible = controller.scene_apply_eligibility(
            has_file || downloadable || preset,
            selected_entry.as_ref().map(|entry| entry.scene),
        );
        let confirm_id = egui::Id::new(SCENE_APPLY_CONFIRM_ID);
        let mut confirming: String = ui
            .data(|data| data.get_temp(confirm_id))
            .unwrap_or_default();
        if !selection.is_empty() && confirming != selection {
            confirming.clear();
        }
        let confirming_this = !selection.is_empty() && confirming == selection;

        let mut import = false;
        let mut clear = false;
        let mut edit_dir = false;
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
                // 后台任务进行中：导入 / 清除 / 下发全部禁用（清除会和导入/下载
                // 抢同一份缓存目录），按钮文案直接显示进行中状态。
                let import_label = if matches!(busy_kind.as_ref(), Some(SceneTaskKind::Import)) {
                    "正在读取…"
                } else {
                    "读取本机 TempoHub 预览"
                };
                let send_label =
                    if matches!(busy_kind.as_ref(), Some(SceneTaskKind::Download { .. })) {
                        "正在下载…"
                    } else {
                        "下发到设备"
                    };
                ui.add_enabled_ui(!busy, |ui| {
                    clear = widgets::button_sized(ui, "清除预览缓存", CLEAR_BUTTON_WIDTH);
                    import = widgets::primary_button_sized(ui, import_label, IMPORT_BUTTON_WIDTH);
                });
                if confirming_this {
                    cancel_click = widgets::button_sized(ui, "取消", CANCEL_BUTTON_WIDTH);
                    ui.add_enabled_ui(!busy, |ui| {
                        confirm_click = widgets::danger_button(ui, "确认写入");
                    });
                } else if eligible.is_ok() {
                    ui.add_enabled_ui(!busy, |ui| {
                        if widgets::primary_button_sized(ui, send_label, SEND_SCENE_BUTTON_WIDTH) {
                            confirming = selection.clone();
                            ui.ctx().request_repaint();
                        }
                    });
                } else {
                    let reason = eligible.err().unwrap_or_default();
                    ui.add_enabled_ui(false, |ui| {
                        widgets::primary_button_sized(ui, send_label, SEND_SCENE_BUTTON_WIDTH);
                    })
                    .response
                    .on_disabled_hover_text(reason);
                }
            });
        });

        if cancel_click {
            confirming.clear();
            ui.ctx().request_repaint();
        }
        if confirm_click {
            if let Some(entry) = selected_entry.as_ref() {
                // 三条路：本地有文件直接下发；没有资源地址的是设备内置画面（发预设号）；
                // 其余按 resource_url 下载一次再下发 —— 与原版 _select_scene 的分支一致。
                // 下载走后台线程（spawn_scene_download），本帧只投递并报「正在下载」，
                // 结果回来时在帧首 poll 处走 apply_scene。
                let local = library.filter(|library| library.has_file(&entry.file_name));
                let result = match (local, preset_for(entry)) {
                    (Some(library), _) => controller
                        .apply_scene(
                            entry.category,
                            entry.scene,
                            &library.file_path(&entry.file_name),
                        )
                        .map(|()| queued_status(entry.category, entry.scene, &entry.file_name)),
                    (None, Some((preset, preset_scene))) => {
                        controller.select_preset(preset, preset_scene);
                        Ok(queued_status(entry.category, entry.scene, &entry.file_name))
                    }
                    (None, None) => spawn_scene_download(&tasks, cache_dir.clone(), entry.clone())
                        .map(|()| "正在下载场景…".to_string()),
                };
                match result {
                    // apply_scene / select_preset 只是把命令排进设备线程，
                    // 设备是否真正生效要等那边的回执，文案不能写成已下发。
                    Ok(message) => controller.set_status(message),
                    Err(message) => controller.set_status(message),
                }
            }
            confirming.clear();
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
                    controller.save_settings();
                    if !controller.status().starts_with("保存设置失败") {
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
                "只读本地目录，不联网：资源放 <目录>/<文件名>，可选 <目录>/previews/<文件名>.png 作预览图。",
            );
        }
        ui.data_mut(|data| data.insert_temp(edit_id, editing));
        ui.data_mut(|data| data.insert_temp(buffer_id, (buffer.clone(), stored_dir.clone())));

        // 导入走后台线程：本帧只弹目录框（原生模态，本来就该在 UI 线程）+ 投递任务，
        // 「正在读取…」下一帧就能画出来；结果回来时在帧首 poll 处报状态并置 rescan。
        // 清除仍在本帧完成（一次 remove_dir_all），但任务进行中按钮已禁用，这里再兜一层。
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
                match spawn_tempohub_import(&tasks, picked, cache_dir.clone()) {
                    Ok(()) => controller.set_status("正在读取 TempoHub 预览…"),
                    Err(message) => controller.set_status(message),
                }
                ui.ctx().request_repaint();
            }
        }
        if clear && !busy {
            match std::fs::remove_dir_all(&cache_dir) {
                Ok(()) => controller.set_status("已清除预览缓存"),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    controller.set_status("预览缓存本来就是空的")
                }
                Err(err) => controller.set_status(format!("清除预览缓存失败：{err}")),
            }
            rescan = true;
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
            if visible.is_empty() {
                widgets::empty_state(
                    ui,
                    "还没有可显示的场景",
                    "点上面的「读取本机 TempoHub 预览」把本机预览读进来",
                );
            } else {
                draw_scene_grid(ui, library, &visible, &mut selection, &mut loader);
            }
        });

    // 选中的文件在新索引里没了就清掉，免得下发时找不到文件。
    if !selection.is_empty() && index.by_file_name(&selection).is_none() {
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
    // 先查大小再读：缓存目录里的文件不可信，超限直接不解码。
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > SCENE_PREVIEW_MAX_FILE_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    // 解码像素也设上限（与封面共用同一组数值），防小文件解出巨图。
    let mut reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .ok()?;
    reader.limits(crate::artwork::decode_limits());
    let decoded = reader.decode().ok()?;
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
    // resource_id 是 0 起的官方场景号，必须落在该分类的官方场景数内；
    // 255 这类保留/越界值（以及索引损坏写出的大值）一律按无资源处理，
    // 不能把非法预设号发给设备。
    if scene >= preset.scene_count() {
        return None;
    }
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
fn matrix_preview(ui: &mut egui::Ui, text: &str, color: TextColor) {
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
    use super::{preset_for, SceneTaskKind, SceneTaskOutcome, SceneTasks};
    use halo_core::protocol::constants::UiPreset;
    use halo_core::scene_index::SceneEntry;
    use std::path::PathBuf;

    fn entry(category: u8, resource_id: u32, url: Option<&str>) -> SceneEntry {
        SceneEntry {
            category,
            scene: 0,
            file_name: "abc.jpg".to_string(),
            sha256: "0".repeat(64),
            preview_url: "https://example.test/p.png".to_string(),
            resource_url: url.map(str::to_string),
            resource_sha256: None,
            resource_id,
        }
    }

    #[test]
    fn preset_for_accepts_ids_inside_scene_count() {
        // 时钟 11 个场景（0..=10），频谱 4 个（0..=3）。
        assert_eq!(preset_for(&entry(0, 10, None)), Some((UiPreset::Clock, 10)));
        assert_eq!(
            preset_for(&entry(8, 3, None)),
            Some((UiPreset::Spectrum, 3))
        );
    }

    #[test]
    fn preset_for_rejects_out_of_range_ids() {
        assert_eq!(preset_for(&entry(0, 11, None)), None, "等于场景数即越界");
        assert_eq!(preset_for(&entry(8, 4, None)), None);
        assert_eq!(preset_for(&entry(0, 255, None)), None, "255 是保留值");
        assert_eq!(preset_for(&entry(0, 256, None)), None);
        assert_eq!(preset_for(&entry(9, 0, None)), None, "未知分类");
    }

    #[test]
    fn preset_for_ignores_downloadable_entries() {
        assert_eq!(
            preset_for(&entry(0, 0, Some("https://example.test/a.bin"))),
            None,
            "有 resource_url 的走下载/文件路径，不走内置预设"
        );
    }

    fn download_kind() -> SceneTaskKind {
        SceneTaskKind::Download {
            category: 1,
            scene: 2,
            file_name: "abc.jpg".to_string(),
        }
    }

    #[test]
    fn scene_tasks_reject_second_task_while_busy() {
        let tasks = SceneTasks::default();
        assert_eq!(tasks.busy_kind(), None);
        let (generation, _sender) = tasks.begin(download_kind()).expect("第一个任务应登记成功");
        assert_eq!(tasks.busy_kind(), Some(download_kind()));
        // 下载与导入互斥：重复点击起不了第二个任务。
        assert!(tasks.begin(SceneTaskKind::Import).is_none());
        assert!(tasks.begin(download_kind()).is_none());
        // 线程启动失败回滚后可以再登记，generation 递增。
        tasks.cancel(generation);
        assert_eq!(tasks.busy_kind(), None);
        let (next, _sender) = tasks.begin(SceneTaskKind::Import).expect("回滚后应能登记");
        assert!(next > generation);
    }

    #[test]
    fn scene_tasks_poll_accepts_only_current_generation() {
        let tasks = SceneTasks::default();
        let (generation, sender) = tasks.begin(download_kind()).expect("登记成功");
        // 过期 generation 的结果被丢弃，且不影响进行中的任务。
        sender
            .send(SceneTaskOutcome::Imported {
                generation: generation + 99,
                result: Ok("旧结果".to_string()),
            })
            .unwrap();
        assert!(tasks.poll().is_empty());
        assert_eq!(tasks.busy_kind(), Some(download_kind()));
        // 当前 generation 的结果被接受并清掉 pending。
        sender
            .send(SceneTaskOutcome::Downloaded {
                generation,
                category: 1,
                scene: 2,
                file_name: "abc.jpg".to_string(),
                result: Ok(PathBuf::from("abc.jpg.bin")),
            })
            .unwrap();
        let accepted = tasks.poll();
        assert_eq!(accepted.len(), 1);
        assert_eq!(tasks.busy_kind(), None);
        // 结果只应用一次，重复 poll 不再吐出来。
        assert!(tasks.poll().is_empty());
    }
}
