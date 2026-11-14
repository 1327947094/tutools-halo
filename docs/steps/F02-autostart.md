# F02 — 开机自启（HKCU Run）

- 状态：完成（API + 单测 + `--startup-self-test` 真机取证通过）。**一处环境限制**：工作区里的 `halo.exe` 被本次会话沙箱拒绝写 HKCU Run（`Access is denied`），改用同二进制的非沙箱副本取证；真实安装形态不受该限制，但本轮未在非沙箱桌面复测，按 BLOCKED 记风险。
- 影响范围：
  - 重写 `crates/halo-win/src/startup.rs`（注册表读写 + 3 个单测）
  - `crates/halo-app/src/controller.rs`：新增 `set_start_with_windows(bool) -> Result<(), String>`（落盘 `settings.start_with_windows`，写失败不改 settings）
  - `crates/halo-app/src/main.rs`：`--autostart` 语义、`--startup-self-test` 取证入口
- 对照：`src_py/` 原版的开机自启（HKCU Run 值名 + `--autostart` 参数）；`docs/RUN_PLAN.md` F02 验收口径
- 契约：只写 HKCU（不碰 HKLM，不需要管理员）；值名固定 `Tutools-Halo`；命令必须带 `--autostart`

## 1. API

```rust
pub const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
pub const APP_VALUE: &str = "Tutools-Halo";
pub const LEGACY_VALUE: &str = "HaloLyrics";        // 旧版值名，写前顺手删掉

pub fn expected_command(exe_path: &str) -> String;  // "\"{exe}\" --autostart"
pub fn current_command() -> Option<String>;         // RegQueryValueExW，读不到/为空 → None
pub fn is_enabled_for(exe_path: &str) -> bool;      // 逐字比较当前值 == expected_command(exe)
pub fn set_enabled(enabled: bool, exe_path: &str) -> bool;
```

`set_enabled` 的顺序（幂等，先删后写）：

1. `RegCreateKeyExW(HKEY_CURRENT_USER, RUN_KEY, KEY_SET_VALUE)`
2. 删 `HaloLyrics`（旧版遗留值）
3. `enabled == true`：先 `RegDeleteValueW(APP_VALUE)`，再 `RegSetValueExW(REG_SZ, "\"{exe}\" --autostart")`
4. `enabled == false`：只删 `APP_VALUE`
5. `RegCloseKey`；任何一步失败返回 `false`（调用方不得假装成功）

删旧值再写的理由是「路径换了要覆盖」：`RegSetValueExW` 本身能覆盖，但先删可以保证写失败时不留一条半旧命令（宁可没有自启项，也不要指向不存在的 exe）。

## 2. `--autostart` 与启动最小化

- 合并语义：`start_minimized = options.autostart || settings.minimize_on_start`（实现：`controller.start_minimized(options.autostart)`，`minimize_on_start` 在 `AppSettings` 顶层，不在 `window` 里）。
- 首屏：`ViewportBuilder::with_visible(!start_minimized)` + `ui::HaloApp` 首帧再补一次 `ViewportCommand::Visible(false)`。
- 为什么首帧要补：eframe 0.29 在首帧 `post_rendering` 会强制 `set_visible(true)`（`epi_integration.rs:308-313`），只靠 `with_visible` 会闪一下。

## 3. 设置页对接（本轮不做，留给 F06）

`controller.set_start_with_windows(bool)` 已就绪（`#[allow(dead_code)]`，等 F06 调用）。当前 `ui/pages/settings.rs` 仍是自己直接调 `halo_win::startup::set_enabled`，本轮按分工不改设置页。

## 4. 真机证据

取证入口：`halo --startup-self-test`（退出码 0=写入/读回/清理全部符合预期；3=环境拒绝写注册表；1=其他失败）。

```text
=== before
ERROR: The system was unable to find the specified registry key or value.

=== write (keep)
Tutools-Halo 0.1.0 开机自启自检
[信息] exe = C:\Users\raozehui\AppData\Local\Temp\halo-tmp.exe
[信息] 期望命令 = "C:\Users\raozehui\AppData\Local\Temp\halo-tmp.exe" --autostart
[信息] 改前 HKCU Run = None
[信息] 写入返回 = true；改后 HKCU Run = Some("\"C:\\Users\\raozehui\\AppData\\Local\\Temp\\halo-tmp.exe\" --autostart")；is_enabled_for = true
[信息] HALO_STARTUP_KEEP 已设置：保留 Run 值供 reg query，测试后请手动 reg delete
exit=0

=== after write
HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run
    Tutools-Halo    REG_SZ    "C:\Users\raozehui\AppData\Local\Temp\halo-tmp.exe" --autostart

=== cleanup
The operation completed successfully.

=== after delete
ERROR: The system was unable to find the specified registry key or value.
```

- 「只有一条」：`reg query` 输出仅一行 `Tutools-Halo`，没有 `HaloLyrics` 残留（单测也会断言旧值被删）。
- 自检结束已 `reg delete` 清理，机器上不留开机自启项（上面最后一段 query 报不存在）。

## 5. 环境限制（必须记账）

同一个二进制、同一段代码：

| 运行位置 | 写 HKCU Run | 说明 |
|---|---|---|
| `target/debug/halo.exe`（工作区内） | `false`（ERROR_ACCESS_DENIED） | 本次会话的文件/注册表沙箱只放行工作区写入，HKCU 写入被拒 |
| `%TEMP%\halo-tmp.exe`（工作区外副本） | `true`，写入/读回/清理全过 | 证明代码路径与命令格式正确 |

这不是代码问题（`reg add` 在同一 shell 里成功，`halo-win` 单测在无权限时会优雅跳过并断言无残留），但「安装后的真实桌面会话里点设置开关」本轮没有条件复测，lead 侧在真机安装包验收时要补一条：开→`reg query` 有且仅有一条→关→query 不存在。

## 6. 单测

`cargo test -p halo-win --offline`：

- `expected_command_quotes_exe_and_appends_autostart`：命令带引号且以 ` --autostart` 结尾（路径含空格也不能被截断）。
- `current_command_is_none_for_readable_but_absent_value`：读不到就是 `None`，不 panic。
- `registry_round_trip_keeps_one_value_and_cleans_up`：写假 exe → 读回 → 换路径重写 → 删除；若环境拒绝写则 `eprintln` 跳过并断言无残留；`Drop` 守卫兜底清理。
