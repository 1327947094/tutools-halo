# F26 — 托盘退出 / 暂停回时钟 / 拖动进度条跟随

- 状态：**代码与单测完成**；全量门禁绿；界面行为待用户在桌面会话复测
- 提交：`8b519e6`
- 影响范围：`crates/halo-app/src/ui/mod.rs`、`crates/halo-app/src/player_worker.rs`、`crates/halo-core/src/lyrics/timeline.rs`、`crates/halo-core/tests/lyrics_and_clock.rs`
- 来源：用户 2026-11-15 实测反馈「托盘退出无法退出应用，音乐暂停音响没有回到默认的显示时钟状态，音乐软件拖动进度条没有跟随变化」

## 1 症状与根因

### 1.1 托盘「退出」只把窗口藏起来

eframe 的 `close_requested` 同时服务标题栏 X、Alt+F4 和托盘退出。原来的
`handle_close_request` 只要 `settings.window.close_to_tray` 为真就
`CancelClose + Visible(false)`；托盘「退出」在同一帧先发
`ViewportCommand::Close`，下一帧又被这条分支取消。结果是进程还活着、设备还连着，
用户以为没退出。

### 1.2 暂停后音响停在最后一行歌词

`halo-core/src/lyrics/pipeline.rs` 的离开歌词模式条件只有
`text.is_empty() && document.lines.is_empty()`。只要这首歌有歌词，暂停时流水线仍
拿着当前行，设备就一直停在歌词画面；规格里的「暂停退化为 Center」也没有覆盖
「回到默认时钟」这个用户预期。

### 1.3 拖动播放器进度条，Halo 时间轴不跟

`PlaybackClock` 对「上报位置与本地外推差异较大」一律继续用外推值：

- 向前拖：外推值要慢慢追到跳转点，可能几分钟；
- 向后拖：上报值被当成噪声吞掉。

这不是防抖，是把真实的 seek 当成了读取抖动。

## 2 修法

### 2.1 托盘退出绕过「关闭到托盘」

- `HaloApp` 增加 `quit_requested: bool`；托盘 `Quit` 先置位，再
  `controller.shutdown()`（只 Disconnect，不 toggle）并发送 `Close`。
- `handle_close_request` 改走纯函数
  `should_hide_on_close(close_to_tray, quit_requested) = close_to_tray && !quit_requested`。
  只有用户点 X / Alt+F4 才隐藏；托盘退出走正常关闭路径。
- `shutdown()` 本身幂等，标题栏关闭与托盘退出重复调用不会重复发命令。

### 2.2 暂停 2 秒后把设备交回默认时钟

`PlayerWorker` 增加：

- `pub const PAUSE_RESTORE_DELAY: Duration = Duration::from_secs(2)`；
- `pause_since: Option<Instant>`、`pause_restore_done: bool`；
- `dispatch_lyric(&output, snapshot.status)` 先看播放状态：

| 状态 | 行为 |
|---|---|
| Playing | 清 `pause_since`；若上一轮暂停已恢复过，清空槽位让**同一行立即重发**，设备重新进入歌词模式 |
| 非 Playing，槽里没有歌词 | 立即清槽、发 `LeaveLyricMode`，避免设备停在上一轮画面 |
| 非 Playing，槽里有歌词 | 等满 2 s 再清槽、发 `LeaveLyricMode`，并记日志「暂停恢复：已让设备回到默认时钟」 |

暂停期间**一律不提交歌词**，否则流水线每 100 ms 又把当前行顶上去，设备刚恢复的
时钟立刻被顶掉。2 s 缓冲是为了手滑按到暂停时不闪屏；用户明确要求暂停回时钟，
所以这是一个有意的行为扩展（见 §5）。

设备侧 `DeviceCommand::LeaveLyricMode` 在 `device_worker.rs` 里原本映射为
`manager.restore_music_lyrics()`。F28 发现这只关音乐歌词通道、不清原生文字和场景，
已改为 `manager.restore_lyric_display()`（恢复文字/场景/时钟），详见
[F28-hidden-tray-clock.md](F28-hidden-tray-clock.md)。

