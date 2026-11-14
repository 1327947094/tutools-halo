# U4 证据：Night Console 二轮收口（截图 × 21 + 两处修复）

> 工程：`D:/workProject/my_Halo/new app/tutools-halo`，git HEAD `0d2ffcc`（未 commit）。
> 时间：2026-11-15 07:23–07:35。构建：debug `target/debug/halo.exe`。

## 0 一句话

灯光/屏幕等 5 个页面的横向溢出（`add_space` 与 egui `item_spacing` 叠加）和日志中文豆腐块（Monospace 无 CJK 回退）都已修复；21 张三档截图重申：任何一档都不再有内容越过右边界，日志中英混排正常。

## 1 修复清单（文件 + 行）

### C1 横向溢出（灯光 3 列磁贴 / 5 页两栏 / 3 处网格）

根因（旧代码，已删）：`lighting.rs` 的效果网格先算 `tile_width = (available - gap*2)/3`，列间再 `ui.add_space(gap)`；但 egui 的 `ui.horizontal` 还会在每个 item 之间自动插 `item_spacing.x`（默认 8px），于是 3 列实际宽度 `3*tile + 2*gap + 4*8 > available`，卡片 `Frame` 被内容撑宽、再被窗口裁掉。`overview / audio / lyrics / screen / lighting` 五处手写的两栏 `(available-gap)*7/12 + add_space(gap)` 同一病灶（每页右卡向右溢出 16px）。

改法（统一到共享工具，不在每个实例上打补丁）：

| 文件:行 | 内容 |
|---|---|
| `crates/halo-app/src/ui/widgets.rs:223` | `pub fn column_widths(available, ratios, gap) -> Vec<f32>`：先扣 `gap*(n-1)` 再按比例分，单栏不小于 1px |
| `crates/halo-app/src/ui/widgets.rs:239` | `pub fn columns(ui, ratios, gap, add)`：用 `new_child` + `UiBuilder::max_rect` 建列，x 步进 `width + gap`，结束时 `advance_cursor_after_rect` |
| `crates/halo-app/src/ui/widgets.rs:271` | `pub fn grid_cell_width(available, columns, gap) = (available - gap*(n-1))/n` |
| `crates/halo-app/src/ui/widgets.rs:280` | `pub fn grid_row(ui, columns, gap, height, cell)`：同一个 `ui.horizontal` 内先 `ui.spacing_mut().item_spacing.x = gap`，再 `allocate_ui_with_layout` 分配算好的宽；调用方不再 `add_space` |

调用点：两栏 `overview.rs:17`、`audio.rs:22`、`lyrics.rs:21`、`screen.rs:32`、`lighting.rs:32`；网格 `lighting.rs:75`（3×2 效果磁贴）、`lighting.rs:168`（四色 2 列）、`screen.rs:154`（纯色 2 列）。

回归测试：`widgets.rs` 的 `columns_and_grid_fill_the_row_exactly()`——800/528/321 宽两栏、800/337 宽 2 列与 3 列，断言 `Σ列宽 + gap*(n-1) == available`（误差 <0.01）。这条测试会随 `cargo test -p halo-app` 一起跑。

### C2 日志中文豆腐块

根因：运行日志正文用 `theme::number()`（Monospace 族，见 `logs.rs:106 theme::number(11.5)`），而 Monospace 族只装了 `halo-mono`（Consolas）。Consolas 没有 CJK 字形，中文整段渲染成 □。

改法（`crates/halo-app/src/ui/theme.rs`）：

| 行 | 内容 |
|---|---|
| 215–222 | `mono_installed` 记录 Consolas 是否真的插入成功 |
| 224 | `let has_cjk_fallback = fonts.font_data.contains_key("halo-regular");`——字体真的装了才引用，否则 egui 找不到字形名会 panic |
| 229–231 | Consolas 装了就插到 Monospace 族第 0 位 |
| 232–235 | 有回退就把 `halo-regular`（msyh）插到第 1 位（Consolas 没装则追加到末尾） |

结果：拉丁仍走 Consolas 等宽，中文回落到雅黑。证据 `docs/ui/logs-1100.png`——「启动」「自动连接」「字体」「保存设置失败」「拒绝访问」「已连接」「已回写」全部正常显示；同一批日志的字体注册行「[info] 字体: 来源=window.font_family ... 私有注册=true halo-display=true」也可读。

