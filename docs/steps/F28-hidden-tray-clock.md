# F28 · 隐藏托盘退出与原生文字歌词回时钟

日期：2026-11-15 19:40
关联：F03（托盘）、F26（暂停回时钟）、用户反馈 m03596
状态：代码已实现、单测与硬件探针通过（只写文字/屏幕，未改音量）；QQ 实际暂停的界面端到端仍待用户复测。

## 1 用户看到的现象

1. 点标题栏 X 后窗口隐藏到托盘，再右键托盘菜单「退出」，进程不结束；从托盘「显示」把窗口叫回来后，退出又恢复正常。
2. 播放歌词时按暂停，设备屏幕停在最后一行歌词，不回到默认时钟。F26 只修了「暂停 2 秒发 LeaveLyricMode」，但真机上仍不生效。

本轮先复现两个现象，再对照 Python 原版实现定位。

## 2 复现与取证

### 2.1 隐藏窗口后托盘退出

测试脚本在 `target/qa-tray-hidden3.py`（临时文件，不入库），用系统 Python + ctypes：

1. 启动 `halo.exe --demo --data-dir target/qa-tray-*`；
2. 向主窗口 `Tutools-Halo` 发 WM_CLOSE，让 `close_to_tray` 把它隐藏；
3. 找到托盘隐藏窗口 `TutoolsHaloTrayWindow`，发 `WM_COMMAND(0x0111, wParam=3)`（菜单「退出」）；
4. 等 4 秒检查进程是否仍存活。

修复前结果：`pid 36740 ... after close: visible False ... after tray quit: alive True`，最后只能 kill。
可见窗口时同一脚本退出正常（进程 exit 0），说明不是菜单 ID 或 shutdown 本身的问题。

### 2.2 暂停后设备不回时钟

用 `target/debug/halo.exe --lyric-self-test --data-dir target/qa-pause-lyric` 走歌词下发链路：

```
已连接 花再 Halo 2026 款 · 37350A
下发 3 行（Tutools-Halo 内置演示 / 歌词流水线正在运行 / 当前行会发到灯带屏幕上）
已还原设备文字
全部通过
```

再用临时探针 `crates/halo-app/examples/restore_probe.rs`（已删除）直接读设备屏幕状态 `CM_EE`。修复后：

| 场景 | 进入歌词后的 CM_EE | 离开歌词后的 CM_EE | 含义 |
|---|---|---|---|
| 歌词 lane | `[[1,155,124,255,0,2,0,1,255]]` | `[[1,155,124,255,0,1,0,0,255]]` | mode 1 / category 0 / scene 0 = 时钟 |
| 原生 center 文字 | `[[1,155,124,255,0,2,0,1,255]]` | 同上 mode 1 时钟 | 修复后回到时钟 |

修复前，原生 center 文字离开后仍是 mode 2（歌词画面），这就是用户看到「暂停没退出歌词模式」的直接原因。
探针只写文字/屏幕，没有写音量，也没有播放音频；当时设备音量读数为 9。

## 3 根因

### 3.1 隐藏窗口后，egui 不再消费托盘事件

eframe/winit 在窗口 `Visible(false)` 后不再产生重绘；`HaloApp::update` 里的 `poll_tray()` 因此永远不执行。托盘线程把 Quit 事件放进 channel，但 UI 线程没有下一帧去取它，`void shutdown()` 和 `ViewportCommand::Close` 都停在队列里。

第一次尝试只加了唤醒回调：

```rust
wake_ctx.send_viewport_cmd(ViewportCommand::Visible(true));
wake_ctx.request_repaint();
```

重跑隐藏测试，进程 4 秒后仍存活（pid 36740）。结论：隐藏窗口的 viewport 命令队列同样没人消费，必须先由托盘线程直接调用 Win32 把窗口显示出来，事件循环才会恢复。

### 3.2 F26 的 LeaveLyricMode 只关了音乐歌词通道

F26 的 `PlayerWorker` 在暂停满 2 秒后发 `DeviceCommand::LeaveLyricMode`；`device_worker.rs` 把它映射成：

```rust
manager.restore_music_lyrics()
```

这只恢复 source 0E 的音乐歌词开关，不清除已经下发的原生文字，也不切回原来的场景/时钟。设备因此停在最后一帧歌词画面。

