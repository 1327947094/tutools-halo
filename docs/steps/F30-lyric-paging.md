# F30 · 长歌词分页

日期：2026-11-16
关联：用户反馈 m00001（「歌词过长显示不下」）、m00653（节拍改成「这一行的显示时间/页数」）、F29（单次下发 40 ms）
状态：代码、单测、真机探针与分页演示完成（只写文字，未改音量）；QQ/网易云实际播放的观感待用户复测。
提交：`25f1d2e`（代码），本文随文档提交。

## 1 用户看到的现象

用户原话（m00001）：「歌词过长显示不下，看看原始程序有没有解决方案。如没有思考几个方案询问我使用哪种」。

音响屏幕一屏只有 16 个全角字（32 个半列），超过一屏的歌词行在原版里**直接被截掉**：

- `src_py/device__protocol.py:382 _custom_text_bytes` 按列截断，静态 16 字、滚动 32 字；
- `src_py/device__protocol.py:317 build_lyric_text_reports` 只做 255 字节截断，超长行原样发给固件。

Rust 移植还多一个 bug：`device_worker::lyric_line_text` 按**字符**截，纯英文行只给 16 个字母（原版按列能给 32 个）。

## 2 真机探针：固件到底怎么处理超宽文本

原版与 Rust 都没有「显示完整」的方案，所以先用探针问固件。新增两条只写文字的自检命令
（`--lyric-long-line-self-test` 交互版、`--lyric-probe-step <n>` 单步版），走
`DeviceCommand::SendProbeText` → `DeviceManager::send_raw_custom_text`，绕开分页与截断。

2026-11-16 在「花再 Halo 2026 款 · 37350A」上实测：

| 通道 | 48 字节（16 全角） | 60 字节（20 全角） | 78 字节（26 全角） | 32 个 ASCII |
|---|---|---|---|---|
| 原生静态 Center | 正常 | — | **整屏黑** | 32 个字母全显示 |
| 原生滚动 R→L | 正常 | **整屏黑** | **整屏黑** | — |
| 歌词 lane（上下切换） | 正常 | — | 26 字全在，固件自己慢慢往左滚，约 5 秒滚完 | — |

结论：

1. 一屏 = 32 个半列，文字缓冲 **48 字节**；超长既不是截断、也不是自滚、也不是缩小，而是**整屏黑掉**，
   滚动布局同样只装得下 48 字节。
2. 黑屏后只发空文本不会恢复，必须补一帧时钟（`restore_lyric_display` → `select_preset_scene(Clock, 0)`）。
3. lane 通道能装 26 个字并自己滚，但单发一次不显示（几秒无新歌词就退回时钟），连发才看得到。

## 3 方案：客户端分页

用户选择「A. 所有布局行内分页」，并要求节拍改为「当前这句歌词的显示时间 ÷ 页数」（m00653）。

- 切页：`halo-core/src/lyrics/paging.rs::split_pages`，按**列宽**切，一页最多 32 个半列
  （16 全角字 / 32 半角字）；切点尽量落在空格上（英文不劈单词），但回退后不足半屏时宁可硬切。
- 节拍：`page_dwell = 这一行的显示时间 ÷ 页数`，夹在 1.2 s（下限）与 3.5 s（上限）之间；时间轴未知
  （播放器直给一行、没有曲长）时退回 2.4 s。行的显示时间 = 下一行起点 − 本行起点，末行用曲长收尾。
  上限是用户实测补的（m00907）：末行后面常跟几十秒尾奏，按「到曲终」均分会把最后一页拖到半分钟后。
  翻页只往前走：到最后一页就停住，不回卷（m00960）。
- 防黑屏：原生通道 `send_custom_text` 再按 `A106_STABLE_LYRIC_COLUMNS`（16 字 / 32 列 / 48 字节）封顶，
  滚动布局也一样 —— 固件只认 48 字节，32 字的上限不能信。

## 4 改动

| 文件 | 改动 |
|---|---|
| `crates/halo-core/src/lyrics/paging.rs`（新） | `split_pages` + `PAGE_COLUMNS`，9 条单测 |
| `crates/halo-core/src/lyrics/mod.rs` | 导出 `paging` |
| `crates/halo-core/src/lyrics/pipeline.rs` | `PipelineOutput.line_duration_ms`：下一行起点（末行用曲长）− 本行起点；直给行给 `None` |
| `crates/halo-device/src/lyric_slot.rs` | `LyricCommand.duration_ms`，`dispatch` 透传 |
| `crates/halo-device/src/manager.rs` | `send_custom_text` 按 16 字封顶；`send_raw_custom_text` 供探针绕过两层截断 |
| `crates/halo-app/src/device_worker.rs` | `LyricPager`（页表、到点翻页、失败停轮播）、`page_dwell`、`send_due_lyric` 重写；删除 `lyric_line_text` |
| `crates/halo-app/src/main.rs` | `--lyric-long-line-self-test`、`--lyric-probe-step <n>`（0 还原、1–10 探针、11 分页演示） |

## 5 验证

- `cargo test --offline`：**467 passed / 16 ignored**；`cargo clippy --offline --all-targets -- -D warnings` 绿。
- 真机分页演示（`--lyric-probe-step 11`，40 个字 → 16/16/8 三页、每页 2 s、连播两轮）：
  用户确认「三页依次出现，每页都完整」「没有黑屏」。
- 待复测：QQ/网易云真实播放时的观感（节拍是否跟得上歌、英文行长页是否自然）。

## 6 已知边界

- 一行很短却切出多页时，1.2 s 下限会让末页被下一行截掉 —— 宁可少看一页，也不要 1 秒一闪。
- 末行尾奏超过「页数 × 3.5 s」时，翻到最后一页就停住（用户要求不循环，m00960），之后不再重发；
  最后一页一直挂到下一行或曲终。
- 时间轴未知时用固定 2.4 s，和歌不同步；这类来源（播放器直给一行）本来就拿不到行时长。
- lane 通道也分页：16 字以内固件本来能自己滚，现在统一按页显示（用户选 A 的代价）。
- 生产路径的滚动布局仍只发「文字 + 效果」，没有像原版 `_try_native_text_locked` 那样补
  `build_custom_scroll_report`（方向帧）；探针路径有，生产没有 —— 本轮没改，留作后续。

## 7 经验

- 用户日常跑的是 `target/release/halo.exe`：改完代码只 build debug，用户那边看到的还是旧行为。
  这次「长句没分页」第一轮就是这个原因（旧 release 停在 F29）。交付前要 `cargo build --release`
  并确认 exe 时间戳；程序正在跑时 exe 被占用，编译会报 `拒绝访问 (os error 5)`。
- 单行诊断用 `halo.exe --lyric-probe-text "<一句>"`：打印字数/列数/字节数，并把生产路径真正会发的
  字节发下去，比肉眼猜截断位置快。