## 2 截图清单（7 页 × 3 档 = 21 张）

| 页面 | 1100（1375×875） | 1280（1600×1025） | 1440（1800×1125） |
|---|---|---|---|
| 概览 | `overview-1100.png` | `overview-1280.png` | `overview-1440.png` |
| 音效与音量 | `audio-1100.png` | `audio-1280.png` | `audio-1440.png` |
| 歌词 | `lyrics-1100.png` | `lyrics-1280.png` | `lyrics-1440.png` |
| 屏幕 | `screen-1100.png` | `screen-1280.png` | `screen-1440.png` |
| 灯光 | `lighting-1100.png` | `lighting-1280.png` | `lighting-1440.png` |
| 设置与诊断 | `settings-1100.png` | `settings-1280.png` | `settings-1440.png` |
| 运行日志 | `logs-1100.png` | `logs-1280.png` | `logs-1440.png` |

命名规则在 `scripts/capture-pages.ps1`：`<page>-<逻辑宽>.png`，物理像素 = 逻辑 × 1.25。全量生成 07:23–07:26；`lighting` 三张在 07:32 用最终构建复跑校验，尺寸与几何一致。git 视角：3 张覆盖已有 `settings-*`，18 张为新增未跟踪文件。

## 3 Re-capture 命令（bash / MSYS，环境变量传参）

```bash
cd "D:/workProject/my_Halo/new app/tutools-halo"

# 先构建（改了 UI 必须先构建；见 §7 的 mtime 注意）
cargo build -p halo-app --offline

# 全量 7 页 × 3 档
HALO_CAPTURE_EXE=target/debug/halo.exe \
HALO_CAPTURE_OUTDIR=docs/ui \
HALO_CAPTURE_DATADIR="C:/Users/raozehui/AppData/Local/Tutools-Halo" \
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/capture-pages.ps1

# 只跑一页（例：灯光）
HALO_CAPTURE_EXE=target/debug/halo.exe \
HALO_CAPTURE_OUTDIR=docs/ui \
HALO_CAPTURE_DATADIR="C:/Users/raozehui/AppData/Local/Tutools-Halo" \
HALO_CAPTURE_PAGES=lighting \
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/capture-pages.ps1
```

不要改成 `-Exe ...` 这类开关：PowerShell 5.1 的 `-File` 调用会静默吞掉未绑定参数。脚本本身保持纯 ASCII（非 ASCII 注释会被当 ANSI 读坏）。

## 4 DPI 与窗口尺寸实测

脚本输出（07:32 灯光复跑，原样摘录）：

```text
scale=1.25 target=1375x875 actual=1375x875
saved D:\workProject\my_Halo\new app\tutools-halo\docs\ui\lighting-1100.png 1375x875
scale=1.25 target=1600x1025 actual=1600x1025
saved D:\workProject\my_Halo\new app\tutools-halo\docs\ui\lighting-1280.png 1600x1025
scale=1.25 target=1800x1125 actual=1800x1125
saved D:\workProject\my_Halo\new app\tutools-halo\docs\ui\lighting-1440.png 1800x1125
```

- 进程 DPI 感知：`SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)`，系统缩放 125%。
- 窗口定位：按 PID + 可见性 + 尺寸 > 300 找 eframe 窗口（不用 `MainWindowHandle`，debug 构建还有控制台窗口），`SetWindowPos` 设精确逻辑尺寸。
- 21 张 PNG 的像素尺寸全部等于 target（1100×1.25=1375、1280×1.25=1600、1440×1.25=1800），没有一张落在别的尺寸上。

## 5 无横向裁切的程序化验证

方法：读 PNG 逐行找最右非 ink 像素。ink 判定为 `abs(r-7)<=6 && abs(g-9)<=6 && abs(b-13)<=6`（底色 #07090D），跳过标题栏 `y<72` 与底部窗框 `y>H-18`，右边界带取 `[W-32, W-4]`（避开 1px 窗口描边）。

| 档 | 逻辑 | 物理 | 张数 | 内容最右 x | 右页边距（物理） | 右带内命中行 |
|---|---|---|---|---|---|---|
| 1100 | 1100×700 | 1375×875 | 7 | 1341 = W-34 | 33 | 0 / 7 张 |
| 1280 | 1280×820 | 1600×1025 | 7 | 1566 = W-34 | 33 | 0 / 7 张 |
| 1440 | 1440×900 | 1800×1125 | 7 | 1766 = W-34 | 33 | 0 / 7 张 |