### 2.3 拖动进度条直接采信上报位置

`timeline.rs` 新增 `FORWARD_SEEK_THRESHOLD_MS = 1_000`，判定顺序：

1. 上报值与上次完全相同：读取卡顿，继续外推；
2. `reported < projected`：
   - 落后 ≤ `BACKWARD_JITTER_TOLERANCE_MS`（750 ms）：按原逻辑每次回退 20 ms，防抖；
   - 落后 > 750 ms：视为向后拖动，直接采信 `reported`；
3. `reported - projected >= 1_000 ms`：视为向前拖动，直接采信 `reported`；
4. 其余小幅超前：读取时序抖动，继续外推。

1 s 门限的依据是播放器轮询 100 ms，正常读取滞后远小于 1 s；阈值常量留了文档说明。

## 3 测试

| 测试 | 覆盖 |
|---|---|
| `ui::tests::tray_quit_is_not_swallowed_by_close_to_tray` | X 关闭隐藏、托盘退出真退出、未开启 close_to_tray 直接退出 |
| `player_worker::tests::pause_restore_waits_only_when_a_line_is_on_screen` | 有歌词等 2 s；启动即暂停立即交还；1.5 s 不触发 |
| `lyrics_and_clock::clock_follows_forward_and_backward_seeks_while_playing` | 3 s → 60 s → 5 s，position 与 line_index 同步跳转 |

门禁（2026-11-15 18:19）：

- `cargo test --workspace --offline`：**451 passed / 16 ignored / 0 failed**（23 个 test suite）；
- `cargo clippy --workspace --all-targets --offline -- -D warnings`：**Finished，无警告**。

## 4 界面/真机验证状态

代码已进入 `target/release/halo.exe`（0.1.0，18:10 构建，assets 已复制到
`target/release/assets`）。本轮**没有拿到可用的界面截图**：

- QQ 音乐本轮未运行，`--player-self-test --player qqmusic` 输出「未找到 QQ 音乐」、0 行；
- 内置演示实例能启动，但 `capture-window.ps1` 的 `CopyFromScreen` 截到了前台浏览器；
- 补写的 PrintWindow 脚本被 PowerShell 只读变量 `$PID` 冲突挡住，未产出截图。

因此三个修复目前只有单测和编译级证据，**没有真机 UI 复测**。请按下面顺序验一次：

1. 托盘右键 →「退出」：进程应从任务管理器消失，设备断开（不是只隐藏窗口）；
2. 播放一首有歌词的歌，点暂停：约 2 s 后 Halo 回到默认时钟；再点播放，当前行立即恢复；
3. 在 QQ 音乐/网易云里向前、向后拖进度条：Halo 的进度与歌词行应在 1 s 内跟随。

## 5 与规格的偏离（已记账）

- 原 `spec_lyrics_ui` §4.7 只要求暂停时布局退化为 Center；§4.8 的离开歌词模式条件
  是「切播放器 / 关同步 / 持续无歌词 / 断开」。本任务新增「暂停 2 s 回默认时钟」，
  是用户实测要求，不是原规格行为。
- 暂停恢复只在有歌词时延时；启动即暂停会立刻交还时钟，避免设备停在上一次会话的画面。
- 向前拖动阈值取 1 s；若播放器上报本身抖动超过 1 s，会被误判为 seek（当前五个适配器
  的轮询都远小于 1 s，暂不收紧）。

## 6 遗留

- 桌面会话复测三条行为，补一张暂停回时钟的截图或日志（日志里应出现
  「暂停恢复：已让设备回到默认时钟」）。
- 若暂停超过 2 s 后恢复播放，当前实现会立即重发当前行；如果设备在恢复瞬间仍处于
  时钟页，可能出现一次「先回歌词再切行」的视觉跳变，需真机确认是否可接受。
- 托盘退出没有自动化 UI 测试，只有纯函数单测；真机点击仍是最终证据。
