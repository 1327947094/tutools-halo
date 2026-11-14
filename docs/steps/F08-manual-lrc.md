# F08 — 手选 LRC + 歌词目录管理

- 状态：**代码完成；9 条新单测通过（halo-app 共 57 passed / 0 failed）、clippy 干净；真实 GUI 点击未自动化**（见 §9）
- 影响范围：新增 `crates/halo-app/src/lrc_picker.rs`（222 行，含 8 条单测）；改 `crates/halo-app/src/controller.rs`、`crates/halo-app/src/player_worker.rs`、`crates/halo-app/src/ui/pages/lyrics.rs`；`crates/halo-app/src/main.rs` 只加一行 `mod lrc_picker;`；`crates/halo-app/Cargo.toml` 给已有 `windows` 0.58 加 1 个特性
- 依赖：**没有引入新 crate**（rfd 不可用）。`windows` 0.58 增加 `Win32_UI_Controls_Dialogs` 特性，理由见 §4.1
- 未触碰：halo-core / halo-device / halo-players / halo-win / halo-services，以及设置、屏幕、概览、音效、灯光、日志页面

## 1. 优先级语义（沿用 halo-core 的既有说法）

`crates/halo-core/src/lyrics/pipeline.rs:10` 的原版注释：

> 手选 LRC > 本地目录匹配 > 播放器内嵌 LRC > 空文档

- 手动文档非空时，`LyricPipeline::update` 的最后一段（`pipeline.rs:224-231`）无条件覆盖文档；目录匹配（`pipeline.rs:193-199`）与内嵌（`pipeline.rs:213-222`）两段都带 `manual.is_none()` 守卫。
- 「恢复自动匹配」只清 manual，目录 / 内嵌两条自动来源原样保留，下一次 tick 重新采信。
- 手动文档**跨换曲保持**：流水线只在 `set_manual_document(None, None)` 时清它（与原版一致：手选一份 LRC 后一直是它，直到点「恢复自动匹配」）。

| 当前状态 | 右栏状态行 | 「恢复自动匹配」 |
| --- | --- | --- |
| 有手选文件 | 文件名（hover 显示完整路径） | 可点 |
| 自动 | 自动匹配（本地目录 / 播放器内嵌） | disabled |

## 2. 数据流

### 2.1 选文件

```
「选择本地 LRC」（primary）
  → lrc_picker::open_lrc_dialog()          // GetOpenFileNameW，主线程模态
      None（取消 / 失败 / 非 Windows）      → 什么都不做，无副作用
      Some(path)
  → HaloController::load_manual_lrc(path)
      lrc_picker::load_document(&path)      // fs::read → decode_text → parse_lrc → 空判定
        Err(整句中文)                      → manual_lrc_error + 状态栏；不动上一份 manual
        Ok(document)
      player.set_manual_lrc(Some(path), Some(document))
          → PlayerCommand::SetManualLrc
          → PlayerWorker::apply → pipeline.set_manual_document(Some(path), Some(document))
      父目录并入 settings.lyrics.lrc_directories（去重、保留顺序、追加尾部）
      apply_lyric_directories()             // PlayerCommand::SetDirectories，不重建 worker
      save_settings()
  下一次 tick：pipeline.update 的 manual 分支把文档写进 PlayerView.document
```

### 2.2 恢复自动匹配

```
clear_manual_lrc()
  → player.set_manual_lrc(None, None)
  → pipeline.set_manual_document(None, None) + reset_track_memory()
  → 下一次 tick 重走「换歌」：目录匹配 → 内嵌（manual 为空）
  不写设置、不清目录
```

清 manual 之后必须 `reset_track_memory()`（`pipeline.rs:162`）：否则旧的手动文档还挂在
`pipeline.document` 上，目录 / 内嵌要等到下次换曲才回来。它只清 `document` /
`last_track_key` / `last_lrc_text` 与播放时钟，**不重建线程** —— 重建会丢适配器、封面与配置。

## 3. 手选路径不落盘（原版语义）

- 原版不持久化手动文件路径，重启后靠「父目录已在歌词目录里」自动匹配到同一份文件。
- 因此 `manual_lrc_path` 只活在 `HaloController` 内存里（`controller.rs:63-68`），
  `settings.json` 里没有这个字段；重启后状态行显示「自动匹配」。
- 选中时会把父目录追加进 `settings.lyrics.lrc_directories` 并 `save_settings()`，这就是
  原版「重启后还能自动匹配到」的落点。设置里没有目录数量上限，所以此处也不截断
  （去重、保留已有顺序、新目录追加到尾部）。

## 4. 对话框实现（`lrc_picker::open_lrc_dialog`）

### 4.1 特性选择（与任务给的候选不同，需要说明）

任务给的候选是 `Win32_UI_Shell` / `Win32_System_Com` / `Win32_UI_WindowsAndMessaging`。
逐个核对了 vendored 源码（`windows-0.58.0/src/Windows/Win32/UI/`）：