Python 原版的实现（反编译 `reports/device__manager.dis.txt`）：

- `DeviceManager.leave_lyric_mode`：若歌词显示、自定义滚动、文字被修改、屏幕待恢复等标记全假，直接返回；否则调 `_restore_lyric_display_locked`。
- `_restore_lyric_display_locked`：`_restore_music_lyrics_locked` → `_restore_custom_text_locked` → 若 `_lyric_screen_restore_pending`，优先恢复 `_last_scene`，否则 `_initial_screen_state`，再否则 `build_preset_report(UiPreset.CLOCK, 0)`；最后清歌词相关标记并置 `_display_modified=True`。
- 进入歌词时 `_send_lyric_lane_with_layout_locked` 会置 `_lyric_screen_restore_pending=True`。

原版 `controller.py` 的 `_leave_lyric_mode` 还会置 `_text_mode_pending=True`、`_active_text_layout=None`、`_last_line_key=None`，避免下一帧又把旧行顶回去。

## 4 修法

### 4.1 托盘：原生 ShowWindow 唤醒 + 退出绕过 close_to_tray

新增在 `crates/halo-win/src/tray.rs`：

```rust
pub fn show_main_window(activate: bool) -> bool
```

用 `FindWindowW(PCWSTR::null(), HSTRING::from(halo_core::MAIN_WINDOW_TITLE))` 找主窗口；找不到或 `hwnd.is_invalid()` 返回 false；`activate` 时 `ShowWindow(SW_SHOW)` + `SetForegroundWindow`，否则 `SW_SHOWNOACTIVATE`。

托盘线程增加唤醒通道：

- `pub type TrayWake = Arc<dyn Fn(TrayEvent) + Send + Sync>`；
- `TrayCtx` / `Tray` 里存 `Arc<Mutex<Option<TrayWake>>>`；
- `Tray::set_wake` 注册回调；
- `notify` 统一做「发事件 + 调 wake」；菜单显示/连接/退出与左键双击都走它。

`HaloApp::new` 注册的回调先做原生唤醒，再发 viewport 消息：

```rust
tray.set_wake(move |event| {
    if matches!(event, TrayEvent::ShowWindow | TrayEvent::ToggleConnection | TrayEvent::Quit) {
        show_main_window(event == TrayEvent::ShowWindow);
        wake_ctx.send_viewport_cmd(ViewportCommand::Visible(true));
    }
    wake_ctx.request_repaint();
});
```

同时增加 `hidden_to_tray: bool`：

- 标题栏 X / 启动最小化隐藏时置 true；
- 托盘「显示」置 false；
- 托盘「切换连接」先记 `restore_hidden`，唤醒、执行 `controller.toggle_connection()`，若原本隐藏再发 `Visible(false)` 藏回去；
- 「退出」仍走 F26 的 `quit_requested=true` → `shutdown()` → `ViewportCommand::Close`，此时 `handle_close_request` 不再被 `close_to_tray` 吞掉。

### 4.2 歌词：按原版恢复文字、场景和时钟

`crates/halo-device/src/manager.rs`：

- `send_lyric_text` 成功时置 `context.lyric_screen_restore_pending = true`（对应原版进入歌词时置 pending）。
- `restore_music_lyrics` 不再清除这个 pending。
- 新增 `pub fn restore_lyric_display(&mut self) -> HaloResult<()>`：

```text
取 (pending, native_text_modified, last_scene)
restore_music_lyrics()
仅当 native_text_modified 时 restore_custom_text()
需要切屏 = pending || native_text_modified
若需要：last_scene 的 (category, scene) 否则 (Clock, 0)
        UiPreset::from_byte(category).unwrap_or(Clock) 后 select_preset_scene
清 lyric_screen_restore_pending / lyric_display_active
切过屏则 display_modified = true
```

「仅当 native_text_modified 才 restore_custom_text」是有意的：没有下发过自定义文字时恢复空文字会擦掉设备自己显示的内容。

`crates/halo-app/src/device_worker.rs` 的 `LeaveLyricMode` 改调 `restore_lyric_display()`。
`crates/halo-app/src/controller.rs` 的 `shutdown()` 在 `Disconnect` 之前先发 `LeaveLyricMode`，对应原版「先恢复屏幕再断开」的顺序。