- 三档、七页的最右内容像素都精确落在 `W-34`：右页边距 33 物理像素（26.4 逻辑），左页边距同为 33（`overview-*` 实测左卡描边 x=278/279），左右对称、档位无关。
- 设计值是 28px 逻辑页边距，实测 26.4px，差 1.6px（1px 窗口描边 + 1.25 取整），不影响裁切判定，未进一步追因。
- 对照组：`before-lighting.png`（旧极光设计，1600×1025）内容最右 x=1594（距边 5px），右带内命中 935 行 → 同一把尺子能测出溢出，说明本轮 0 命中不是检查器失灵。

## 6 字体修复的证据边界

- 视觉：`logs-1100.png` 日志正文中英混排可读（见 §1 C2）；改动前同一位置是 □（U1–U3 的旧截图）。
- 代码：`theme.rs:212-235` 的注释写明了动机（Consolas 无中文字形）。
- 未做字形像素级对比（RustType 度量、CJK 覆盖率统计），见 §8。

## 7 构建 / 测试 / clippy

```text
cargo build -p halo-app --offline
    Finished `dev` profile [unoptimized + debuginfo] target(s) in ...        (exit 0)

cargo test -p halo-app --offline
test result: ok. 66 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.00s

cargo clippy -p halo-app --all-targets --offline -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.97s
```

复跑注意：本环境的文件编辑工具会保留原 mtime，cargo 可能认为源文件没变而不重编。改完 UI 先 `touch` 一遍改过的 `.rs` 再 `cargo build`，否则截图会拿旧 exe。

## 8 未验证项

1. 真机点击与硬件回执：任务边界禁止向设备发写命令，断开 / 扫描 / 下发 / 灯光效果都没有实机验证，只有 UI 侧的状态渲染截图。
2. hover / focus-visible / loading：静态捕获不能注入指针与 Tab 焦点，只有代码证据（`widgets.rs:44` 焦点环、120ms hover 过渡）。
3. 非 125% DPI：本机只测 125%，100% / 150% 未测。
4. 键盘 Tab 顺序与焦点可见性：无录屏。
5. 「7 页各跑 7s 不崩」（DESIGN_DIRECTION §8.3）：本轮未重复计时，沿用 U1–U3 记录。
6. 字体字形像素级对比未做（见 §6）。

## 9 遗留（属 controller / model 层，按边界未改）

1. 设置持久化写盘失败：`logs-1100.png` y≈499 的「保存设置失败：配置错误：写入临时设置失败：拒绝访问。（os error 5）」。该行还没有 `[level]` 前缀，按「错误」过滤能否命中未验证——数据源在 controller / settings 层。
2. 封面不可用时占位是「?」（`overview-1100.png` 封面块 239–367, 250–397），没有空态文案，占位图 / 封面来源在数据层。
3. `window.font_scale_percent=110` 未应用（U1–U3 记录），缩放适配未做。
4. 日志长 `selection_id`（200+ 字符）不截断，折行从 0 列续排（`logs-1100.png` y 525–570）；修悬挂缩进属排版增强，本轮未改。

## 10 改动边界

| 类别 | 文件 |
|---|---|
| 改（UI 层） | `crates/halo-app/src/ui/widgets.rs`（+107/−0）、`theme.rs`（+20/−6）、`pages/lighting.rs`（+36/−68）、`pages/screen.rs`（+8/−32）、`pages/overview.rs`（+3/−17）、`pages/audio.rs`（+3/−16）、`pages/lyrics.rs`（+3/−16） |
| 改（截图） | `docs/ui/*.png` 21 张（3 张覆盖已有 `settings-*`，18 张新增） |
| 增（文档） | `docs/ui/AUDIT-after.md`、`docs/ui/U4-evidence.md` |
| 未改 | `scripts/capture-pages.ps1`（沿用已 DPI-aware 版）、controller / worker / main / Cargo、其他 crate、PROGRESS / DECISIONS / BLOCKERS |

`git status` 只列出上述 `ui/*.rs` 与 `docs/ui/*.png`；`git diff --stat` 为 10 files changed（7 个 .rs + 3 张 settings png），180 insertions、155 deletions。HEAD 仍 `0d2ffcc`，未 commit。
