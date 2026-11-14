# F06 设置页补全（`crates/halo-app/src/ui/pages/settings.rs`）

范围：只改 `crates/halo-app/src/ui/pages/settings.rs`；新增本文档。未改其他代码文件、台账、`Cargo.toml`、截图脚本。

## 1. 改动清单

基线 HEAD `a56ebe1`，四组设置页（启动 / 外观 / 歌词与设备 / 诊断）已存在，本次为增量补全。

### 启动组
- 新增「启动时最小化」switch → `settings.minimize_on_start`。
  - 仓库 schema 中该字段在 `AppSettings` 根上（`crates/halo-core/src/config.rs:240`，与 `start_with_windows` 同组），**不在** `settings.window` 下；任务书写的是 `settings.window.minimize_on_start`，以仓库 schema 为准，此处按根字段实现。
- 新增「关闭时收起到托盘」switch → `settings.window.close_to_tray`，行内说明「托盘由 F03 提供；托盘不可用时窗口直接关闭」。
- 保留开机自启、自动连接、重连间隔三行不动。

### 外观组
- 在「当前字体」后新增「字体族名」行：显示 `settings.window.custom_font_file` 的文件名主干 + 族名后缀。
  - `halo_win::fonts` 目前只有 `register_private(&Path) -> bool`，没有 `family_name`，因此 `font_family_label()` 回退为文件名主干 + `（族名解析待 F04）`；未调用不存在的 API。
  - 未设置自定义字体时右侧显示 muted「未设置自定义字体，当前用系统字体」。
- 新增「字体缩放」行：只读展示 `font_scale_percent`，说明「本轮不应用（会改变三档验收的逻辑尺寸）」。

### 诊断组（新增）
- 「连接状态」行：`controller.device()` 的 `connected / status_text / firmware / last_error`；右侧 `status_chip`（Online/Offline，文字为 `status_text`）+「刷新状态」small_button → `controller.refresh_device()` 并写 status。不自动重连、不改设置。
- 「日志文件」行：`<data_dir>/logs/halo.log`（与 `main.rs` 固定路径一致，打开前补建目录）+「打开日志目录」→ `Command::new("explorer").arg(dir)`；失败写 status，不 panic。
- 「诊断摘要」行：「复制诊断摘要」→ `diagnostics_summary()` 生成 6 行文本（版本、数据目录、配置文件、设备状态、最近错误、日志路径）→ `ctx.copy_text` + status「已复制诊断摘要」。
- 「卸载」行：
  - 仅当 `halo_services::distribution::load(<exe>/assets)` 的 `in_app_uninstall = true`（或 `show_uninstall()` 为真）**且**找到卸载程序时显示 danger 按钮「卸载 Tutools-Halo」，点击 `Command` 启动 `unins*.exe`。
  - 查找顺序：`<data_dir>/../uninstall.exe` → `<exe 目录>/unins*.exe`（不区分大小写，排序取第一个）。
  - 否则只显示 muted「未检测到安装器，开发构建不提供卸载」（不占控件宽度）。
  - 结果按 5 秒 TTL 缓存在 egui temp 内存，避免每帧遍历目录。
- 版本行保留；「恢复默认设置」保留（行内二次确认），说明与成功文案改为「窗口尺寸与窗口行为下次启动生效」——`*settings_mut() = AppSettings::default()` 已同时复原 `close_to_tray`（默认 true）与 `minimize_on_start`（默认 false），无需额外代码。

### 布局与规范
- 所有新增行复用现有 `row()`：44px 行高、右侧控件对齐、hover/focus 由 `widgets` 统一提供。
- 长文本沿用 `Line::Muted` / `Line::Mono` 的 `truncate()` + `on_hover_text`，不引入渐变/玻璃拟态/额外字体。
- 文本列有固定宽度（如连接状态 240、日志 200、摘要 180），控件列按内容分配，窄宽下先截断文本列，不产生横向溢出。

## 2. 验收自测