新增单测 `manager::tests::restore_lyric_display_returns_clock_after_native_text`：用假 IO 记录写帧，`send_custom_text("词", Center, White)` 后调用 `restore_lyric_display`，断言出现 `build_preset_report(UiPreset::Clock, 0)`，且 `custom_text_modified / lyric_screen_restore_pending` 清零、`display_modified` 置位。

## 5 验证

| 项目 | 命令/位置 | 结果 |
|---|---|---|
| 隐藏窗口托盘退出（debug） | `target/qa-tray-hidden3.py target/debug/halo.exe` | pid 48652，after tray quit alive False，exit 0 |
| 非激活唤醒 | 同上（非激活路径） | pid 46260，exit 0 |
| 托盘显示 | `target/qa-tray-show.py` | hidden False → 菜单 1 → visible True；菜单 3 → exit 0 |
| 托盘切换连接 | `target/qa-tray-toggle.py` | 日志「托盘：切换设备连接」，连接 2D99:A160:path:5c5c…，窗口仍隐藏，Quit exit 0 |
| 歌词自检 | `halo.exe --lyric-self-test --data-dir target/qa-pause-lyric` | 3 行 + 「已还原设备文字」全部通过 |
| CM_EE 原生文字 | `restore_probe`（已删） | 修复后离开歌词 mode 1 时钟；修复前 mode 2 |
| 全量 test | `cargo test --workspace --offline` | **454 passed / 16 ignored** |
| clippy | `cargo clippy --workspace --all-targets --offline -- -D warnings` | Finished，无警告 |
| release | `cargo build --release -p halo-app --offline` | 41.70s；halo.exe 7,299,072 bytes；assets 已复制 |
| release 隐藏退出 | `target/qa-tray-hidden3.py target/release/halo.exe` | pid 30856，exit 0 |

提交：`99ca110` `fix(runtime): 托盘隐藏退出与原生文字歌词回时钟`（5 files，+184/−15）。

## 6 未验证与限制

1. **QQ 实际暂停的界面端到端未验证**：QQ 进程存在，但主窗口 `visible=False`、标题为空（pid 37856），`--player-self-test --player qqmusic` 全部「未找到 QQ 音乐」。本环境无法点播放/暂停，需要用户用新 release 复测。
2. 托盘「切换连接」的自动化测试确实连过设备，随后断开；没有写音量、没有播放音频。
3. 现场设备音量读数为 9，不是 0；本轮遵守「不写音量」，但没有满足「测试前置 0」（用户此前已把音量调离 0）。只做了文字与屏幕写入。
4. 原生 ShowWindow 属于对 eframe 隐藏窗口限制的绕过；如果未来换 GUI 框架/事件循环，需要重新验证。
5. `hidden_to_tray` 只用于「原本隐藏时 Toggle 后重新隐藏」，不改变标题栏 X 的语义。

## 7 用户复测步骤

用 `D:\workProject\my_Halo\new app\tutools-halo\target\release\halo.exe`（0.1.0）：

1. **暂停回时钟**：QQ 音乐播放一首有歌词的歌 → 等 Halo 进入歌词 → 按暂停 → 2–3 秒内屏幕应回到时钟/原场景；再按播放，当前行应重新出现。
2. **隐藏托盘退出**：点标题栏 X（窗口消失到托盘）→ 右键托盘图标 →「退出」→ 进程应结束，任务管理器里没有 halo.exe。
3. **托盘显示/切换**：隐藏后从托盘「显示」应恢复窗口；「切换连接」应连接/断开设备且窗口保持原来的隐藏状态。
4. **拖动进度**：在 QQ 里前后拖动进度条，概览时间与 Halo 当前行应在约 1 秒内跟随。

若仍异常，请把 `%LOCALAPPDATA%\Tutools-Halo\logs\halo.log` 的最后 100 行发我，并注明复测的是哪一步。

## 8 偏离记录

- 新增「隐藏窗口必须原生 ShowWindow 唤醒」：eframe 隐藏后不再跑 update，纯 viewport 消息无效。
- 暂停 2 秒回默认时钟沿用 F26 的主动行为扩展（原 spec §4.7/§4.8 只要求退化布局/特定条件离开），本轮补上真正的屏幕恢复。
- 托盘 Toggle 在原本隐藏时执行完再隐藏，避免托盘快捷操作把窗口意外留到前台。
