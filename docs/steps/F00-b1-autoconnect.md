# F00 — 启动自动连接（B1）与设计最小窗口尺寸

- 状态：**代码完成、单测 10/10、真机两次启动取证完成；仓库门禁受 `ui/**` 并发改动阻塞**（§6）
- 影响范围：`crates/halo-app/src/device_worker.rs`、`controller.rs`、`main.rs`（+492/−27）
- 对照：`docs/DECISIONS.md` 的 B1 条目、`crates/halo-core/src/device_identity.rs`

## 1. 现象与根因

设置里 `device.auto_connect=true`，启动后概览页却一直「离线」，点连接报
「没有找到所选音响，请重新扫描」，而设备一直插着（花再 Halo 2026 款 · 37350A）。
根因是**持久化的 id 与当前枚举出来的 id 不是同一种写法**：

| 来源 | 值 |
|---|---|
| `settings.json`（早期按序列号生成） | `2D99:A160:serial:415035453737350A` |
| 当前 hidapi 枚举（读不到序列号，退化成 path） | `2D99:A160:path:5c5c3f5c…307d` |

`device_identity.rs::selection_id` 的规则是「有序列号就 `{VID:04X}:{PID:04X}:serial:<percent_encode(serial)>`，
否则 `…:path:<path 的 UTF-8 十六进制>`」。B1 这台机器的序列号某次枚举里读不到，
id 从 `serial:` 变成 `path:`，两个字符串再也不会相等。HEAD 的两段行为把「一次不匹配」
变成「永远不匹配」：

- `device_worker.rs:374-390`（HEAD）：`connect` 只做字符串精确匹配，未命中就 `fail_no_candidates()` + `Err("没有找到所选音响，请重新扫描")`。
- `controller.rs:91-101`（HEAD）：`autoconnect` 只发 `Connect(remembered)`，**不记日志、也不回写**，每次启动重复同一次失败。

## 2. 方案

### 2.1 回退链 `resolve_selection`（`device_worker.rs:137`）

| 分支 | 条件 | 结果 |
|---|---|---|
| a | 与持久化 id 完全相等 | `Exact`，连 |
| b | 同 `VID:PID` 只有一台候选 | `UniquePrefix`，连（B1 现场走这条） |
| c | 同型号多台，序列号/标签只为其中一台作证 | `SerialHit`，连 |
| d | 同型号多台且分不清（0 或 ≥2 台命中） | `Ambiguous`，**不连** |
| — | 没有候选对得上 | `NotFound` |

`DeviceSelection` 还带 `index()` 与 `failure_message()`（`Ambiguous` →「找到 N 台同型号
音响，请在概览页选择」；`NotFound` →「没有找到所选音响，请重新扫描」）。`DevicePool::connect`
只枚举一次，把 failure_message 写进 `snapshot.detail_text` 再 `Err`，所以「为什么连不上」看得见。

### 2.2 为什么宁可不连、为什么最短 4 字符

同型号两台时随手挑一台，可能把用户在这一台上调的音量/灯效写到隔壁那台，而两台回读都
「正常」—— 用户没有任何线索发现串台。所以分不清就停下来，把候选留在快照里让人选；回退链
只解决「同一台设备换了 id 写法」，不解决「哪一台是人想要的那台」。`IDENTITY_HINT_MIN_LEN = 4`
（`:79`）：太短的串（例如序列号只剩 `A`）会把每台候选都算成命中，把「分不清」变成
「都能匹配」—— 宁可放弃回退也不靠短串猜。`identity_matches` 另外做 trim、大小写不敏感、
双向子串（序列号可能是标签的子串，反之亦然）。

### 2.3 三种历史尾巴 `serial_hints`（`:219`）

`:serial:` 后面历史上出现过三种写法，全部解出来当 hint：① 现在的 `percent_encode(serial)`；
② 早期的 UTF-8 字节十六进制（`415035453737350A` → `AP5E775\n`）；③ 原样未编码的序列号。
`hex_decode`（`:185`）与 `percent_decode`（`:198`）都是纯函数，解不出来返回 `None`，不 panic。

### 2.4 回写 + 去抖 `settle_connection`（`controller.rs:359`）

- `poll_device` 每次轮询后调 `settle_connection`；只有 `connected` 且
  `selected != last_connection` 才动作 —— **不是每帧写盘**。
- 身份变了才写 `settings.device.selection_id` + `save_settings()`，并落一行「已回写（旧 -> 新）」；
  第二次启动走精确匹配，只记「selection_id=…」，不写盘。
