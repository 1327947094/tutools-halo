# F11 — 屏幕页场景网格

- 状态：完成（`cargo test -p halo-app --offline` 48 passed；clippy 对本步改动的文件零告警；GUI 目视未做，见 §7）
- 影响范围：`crates/halo-app/src/ui/pages/screen.rs`（场景卡重写 + 网格 / 预览 / 选中）、
  `crates/halo-app/src/ui/pages/scene_library.rs`（F13 的目录扫描）
- 不做：CM_ED03 真机下发（F12）、任何设备写入、截图脚本

## 1. 卡片结构（自上而下，全部 top_down）

1. 头部：`card_header("场景", 状态胶囊)`；胶囊 = 未配置目录 / 无本地资源 / 部分资源 /
   资源就绪 / 索引不可用，按缺文件数映射 Offline / Offline / Accent / Online / Danger。
2. 资源目录行：`资源目录 [TextEdit] [保存] [重新扫描]`。保存写
   `appearance.scene_preview_directory` 并 `save_settings()`，成功后状态栏
   「场景目录已保存：…」；失败时保留 `save_settings` 写的「保存设置失败：…」。
3. 说明行：「只允许本地导入，不联网：资源文件放 <目录>/<文件名>，可选
   <目录>/previews/<文件名>.png 作为本地预览图。」
4. 未配置 → `empty_state("还没有配置场景资源目录")`；加载失败 → `empty_state` +
   `inline_error(错误原文)`。
5. 索引统计：索引文件名 · N 个场景 / M 个分类 · 固件 · 产品；本地资源 x/y · 本地预览 x/y；
   目录路径（单行截断，hover 看全文）；缺文件数与 ≤3 条示例。
6. 搜索：单行 TextEdit，按 `file_name` 子串过滤（大小写不敏感）。
7. 分类筛选：「全部 189」+ 9 个分类（`SceneIndex::categories()` 的升序 + 索引内计数，
   如「梗图 57」）。用 `choice_button` 而不是 `segmented`：10 个选项在 740 宽内
   必然溢出，`segmented` 一次 allocate 总宽会横向撑破卡片。
8. 网格：默认 3 列（放不下退 2 列、再退 1 列），每格最小 148 宽、固定 92 高，
   列宽用 `available_width()` 现算后向下取整。
9. 底部：「已选择 189 个中的第 k 个 · 下发功能在 F12 接入」；没选时
   「尚未选择场景 · 下发功能在 F12 接入」。

## 2. 单元格（148×92 起）

- 缩略图 76×76（圆角 8），右侧文字列。
- 名字 = `file_name` 去扩展名，最多 12 字符加省略号（索引里是 32 位十六进制，直接画会溢出）。
- 第二行 mono `06/57`（category/scene）。
- 有本地预览图 → cover 方式铺满缩略图；没有 → 占位块，mono 小字 `cat 06` /
  `scn 57` / `#042`（编号 = 网格序号，方便对照）。
- 缺资源文件 → 文字列底部 `Chip::Danger`「缺文件」；资源在位但没有（可解码的）
  预览图 → 绿色小字「本地已就位」。
- 选中 → 琥珀 2px 边框（`theme::FOCUS_WIDTH`）+ 缩略图右上角琥珀圆点打勾；
  hover → 底色插值 + 边框变亮。
- 整格 `allocate_exact_size(cell, Sense::click())`；hover 提示完整 `file_name`
  与 category/scene。

## 3. 布局宽度（无横向溢出）

窗口 → 中央区（减侧栏 196、页边距 2×28）→ 场景卡内容区（减 panel 内边距 2×24）：

| 窗口宽 | 卡片内容宽 | 列数 | 列宽（floor） | 行宽 | 备注 |
| --- | --- | --- | --- | --- | --- |
| 1040（`MIN_WINDOW_WIDTH`） | 740 | 3 | 241 | 739 | 文字列 139，够放「缺文件」 |
| 1100 | 800 | 3 | 261 | 799 | |
| 1280 | 980 | 3 | 321 | 979 | |
| 1440 | 1140 | 3 | 374 | 1138 | |

- 列宽 = `floor((内容宽 - 间距×(列数-1)) / 列数)`，行宽恒 ≤ 内容宽；间距取
  `ui.spacing().item_spacing.x`（8）。
- 列数按「每格至少 148 宽」判定：3 列放不下退 2 列，再不行退 1 列（1 列时占满宽）。
- 资源目录行给两个按钮预留 166px（「保存」≈50 +「重新扫描」≈76 + 间距），输入框吃剩余
  宽度且不窄于 120；在 740 宽的卡片里仍余约 40px。
- 整页只有 `ui/mod.rs` CentralPanel 里那一层 ScrollArea，本页不再套第二层滚动，
  也没有横向滚动：溢出会被裁切，所以列宽必须取整（上面的表就是按这个规则算的）。

## 4. 状态放哪（不落设置、不下发）

| egui memory 键 | 内容 |
| --- | --- |
| `halo-scene-directory-buffer` | 输入框里正在编辑的文本（保存前不写设置） |
| `halo-scene-scan` | 上次扫描的目录 + `SceneLibrary` 或错误（目录不变就不重读索引） |
| `halo-scene-selection` | 选中的 `file_name`（空串 = 没选） |
| `halo-scene-search` | 搜索词 |
| `halo-scene-category` | 分类筛选（u8，缺省 = 全部） |

全部走 `ui.data_mut`（egui memory），切页即丢。本页对 `controller` 的写操作只有
`settings_mut` + `save_settings`（保存目录）和 `set_status`；
**没有任何 device / worker 写入**。

## 5. 本地预览图（TextureHandle 缓存）

- 只在 `<dir>/previews/<file_name>.png` 存在时读盘；`image::load_from_memory`
  解码（workspace 已启用 jpeg/png），等比缩到 160px 内再进 GPU。
- 缓存键 =（路径, 文件大小, mtime），值 `Option<TextureHandle>`；`None` 表示解码失败，
  也缓存，坏图不会每帧重试。
- 每帧最多解码 4 张，首帧不会为 189 张图卡住；视口外的卡片只占位，不画也不解码。

## 6. 红线

- `preview_url` / `resource_url` 是联网地址：本页从不读取、不下载。
- 没有真实资源文件时卡片显示「缺文件」，但不会向真机写任何东西（下发在 F12）。
- 选中结果只用于界面提示，没有调用任何设备写入方法。

## 7. 未验证

- GUI 目视（1100 / 1280 / 1440 三档截图）：共享工作树当时编译失败（并行改动
  `main.rs` / `controller.rs` 与 `halo-win` 的接口没对齐），窗口起不来；
  §3 的宽度结论来自上面的算术与 egui 的分配规则，合并后应补一次目视。
- 真实资源包：没有资源包，present 分支只在 F13 单测里用假文件验证。
- 非 32 位十六进制的 `file_name`（异常索引）没专门画过：显示逻辑只依赖字符串。