- `GetOpenFileNameW`、`OPENFILENAMEW`、`OFN_*` 在 **`Win32::UI::Controls::Dialogs`**
  （`UI/Controls/Dialogs/mod.rs:60` / `:1423` / `:353`），不在 `UI::Shell`；
- 该模块的 Cargo 特性是 `Win32_UI_Controls_Dialogs = ["Win32_UI_Controls"]`
  （`windows-0.58.0/Cargo.toml:713`）。

所以实际只加了 `Win32_UI_Controls_Dialogs` 这一个特性（自动带入 `Win32_UI_Controls`）；
`Win32_UI_Shell`、`Win32_System_Com`、`Win32_UI_WindowsAndMessaging` 都**不需要**，未添加。
没有引入任何新 crate，也没有手写 `extern "system"`。

### 4.2 调用参数

| 项 | 值 |
| --- | --- |
| API | comdlg32 的 `GetOpenFileNameW`（`windows::Win32::UI::Controls::Dialogs`） |
| 结构体 | `OPENFILENAMEW`，`lStructSize = size_of::<OPENFILENAMEW>()`，其余 `..Default::default()` |
| 过滤器 | `filter_string()` = `"歌词文件 (*.lrc)\0*.lrc\0\0"`（Win32 的 描述\0模式\0 对 + 结尾 \0） |
| 标志 | `OFN_FILEMUSTEXIST \| OFN_PATHMUSTEXIST \| OFN_NOCHANGEDIR`（不加 `OFN_EXPLORER`，Vista+ 一律新式对话框） |
| 默认扩展名 | `lpstrDefExt = "lrc"` |
| 标题 | `lpstrTitle = "选择本地 LRC"` |
| 文件名缓冲 | 1024 个 UTF-16 码元（`nMaxFile`），超长由系统失败并按取消处理 |
| 所有者窗口 | `HWND::default()`（NULL）。eframe 的 HWND 没在本层暴露；`GetOpenFileNameW` 仍然阻塞本线程，返回前不出帧，只是不做 owner 级层叠 |
| 返回值 | `BOOL`：FALSE 一律当「没选」，不查 `CommDlgExtendedError`、不弹二次提示、不改任何状态 |
| 非 Windows | `#[cfg(not(windows))]` 版本直接 `None` |

### 4.3 为什么放在 UI 线程

`GetOpenFileNameW` 是阻塞模态对话框。放在 `egui::update` 的同一线程（eframe 主线程）里调用，
行为等价「打开期间整个窗口不响应」，不需要跨线程传 HWND、也不会出现两个线程同时摸 Win32 UI。

## 5. UI 接入（`ui/pages/lyrics.rs`）

右栏「显示设置」卡片，在「歌词目录」列表之后新增一块（`lyrics.rs:264-294`）：

- `widgets::section_label(ui, "手动歌词")`（`lyrics.rs:266`）
- `widgets::primary_button(ui, "选择本地 LRC")`（`lyrics.rs:269`）：点击后弹对话框；
  选中就 `controller.load_manual_lrc(path)`，失败文案已由 controller 落进
  `manual_lrc_error`，界面这一侧不重复弹窗。
- `widgets::button(ui, "恢复自动匹配")`（`lyrics.rs:276`）包在 `ui.add_enabled_ui(...)` 里，
  manual 为空时 disabled（`widgets::sized_button` 读 `ui.is_enabled()`，禁用态是现有的灰字样式）。
- 状态行（`lyrics.rs:282-290`）：`lrc_picker::manual_status(controller.manual_lrc_path())`，
  手选时是文件名、自动时是「自动匹配（本地目录 / 播放器内嵌）」；手选时 `on_hover_text` 挂完整路径。
- 错误（`lyrics.rs:291-294`）：`widgets::inline_error(ui, message)`，与播放器错误同款样式。

## 6. controller API（`controller.rs`）

| 项 | 位置 | 说明 |
| --- | --- | --- |
| `manual_lrc_path: Option<PathBuf>` / `manual_lrc_error: Option<String>` | `controller.rs:63-68` | 只服务界面；不序列化 |
| `pub fn manual_lrc_path(&self) -> Option<&Path>` | `controller.rs:276` | 状态行用 |
| `pub fn manual_lrc_error(&self) -> Option<&str>` | `controller.rs:281` | inline_error 用 |
| `pub fn load_manual_lrc(&mut self, path: PathBuf) -> Result<(), String>` | `controller.rs:293` | 读/解析/下发/目录/落盘；失败不动旧 manual |
| `pub fn clear_manual_lrc(&mut self)` | `controller.rs:332` | 只清内存态，不写设置 |
| `fn push_manual_directory(&mut Vec<String>, &Path) -> bool` | `controller.rs:627` | 大小写 / 斜杠 / 尾分隔符不敏感去重，保留顺序 |

`player_worker.rs`：