- `last_error_seen` 把设备侧错误去重落盘一次；`log_file` 是 `RollingFile`，指向
  `<data_dir>/logs/halo.log`（由 `SettingsStore::path()` 反推，与 `main.rs:173` 同一文件，
  `append` 每次重开句柄，多实例安全）。

## 3. 改动清单

| 文件 | 内容 |
|---|---|
| `device_worker.rs` | `vid_pid_prefix`:85、`DeviceSelection`:97（`index`:113/`failure_message`:121）、`resolve_selection`:137、`hex_decode`:185、`percent_decode`:198、`serial_hints`:219、`identity_matches`:237、`DevicePool::connect`:561（单次枚举→回退链→失败文案进快照）、`device_entries`:669（`scan`/`connect` 共用）、`finish_connect` 返回值补 `let _ =` |
| `controller.rs` | 字段 `log_file`:62/`last_connection`:65/`last_error_seen`:67、初始化:84、`autoconnect` 先记日志:113、`poll_device` 调 `settle_connection`:175、`settle_connection`:359、`log_line`:404、`log_file_path`:430 |
| `main.rs` | `MIN_WINDOW_WIDTH=1040`:321、`MIN_WINDOW_HEIGHT=680`:322、`initial_window_size`:326（删掉 `settings_width`）、`NativeOptions`:198-199；初始尺寸仍取 `settings.window`（默认 1280×820），只是各 `max` 最小值 |

未触碰 `ui/**`，未新增依赖，未改 Cargo 文件。

## 4. 测试（10 条，全在 `device_worker.rs::tests`）

| 分支/关注点 | 用例 |
|---|---|
| a 精确匹配 | `resolve_prefers_exact_match` |
| b 唯一前缀 | `resolve_falls_back_to_unique_prefix` |
| c 序列号命中 | `resolve_picks_the_only_serial_hit` |
| c percent 编码尾巴 | `resolve_matches_percent_encoded_serial` |
| c 三种尾巴解析 | `serial_hints_accept_hex_and_plain_tails` |
| d 两台同型号拒绝连接 | `resolve_refuses_to_connect_two_same_model_devices` |
| d 两台都「命中」也拒绝 | `resolve_refuses_when_two_candidates_share_the_serial` |
| 空/未命中 | `resolve_reports_not_found` |
| 回写后 id 稳定 | `resolved_id_is_stable_after_writeback` |
| 前缀解析 | `vid_pid_prefix_needs_two_components` |

真工作树现状：`cargo test -p halo-app --offline` → `running 15 tests`、`14 passed; 1 failed`；
我的 10 条全 `ok`，唯一失败是 `ui::theme::tests::contrast_tokens_stay_in_night_console_range`
（`ui/theme.rs`，属 `ui/**` 重写）。在「HEAD 的 `ui/**` + 这 3 个文件」的独立树里：

```
running 10 tests ... test result: ok. 10 passed; 0 failed
cargo clippy -p halo-app --all-targets --offline -- -D warnings   → exit 0（0 warning）
cargo build  -p halo-app --offline                                → exit 0
```

## 5. 真机证据

设备：花再 Halo 2026 款（`2D99:A160`，序列号 …37350A），音量全程 0，未改灯效、未发文字。
运行：`target/debug/halo.exe`（真工作树 05:16:35 构建）+ `--data-dir D:\tmp\halo-ev`（该目录的
`settings.json` 是改动前文件的逐字节副本）。

**为什么用 `--data-dir`**：`ui-settings` 子代理同时反复启动它自己 `_qa_settings` 树里的
`halo.exe` 并共用默认数据目录 —— 现场出现过 2–3 个并发实例，默认 `settings.json` 被写了两次
（05:20:07、05:28:08），默认目录取证会被污染。`--data-dir` 只换目录，代码路径与设置内容完全一致。

第一次启动（`D:\tmp\halo-ev\logs\halo.log` 第 1–3 行）：

```
[info] Tutools-Halo 启动
[info] 自动连接：selection_id=2D99:A160:serial:415035453737350A
[info] 已连接 花再 Halo 2026 款 · 37350A；selection_id 已回写（2D99:A160:serial:415035453737350A -> 2D99:A160:path:5c5c3f5c…307d）
```

第二次启动（第 4–6 行，配置未动）：

```
[info] Tutools-Halo 启动
[info] 自动连接：selection_id=2D99:A160:path:5c5c3f5c…307d
[info] 已连接 花再 Halo 2026 款 · 37350A；selection_id=2D99:A160:path:5c5c3f5c…307d
```

