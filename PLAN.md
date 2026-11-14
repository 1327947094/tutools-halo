# PLAN — M4 主链贯通（播放器 → 歌词流水线 → 上屏）

> **目标（一句话）**：让「放歌 → 歌词真的逐行滚到设备上」跑通，并把概览/歌词页接到真实播放器数据。
> **状态：7/7 步全部完成并通过验收**（见每步「验收证据」）。
> **依据**：`docs/RUST_REWRITE_PLAN.md` §3.2/§3.3/§3.4、`reports/spec_players.md` §4/§8/§11、
> `reports/spec_lyrics_ui.md` §4.5–4.10。

## 0. 关键事实（含评审后更正的两条）

| 事实 | 证据 |
|---|---|
| `send_lyric_text` 走 source-0E lane、5 s 冷却；`restore_music_lyrics()` = 原版 `leave_lyric_mode` | `manager.rs:632/672` |
| 分流**只由 layout 决定**：仅 `VerticalSwitch` → 歌词 lane，其余静态/滚动 → 原生通道 | `text_channel.rs::route` |
| `ureq 3.5.2` 要求 rustc ≥ 1.85（workspace MSRV 已提到 1.85，本机 1.99.1），离线可解析 | `cargo build --offline` 15.17 s 通过 |
| **GSMTC 真实 API**（评审要求核实）：`SessionManager::RequestAsync()` → `IAsyncOperation::get()` 阻塞；`GetCurrentSession()`、`TryGetMediaPropertiesAsync()`、`GetTimelineProperties()`、`GetPlaybackInfo()`；`PlaybackStatus` **Playing=4 / Paused=5**；`TimeSpan` 100 ns tick；控制 `TryTogglePlayPauseAsync / TryPauseAsync / TrySkip*Async / TryChangePlaybackPositionAsync(i64)` | 读 `windows-0.58.0/src/Windows/Media/Control/mod.rs` typed impl（**方法名是 PascalCase**，我原先按 snake_case 猜过，被评审点名后改正） |
| 真机在线：`花再 Halo 2026 款 · 37350A`，固件 1.0.1 | `--diagnose` |
| 基线 `cargo test --workspace --offline` 全绿（163 用例） | 本轮实测 |

## 1. 步骤与验收证据

### S1 播放器骨架 ✅
`base.rs`（`PlaybackStatus` 上移到 `halo-core::playback` 避免两处定义漂移）、`throttle.rs`、
`registry.rs`、`demo.rs`（内置 LRC + 契约 #1 用例）。
**验收证据**：`cargo test -p halo-players --offline` → 17 passed（新增 16 条，非「沿用旧总数」）。

### S2 halo-core 歌词流水线 ✅
`lyrics/pipeline.rs` + `playback.rs`。**验收证据**：`cargo test -p halo-core --offline` → 26 passed
（pipeline 13 条 + playback 4 条）。期间修正两处**我自己写错的测试期望**（冻结时钟下不该
期望前跳；offset 用例改成「+4 s 让行边界前移」），未改被验证的时钟语义 —— 那三条阈值
与 `spec_lyrics_ui.md` §2.1 分支 (a)(b)(c)(d) 逐条一致。

### S3 halo-device 单槽 latest-wins ✅
`lyric_slot.rs` + `dispatch()`（抽成唯一实现，播放器线程与集成测试共用）。
**验收证据**：`cargo test -p halo-device --offline --lib` → 40 passed（新增 10 条）。

### S4 halo-app 接线 + demo 主链真机验收 ✅
`player_worker.rs`、`device_worker` 改 `select!`（命令 / 250 ms tick）、controller 增播放器入口、
新增 `--player-self-test` 与 `--lyric-self-test`。
**验收证据（真机）**：`--lyric-self-test` 打印
「已下发第 1/2/3 行 → 已还原设备文字 → 歌词链路自检全部通过」，`--player-self-test --player demo`
12 s 推进 3 行。**这一步按评审核意见从原计划末尾提前**，正是为了避免「前五步全是模块单测、
到最后才发现缝没接上」。