### cargo test（当前 workspace）
```
test result: ok. 48 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.63s
```
其中 settings 单测 6 条（`cargo test -p halo-app --offline settings::`）：6 passed / 0 failed / 42 filtered。
- `diagnostics_summary_lists_every_fact`、`diagnostics_summary_keeps_firmware_and_last_error`：摘要 6 行、固件/错误未知时回退文案。
- `font_family_label_falls_back_to_file_stem`：空路径 → 系统字体；`C:/Windows/Fonts/MyFont-Bold.otf` → `MyFont-Bold（族名解析待 F04）`。
- `uninstaller_names_are_recognised`：`unins000.exe` / `UNINSTALL.EXE` 命中；`halo.exe` / `unins000.exe.bak` 不命中。
- `find_uninstaller_ignores_plain_build_dirs`：临时目录只有 `halo.exe` → `None`。
- `find_uninstaller_picks_unins_exe_beside_exe`：放入 `unins000.exe` → `Some`。

### cargo clippy
当前唯一失败点不在本文件：
```
error: use of `or_insert_with` to construct default value
   --> crates\halo-app\src\ui\mod.rs:237:29
error: could not compile `halo-app` (bin "halo") due to 1 previous error
error: could not compile `halo-app` (bin "halo" test) due to 1 previous error
```
临时只放行别人那一处（`-D warnings -A clippy::unwrap_or_default`）重跑：
```
    Checking halo-app v0.1.0 (D:\workProject\my_Halo\new app\tutools-halo\crates\halo-app)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 2.79s
```
即除 `ui/mod.rs:237` 外整个 `halo-app`（含本文件与全部测试目标）在 `-D warnings` 下干净；`grep "settings.rs"` 在完整 clippy 输出中 0 命中 → 本文件无 clippy 发现。期间还出现过别人的 `halo-win/src/tray.rs`（`field_reassign_with_default`、`unnecessary_cast`）与 `halo-app/src/artwork.rs`（`dead_code`）失败，均非本文件。

### 无安装器时卸载入口隐藏的证据
环境：`APPDATA=C:\Users\raozehui\AppData\Roaming`，`LOCALAPPDATA=C:\Users\raozehui\AppData\Local`。
- `target/debug/unins*.exe`、`target/debug/uninstall.exe`：不存在。
- `%LOCALAPPDATA%\uninstall.exe`、`%LOCALAPPDATA%\Tutools-Halo\uninstall.exe`：不存在。
- `%APPDATA%\uninstall.exe`、`%APPDATA%\Tutools-Halo\uninstall.exe`：不存在。
- `crates/halo-app/assets/distribution.json`：`"in_app_uninstall": true`（分发配置这一侧允许卸载）。
→ 隐藏完全由「找不到卸载程序」触发，而不是开关关闭；与 `detected_uninstaller()` 的判定一致，`find_uninstaller` 单测覆盖了「只有 halo.exe 的构建目录 → None」。

### 冒烟
`cargo build -p halo-app --offline` 后运行
`halo.exe --page settings --data-dir=<临时目录>`，6 秒后进程仍存活（样板页含新增诊断行不 panic），stderr 为空，只创建了 `logs/`；临时数据目录已删除。

## 3. 未验证项
- 视觉三档截图（1220/1100/980 宽）未在本轮重拍，由父代理统一取证；1100 宽横向溢出只做了布局预算与截断逻辑检查，没有像素级验证。
- 真实安装环境下的「卸载」按钮出现与点击启动未演练（本机无安装器，只验证了隐藏分支与查找纯函数）。
- 「刷新状态」只验证了编译期 API 与 status 文案，未接真实硬件验证回读值。
- 托盘行为（F03）不在本页验证范围；本页只写 `close_to_tray` 开关。

## 4. 建议 commit message
```
feat(app): 补全设置页窗口行为、字体信息与诊断组

- 启动组新增「启动时最小化」(minimize_on_start) 与「关闭时收起到托盘」(window.close_to_tray)
- 外观组新增字体族名回退显示与字体缩放只读说明
- 诊断组新增连接状态/刷新、打开日志目录、复制诊断摘要，以及按卸载程序存在性显示的卸载入口
- 恢复默认设置的确认文案说明窗口行为下次启动生效
- 新增 6 条纯函数单测覆盖摘要生成、族名回退与卸载器识别/查找
```
