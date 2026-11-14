# F01 — 单实例与唤醒

- 状态：完成（halo-win 单测覆盖 acquire / 唤醒；GUI 双进程真机取证通过：第二进程 230 ms 退出码 0、进程数保持 1、日志出现「已唤醒」）
- 影响范围：
  - 重写 `crates/halo-win/src/single_instance.rs`（约 90 行，含 2 个单测）
  - `crates/halo-app/src/main.rs`：GUI 模式启动前占互斥量，拿不到就唤醒已有实例并 `return`（退出码 0，不建窗口）
- 对照：`docs/RUN_PLAN.md` 的 F01 验收口径（单实例 + 唤醒 + 唤醒后前台可见）
- 契约：第二个实例绝不再建窗口，也不做设备 HID 操作；唤醒失败也要安静退出 0

## 1. 语义

```rust
pub const SINGLE_INSTANCE_MUTEX: &str = "Local\\Tutools-Halo-D71D6C6A-4E7B-4B3F-9A21-6F0E7E0F1C58"; // halo-core/src/lib.rs

pub struct SingleInstanceGuard { /* HANDLE */ }
impl SingleInstanceGuard {
    pub fn acquire() -> Option<Self>;              // CreateMutexW + GetLastError()==ERROR_ALREADY_EXISTS
    pub fn acquire_named(name: &str) -> Option<Self>; // 单测用唯一名，避免和真实例打架
    pub fn wake_existing() -> bool;                // = wake_window(MAIN_WINDOW_TITLE)
    pub fn wake_window(title: &str) -> bool;       // FindWindowW + ShowWindow(SW_RESTORE) + SetForegroundWindow
}
impl Drop for SingleInstanceGuard { /* CloseHandle */ }
```

- 互斥量用 `Local\` 前缀（同会话内单实例，不跨 RDP 会话串扰）。
- `acquire()` 的守卫必须活到进程结束；`main` 里绑定为 `let _instance_guard = ...`，作用域覆盖整个 GUI 生命周期。
- 唤醒带重试：`FindWindowW` 每 30 ms 一次、最多 10 次（共 300 ms）。第二个实例可能比第一个实例的窗口更早启动，不可只探一次。
- 唤醒实现只用 `ShowWindow(SW_RESTORE) + SetForegroundWindow`，不引入自定义注册消息，避免「消息发出时窗口还没建」的时序坑。
- 无窗口模式（`--self-test` / `--player-self-test` / `--lyric-self-test` / `--tray-self-test` / `--startup-self-test` / `--diagnose`）都在 `acquire()` 之前就 return/exit，所以自检不会被常驻实例挡住，也不会抢互斥量。

## 2. 证据

双进程真机（同一台机器、同一个 `--data-dir`）：

```text
=== procs before
1
second exit=0 elapsed_ms=230
=== second stdout
（空：第二个实例不打印、不建窗口）
=== procs after second
1
=== wake log
[info] 已唤醒已有实例：true（第二个实例不建窗口，退出码 0）
```

- 第二进程从启动到退出 230 ms（< 1 s 验收线），退出码 0。
- 进程数 `1 → 1`：没有第二个窗口/进程留下。
- 第一进程日志多出一行「已唤醒已有实例：true」，与「第二个实例确实走了唤醒分支」互为证据。

单测（`cargo test -p halo-win --offline`）：

- `second_acquire_reports_already_running`：先 `acquire_named` 拿住一个唯一名，再 `acquire_named` 同一个名字必须返回 `None`。
- `wake_window_returns_false_without_a_matching_window`：不存在的标题必须返回 `false`（不 panic、不卡死）。

## 3. 未验证 / 风险

- **托盘隐藏状态下的唤醒未实测**：窗口被 `ViewportCommand::Visible(false)` 隐藏后，`ShowWindow(SW_RESTORE)` 是否恢复可见没有在真机上点验；当前兜底是托盘菜单「显示主窗口」。
- 唤醒依赖窗口标题 `halo_core::MAIN_WINDOW_TITLE`；将来若改标题，`FindWindowW` 会静默失效，需要同步改常量或改成自定义窗口类查找。
- 第二个实例退出码 0 是「正常退出」的同义；lead 侧若想区分「已唤醒」，只能看第一进程日志。