### S5 洛雪 lxmusic 适配器 + headless 集成验收 ✅
**验收证据**：① `halo-players` stub HTTP 用例 10 条；② 新增
`halo-device/tests/lyric_chain.rs`（真实适配器 → 流水线 → 单槽）7 条，覆盖换歌清槽、
直给优先、慢写追平、失败退避、同步关闭、3 s 去抖。

### S6 GSMTC 适配器 ✅
单线程 actor + `CoInitializeEx(MTA)` + 1.5 s 请求超时 + manager 重建限频 1 s。
**验收证据**：`cargo test -p halo-players` → 30 passed（含「无会话不 panic」真机 smoke）；
`--player-self-test --player windows` 读到系统真实曲目 **女鞋 (Live) — 黄子弘凡**。

### S7 GUI 两页 + 文档 ✅
概览页：真实曲目/进度（可点跳转 seek）/三个真按钮/歌词预览 + 「已下发到设备」回执；
歌词页：真实时间轴 + 当前行高亮与自动滚动 + 来源下拉 + 布局/颜色/延迟/同步联动。
**验收证据**：`cargo clippy --workspace --all-targets --offline -- -D warnings` 无输出（等于全绿）；
`cargo test --workspace --offline` → **245 passed / 8 ignored**；`halo.exe --page lyrics` 与
`--page overview` 各跑 7 s，`exit=124`（被 timeout 杀掉而非自行退出）、stderr 0 字节 → 页面
代码路径未 panic。**注意**：这只证明「不崩」，不证明视觉保真（计划 R9 仍是未验收项）。

## 2. 已知取舍（评审要求记账）

1. 歌词发送**并入 `device_worker` 的 250 ms tick**，未单独起 §3.3 的 lyric-sender 线程。
2. **不做 text-only 轻路径**：每行固定带布局帧（多 1 帧，少一条状态机分支）。
3. **不做播放控制乐观更新**（§4.9 的 0.9 s 窗口）。
4. `seek` 后 `reset_playback()`：唯一一处「故意比原版对」，否则分支 (c) 会让跳转永远不生效。
5. GSMTC 只取 `GetCurrentSession()`；`windows` 暴露成可选来源（原版只是回退源）。
6. 洛雪 `duration`/`progress` 按毫秒（无实测，集中在 `lx_time_to_ms`，实测若为秒只改一处）。

## 3. 评审意见处置

| 评审意见 | 处置 |
|---|---|
| 缺主链 seam 验收，S7 才第一次合起来跑 | **采纳**：demo 主链提前到 S4 并真机验收；S5 补 `lyric_chain.rs` 7 条 |
| S1 验收「≥163」等于旧总数，新模块可零测试过关 | **采纳**：S1 改为「新增 16 条」，每步都写清新增用例数 |
| windows feature 存在 ≠ API 签名成立 | **采纳并证实**：读 typed impl 后更正为 PascalCase，方法名/枚举值/tick 全部落到代码注释里 |
| 砍掉 throttle/registry/PlayerSnapshot/LyricSlot 这些「只为单测存在的抽象」 | **部分不采纳**：`throttle` 洛雪也要用（spec §11 的 PollThrottle 0.2~0.5 s）、`registry` 是设置下拉与 `create_player` 的缝、`LyricSlot` 是本轮风险最高的契约（慢写不补发）唯一可自动化的证据。合并它们省下的行数远小于失去的可测性 |

## 4. 未完成 / 交接

- 设置页与日志页仍是静态控件（`set_directories` / `leave_lyric_mode` 已接线并标 `allow(dead_code)`）。
- 封面管线、托盘、字体、安装器、其余 5 个适配器、手选 LRC 入口：见 README「尚未实现」。
- **首次接上洛雪时要核对时间单位**（本机未安装洛雪，无法实测）。
