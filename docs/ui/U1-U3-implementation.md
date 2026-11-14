# U1–U3 实施记录：Night Console 外壳与七页

> 对应任务书：docs/RUN_PLAN.md §2（U1/U2/U3）；设计源：docs/ui/DESIGN_DIRECTION.md。
> 提交：c235c15（UI 主体）、a99f917（B1 + 窗口下限 1040×680）、a56ebe1（歌词通道分流）。

## 1. 设计系统（crates/halo-app/src/ui/theme.rs）

### 1.1 颜色

| token | 值 | 用途 |
|---|---|---|
| ink | #07090D | 窗口与页面底 |
| surface | #0E1218 | 卡片 |
| raised | #151B24 | 控件/输入框 |
| raised-hover | #1B232E | hover 底 |
| hairline / strong | #232B36 / #35404E | 1px 线、hover 线 |
| text / soft | #EDF2F8 / #A9B4C3 | 正文 / 说明 |
| muted | #737E8B | 时间戳、版本（设计稿 #6B7686 对 ink 仅 4.33:1，为过 4.5:1 微调） |
| accent / hover | #F2A33C / #FFB85E | 唯一行动色、当前页、焦点环 |
| signal | #5AD1E6 | 实时值、进度 |
| danger / success | #E2606E / #43CE97 | 错误 / 在线 |
| LED 光谱 | #26E7E1 / #34A9FF / #765CF7 / #E444D2 | 灯光条，唯一彩色元素 |

无投影（`Shadow::NONE`）、无紫蓝渐变、无玻璃拟态。正文对 ink 对比度由单测
`ui::theme::tests::contrast_tokens_stay_in_night_console_range` 守住 ≥4.5:1。

### 1.2 尺寸与字号

- 窗口：默认 1280×820，最小 1040×680（a99f917；设计方向原写 1040×680，与 1100 验收不冲突）。
- 标题栏 56、侧栏 196、内容边距 28、卡片圆角 16、控件圆角 10、导航行高 44。
- 间距只有 4/8/12/16/24/32，`spacing_scale_is_4px_based` 单测。
- 展示字 34/26/22/20、标题 18、正文 14、说明 12、数字用 Consolas（`number()`）。
- 字体族 `halo-display`：默认微软雅黑 UI，可在设置页换私有字体（F04/F06 接线）。

## 2. 组件库（crates/halo-app/src/ui/widgets.rs）

| 组件 | 行为要点 |
|---|---|
| panel / card_header | 卡片内部强制 top_down（B3 根因修复），标题 + 右侧 chip |
| chip | Online/Offline/Accent/Danger 四态胶囊，点色块 + 文案 |
| button 系列 | 32/36 高，hover 120ms，2px accent 焦点环，disabled 降对比度 |
| segmented | 2–3 段切换，选中段 raised + accent 文字 |
| slider | 轨道 + 圆点，键盘左右可调，值尾随显示 |
| checkbox | 整行 28px 可点，16px 方块与 label 同一条中心线（B4 修复） |
| switch | 36×20 胶囊，开为 accent，动效 120ms |
| led_strip | 30 段光谱，在线且播放时 1.2s 呼吸，离线全灭 |
| media_progress | 可点/拖的进度条，返回 seek 目标 |
| title_bar | 56px，右侧三按钮；按钮矩形由 `window_button_rects()` 绝对坐标算出（B2 修复） |
| sidebar | 7 项、01–07 序号、当前项左 2px 琥珀条、底部连接状态与版本 |

B2/B3/B4 的三条回归单测：`window_buttons_sit_inside_the_title_bar`、
`panel_content_stacks_vertically`、`checkbox_box_and_label_share_one_row`。

## 3. 七页

1. **概览**：7/12 播放器卡（132 封面位、曲名/歌手/专辑、等宽时间 + 进度、三按钮）
   + 5/12 设备卡（状态 chip、LED、音量、音效、固件、设备下拉、连接/扫描/刷新、同步开关）
   + 通栏歌词卡（当前行 20px、下一行、屏幕回执）。
2. **音效与音量**：左音量卡（56px 数字、滑杆 0–16、四档快选），右音效三选一磁贴，底部设备信息。
3. **歌词**：左时间轴（26px 行高、当前行 raised + 左 2px 琥珀条、只在行号变化时 scroll_to_me）
   + 右显示设置（来源、7 布局、7 颜色、±10s 滑杆与 −500/+500、同步、目录）。
4. **屏幕**：自定义文字（16/32 字符计数、7 布局、7 颜色、32×8 点阵预览）+ 纯色 + 场景空态。
5. **灯光**：3×2 效果网格、10 档亮度、速度滑杆、4 色、开关、恢复默认、能力矩阵与不可用原因。
6. **设置与诊断**：启动/外观/歌词与设备/诊断四组 44px 行，右侧控件对齐，行内二次确认危险操作。
7. **运行日志**：搜索、级别筛选、跟随、复制/清空、等宽着色行。

## 4. 证据

- `cargo test -p halo-app --offline`：18 passed（含 3 条布局回归 + 10 条 B1 身份单测 + 3 条歌词通道）。
- `cargo clippy -p halo-app --all-targets --offline -- -D warnings`：通过。
- `docs/ui/settings-1100.png` / `settings-1280.png` / `settings-1440.png`：设置页三档，无横向溢出。
- 其余六页三档截图：由 `scripts/capture-pages.ps1`（SetWindowPos + PrintWindow）统一补，见 U4 记录。

## 5. 偏离与遗留

- muted 由 #6B7686 调到 #737E8B（4.33→4.83:1），DESIGN_DIRECTION 已同步。
- `window.font_scale_percent` 保留 110 但**不应用 zoom**：egui 的 zoom 改变逻辑尺寸，会让 1100 三档验收失真；
  将来要做应在 `ui/mod.rs` 按显示器 DPI 处理，并重设验收口径。
- 设置页在每个页面做了一次 `set_theme(Dark)` 兜底；统一入口由 F01-F05 子代理放到 `HaloApp::new`。
- 灯光/屏幕的写操作仍受连接状态禁用；场景下发（F12）在 UI 上尚未接线。