| 项 | 位置 |
| --- | --- |
| `PlayerCommand::SetManualLrc { path: Option<PathBuf>, document: Option<LrcDocument> }` | `player_worker.rs:110` |
| `PlayerClient::set_manual_lrc(path, document)` | `player_worker.rs:215` |
| `PlayerWorker::apply` 的 `SetManualLrc` 分支（清空时补 `reset_track_memory()`） | `player_worker.rs:318` |

## 7. 单测（9 条）

| # | 名称 | 覆盖 |
| --- | --- | --- |
| 1 | `lrc_picker::tests::filter_string_offers_lrc_only` | 过滤器串含 `*.lrc`，且等于 描述\0模式\0\0 |
| 2 | `lrc_picker::tests::valid_lrc_decodes_to_timed_lines` | `decode_text` + `parse_lrc` 得到 3 行时间轴与毫秒值 |
| 3 | `lrc_picker::tests::gb18030_lrc_is_decoded_before_parsing` | GBK 字节（`C4 E3 BA C3` = 你好）先解码再解析，行文本正确 |
| 4 | `lrc_picker::tests::plain_text_file_is_rejected_with_reason` | 非 LRC 文本文件 → 错误含「没有时间轴行」 |
| 5 | `lrc_picker::tests::empty_or_metadata_only_document_is_rejected` | 空字节 / 只有 `[ti:]` `[ar:]` → 同一条错误 |
| 6 | `lrc_picker::tests::missing_file_is_rejected_with_reason` | 文件不存在 → 错误含「读不了这个歌词文件」，不 panic |
| 7 | `lrc_picker::tests::load_document_reads_a_real_file` | 真写一份 LRC 到 target/ 下再读，2 行 |
| 8 | `lrc_picker::tests::manual_status_shows_file_name_or_auto` | 标签纯函数：文件名 vs 自动文案 vs 无文件名退化 |
| 9 | `controller::tests::manual_directory_is_deduplicated_and_order_kept` | 目录去重（大小写/斜杠/尾分隔符）、保留顺序、重复选择不撑长 |

测试临时目录一律建在 `<repo>/target/f08-manual-lrc-test-tmp/` 下（本机 %TEMP% 拒绝访问，
沿用 `ui/pages/settings.rs` 的 `temp_dir` 做法），用完 `remove_dir_all`。单测不弹对话框、
不写设置文件、不联网。

## 8. 证据

真实工作区，HEAD `e7e5e0c` + 本任务改动：

```
cargo test -p halo-app --offline
test result: ok. 57 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.62s

cargo clippy -p halo-app --all-targets --offline -- -D warnings
    Finished dev profile [unoptimized + debuginfo] target(s) in 1.08s
```

两条命令退出码均为 0。本任务之前 halo-app 的基线是 48 条（F07 文档记载），本次新增 9 条，
57 = 48 + 9。

## 9. 未验证

1. **真实 GUI 点击未自动化**：没有启动常驻 GUI，也没有用 UI Automation 点「选择本地 LRC」。
   `open_lrc_dialog` 的 Win32 调用只经过编译与 `cargo test`（测试不弹框），
   对话框的真实外观、过滤器生效、取消路径没有现场截图。
2. **owner 级模态**：传 `HWND::default()`，对话框不随主窗口层叠；在小屏幕上被主窗口
   盖住的可能性未实测（正常桌面上 comdlg32 会自己提到前台）。
3. **超长路径**：1024 码元的 `nMaxFile` 对常规歌词文件足够；超过时按「取消」处理，
   没有用真机构造过长路径验证。
4. **真机歌词下发**：没有在连接音响的情况下点手选，未观察 INK 屏上的实际换行 / 高亮。
5. **重启语义**：靠「父目录已进歌词目录」自动匹配由既有 pipeline 保证，本次没有跑
   「重启后是否真的自动匹配到同一份文件」的端到端。

## 10. 遗留

1. **不持久化 manual**：与原版一致。若以后要「重启后仍手选同一份」，需要给 settings 加字段
   并在启动时预加载（会改变优先级语义，须先改 spec）。
2. **失败提示只有一条**：`manual_lrc_error` 是单值，连续选错多个文件只看到最后一条；
   成功或「恢复自动匹配」后清空。
3. **对话框无 owner 窗口**：要在 eframe 里拿到 HWND 需要给 `CreationContext` 找
   `raw_window_handle`，本轮不值得。
4. **目录列表没有数量上限**：设置页与手选都只追加，与原版一致；如果以后要限制，
   应在 `push_manual_directory` 与设置页同时加。

## 11. 耗时

约 25 分钟（2026-11-15 06:24–06:47 CST）：勘察与 windows 0.58 对话框 API 核对 ~10 min
（`GetOpenFileNameW` 在 `Controls::Dialogs` 而不是 `UI::Shell`，逐个核对 vendored 源码）、
实现 ~7 min、两条命令验证 ~4 min、文档 ~4 min。
