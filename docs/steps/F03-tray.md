# F03 — Win32 托盘 + 关闭到托盘

- 状态：完成（`--tray-self-test` exit 0；GUI 真机验证「关闭到托盘」与「正常退出只断开设备」两条路径）。**未验证**：托盘右键菜单三项的真实点击（需要 UI 自动化，本轮没有）。
- 影响范围：
  - 新增 `crates/halo-win/src/tray.rs`（约 430 行，含 3 个单测）
  - `crates/halo-win/src/lib.rs`：`pub mod tray;`
  - `crates/halo-app/src/ui/mod.rs`：`poll_tray` / `handle_close_request` / `on_exit`
  - `crates/halo-app/src/controller.rs`：`shutdown()` / `close_to_tray()` / `start_minimized()`
  - `crates/halo-app/src/main.rs`：`--tray-self-test`、托盘图标定位、`with_visible`
- 对照：`docs/RUN_PLAN.md` F03 验收口径；原版用 pystray，本项目改用 Win32 `Shell_NotifyIconW`
- 契约：托盘线程只发事件，不碰 `Controller`；退出路径只发 `Disconnect`（不是 toggle），不在 `Drop` 里写 HID

## 1. 结构

```rust
pub enum TrayEvent { ShowWindow, ToggleConnection, Quit }
pub struct Tray { /* hwnd, Arc<Mutex<TrayState>>, Receiver<TrayEvent>, JoinHandle */ }

impl Tray {
    pub fn spawn(icon_path: Option<&Path>) -> Option<Tray>; // ready 通道 3 s 超时
    pub fn try_recv(&self) -> Option<TrayEvent>;            // UI 每帧 drain
    pub fn update_state(&self, label: &str, connected: bool);
    pub fn hwnd(&self) -> isize;
    pub fn self_test() -> bool;                             // NIM_ADD → 300 ms → NIM_DELETE
}
```

- 托盘线程：`CreateWindowExW` 一个隐藏窗口（`WS_EX_TOOLWINDOW`，没有 `WS_VISIBLE`）承载回调消息；`WndProc` 用 `GWLP_USERDATA` 取回 `Box<TrayCtx>`（事件 `Sender` + 共享状态），不用全局 static。
- 图标：`NIF_MESSAGE | NIF_ICON | NIF_TIP` + `NIM_SETVERSION(NOTIFYICON_VERSION_4)`；`LoadImageW(LR_LOADFROMFILE)` 读 `.ico`，失败回退 `IDI_APPLICATION`（不 panic）。
- 图标文件：`crates/halo-app/assets/icons/icon.ico`（F19 产物）。`main::tray_icon_path()` 先找 exe 同级 `assets/icons/icon.ico`（打包形态），再回退编译期路径（开发形态）。
- 菜单（右键 `TrackPopupMenu`）：
  1. 显示主窗口
  2. 设备：<detail>（`MF_GRAYED` 禁用，只做文案）
  3. 连接设备 / 断开连接
  4. 分隔线
  5. 退出
- 左键单击 / 双击 → `ShowWindow` 事件；`Tray::drop` 发 `WM_CLOSE` 再 join，避免线程泄漏。

## 2. UI 侧接线（`ui/mod.rs`）

- `poll_tray()` 每帧：先把 `controller.device()` 的快照写回托盘状态（连接中文案），再 drain 事件：
  - `ShowWindow` → `ViewportCommand::Visible(true)` + `Focus`
  - `ToggleConnection` → `controller.toggle_connection()`（语义化入口，协议细节仍在 controller 里）
  - `Quit` → `controller.shutdown()` 再 `ViewportCommand::Close`
- `handle_close_request()`：`input.viewport().close_requested()` 为真时——
  - `settings.window.close_to_tray == true`（默认 true）→ `CancelClose` + `Visible(false)` + 日志「关闭到托盘：窗口已隐藏，设备保持连接（托盘「退出」才断开）」
  - 否则 → `controller.shutdown()`（只断开设备）
- `on_exit`：无论哪条退出路径（关窗口 / 托盘退出 / 系统关闭），都再调一次 `shutdown()`（幂等）并记「退出：eframe 窗口已关闭」。
- `HaloApp::new` 收到 `start_minimized` 时首帧补 `Visible(false)`（eframe 首帧会强制显示一帧，见 F02 §2）。

## 3. 退出契约

`controller.shutdown()`：

```rust
pub fn shutdown(&mut self) {
    if self.shutdown_done { return; }          // 幂等
    self.shutdown_done = true;
    self.device.send(DeviceCommand::Disconnect);      // 只断开，不 toggle
    self.player.send(PlayerCommand::Shutdown);
    self.log_line("[info] 退出：已断开设备（只断开，不发切换命令）");
}
```

- 设备契约里「退出/关设备只 pause」：本项目设备层的 disconnect 就是关 HID 句柄 + 状态回未连接（`halo-device/src/manager.rs` 的 `disconnect()`），没有 pause/toggle 概念；这里不伪造设备结论，也不在 `Drop` 里写 HID。

## 4. 证据

自检（不常驻）：

```text
Tutools-Halo 0.1.0 托盘自检
tray self-test ok
exit=0
```

GUI「关闭到托盘」（`settings.window.close_to_tray` 默认 true，`CloseMainWindow()` 发真实 WM_CLOSE）：

```text
=== log after close
[info] 字体：来源=custom_font_file 文件=C:/Windows/Fonts/msyh.ttc 族名="Microsoft YaHei" 私有注册=true halo-display=true
[info] Tutools-Halo 0.1.0 启动
[info] 已唤醒已有实例：true（第二个实例不建窗口，退出码 0）
[info] 关闭到托盘：窗口已隐藏，设备保持连接（托盘「退出」才断开）
=== procs after close
1
```

GUI「正常退出（close_to_tray=false）」（设备在线时关窗口）：

```text
[info] Tutools-Halo 0.1.0 启动
[info] 字体：使用主题默认字体（...）
[info] 退出：已断开设备（只断开，不发切换命令）
[info] 退出：eframe 窗口已关闭
=== procs after exit
0
```

单测（`cargo test -p halo-win --offline`）：

- `tray_events_are_comparable`
- `icon_data_fills_size_and_tip`（tip 按 UTF-16 code unit 数比较，不是字节数）
- `tray_icon_round_trip_works_on_this_desktop`（`NIM_ADD`/`NIM_DELETE` 真机往返；`HALO_SKIP_TRAY_TEST=1` 可跳过）

## 5. 未验证 / 风险

- 托盘右键菜单的真实点击（显示 / 连接或断开 / 退出）没有 UI 自动化，只验证了「菜单构建成功、图标可增删、事件通道能编译并通过单测」；建议 lead 在真机上点一遍，重点看「连接或断开」是否走 `toggle_connection`。
- 「启动最小化」首帧可能闪现一次（eframe 0.29 强制 `set_visible(true)`），已用首帧补隐藏缓解，未做逐帧录屏验证。
- 托盘图标沿用 F19 生成的 `.ico`；没有做多 DPI 尺寸专项（系统会缩放）。
- 关闭到托盘后若用户从任务栏结束进程，走不到 `on_exit`，设备只能靠 HID 句柄回收 —— 与「必须 `Disconnect`」的契约一致，但不会留下「退出」日志。