| 时点 | `selection_id` | 字节数 | mtime |
|---|---|---|---|
| 改动前（备份） | `2D99:A160:serial:415035453737350A` | 1141 | — |
| 第一次启动后 | `2D99:A160:path:5c5c…307d` | 1376 | 05:29:52 |
| 第二次启动前后 | 不变 | 1376 | 05:29:52.730641600（**前后一致，未写盘**） |

另外 04:55/04:56 用「HEAD `ui/**` + 这 3 个文件」的 exe 在**默认数据目录**跑过同样两轮
（B1 自然发生），结论一致：第一次回写为 `path:` 形式，第二次精确命中、mtime 不变；备份在
`/tmp/settings.before-b1.json`，证据目录留在 `D:\tmp\halo-ev`。**用户侧验证**：普通双击启动后
看 `<data_dir>\logs\halo.log` —— 首次应有「已回写（…serial:… -> …path:…）」，之后每次只有
`selection_id=…path:…`；若出现「找到 N 台同型号音响，请在概览页选择」，说明现场确有两台同型号。

## 6. 未验证项 / 风险

1. **c/d 分支只有单测**：手上只有一台同型号音响，多台现场造不出来；d 的文案与候选列表在真实
   UI 上的呈现没看过。
2. **1040×680 只有代码**：没做运行时拖拽验证（真工作树 `ui/**` 处于半成品）；初始尺寸仍取
   `settings.window`（1280×820）。
3. **`[warn] 设备：歌词下发失败：设备不支持所选文字布局`**：`text_layout=center` 时仍有歌词
   下发尝试，`halo-device/src/text_channel.rs:24` 的 `route()` 在发帧之前就返回
   `UnsupportedTextLayout`，**没有写任何帧到设备**。这条 warn 是本次新增的落盘日志显式打出来的，
   不是新引入的错误。
4. **`cargo clippy … -D warnings` 目前失败**，原因不属本次改动：`ui/widgets.rs` 的 `1.0`
   字面量 f32 fallback；`ui/**` 重写删掉了 `select_preset` 的唯一调用点 →
   `controller.rs:350`/`device_worker.rs:291` 两条 dead-code。两个符号 HEAD 就有、HEAD 的 UI
   会调用，所以 HEAD 下 clippy 为 0 —— 是跨代理收口问题（§7）。
5. **`save_settings()` 整份重写**：首次回写会补齐旧文件缺的 default 字段
   （`lyrics.sync_enabled`、`text.terminate_conflict_players`），`settings.json` 会多两行，属预期。
6. **取证沙箱坑**：在工作区内 workdir 用相对路径启动 GUI 时，进程对 `%LOCALAPPDATA%`/`D:\tmp`
   的写入会被静默拒绝（表现为连启动日志都不写）；把 exe 放到工作区外或用 `--data-dir` 即可。

## 7. 给调度的两条建议

1. **`text_layout=center` 的歌词下发**：要么在 `center` 布局下不再投递（`route` 之前短路），
   要么把这条 warn 降成一次性提示。它现在每次启动都出现，会稀释「启动即离线」这类真问题的
   信号 —— 建议单开一项，不要塞进 B1。
2. **`select_preset` 的去留**：`ui/**` 重写删了唯一调用点，直接让 `clippy -D warnings` 变红。
   要么恢复设置页的灯效预设入口（对齐原版语义），要么把 `controller.select_preset` +
   `DeviceCommand::SelectPreset` 及其分支三处一起删掉 —— 不要只加 `#[allow(dead_code)]`。

## 8. 2026-11-15 13:25 补验：1040×680 最小尺寸

- 方法：`scripts/capture-pages.ps1` 新增 `HALO_CAPTURE_SIZES`（CSV，如 `1040x680`），窗口按
  `GetDpiForWindow/96` 放大到物理 1300×850，再 PrintWindow；不是拖拽，但走的是同一个
  `SetWindowPos` + `WM_SIZE` 路径。
- 结果：七页在 1040×680 下左右页边距对称、无横向裁切；底部内容进入纵向滚动（概览设备卡按钮行、
  设置外观组在视口下缘被截断，可滚动）。产物 `docs/ui/{overview,audio,lyrics,screen,lighting,settings,logs}-1040.png`。
- 仍未验证：真实鼠标拖拽到最小尺寸的过程（本次是程序化 SetWindowPos）。
