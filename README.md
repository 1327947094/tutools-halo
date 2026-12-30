# Tutools-Halo（Rust 重写版）

Per-PID 收敛的原生 Windows 桌面程序，用于控制 **PixelBar Pro（PID `0xA160` = 41312 /「花再 Halo 2026 款」）**。

本仓库是 `docs/RUST_REWRITE_PLAN.md` 的落地实现，位于工作区 `new app/` 目录下。

## 随电脑关机熄灯和自启亮屏

先在概览页连接一次音响，再在设置中开启“开机自启”和“自动连接上一个音响”。登录 Windows 后，软件自启并首次连上音响时会打开灯光、显示时钟。若 USB 设备尚未就绪，自动重连成功后也会执行一次。之后拔插重连不会再次切换画面。

关机或重启时，请保持软件在托盘运行且音响已连接。收到 Windows 确认关机的通知后，软件会尝试关闭灯光、关闭歌词层，并用纯黑画面模拟熄屏。屏幕仍可能通电。取消关机、注销和普通退出不会触发此操作。突然断电或 USB 提前断开时无法保证指令送达。

## 启动时同步音响时间

首次使用时，在概览页选中音响并连接。开启设置里的“自动连接上一个音响”后，下次启动会在连接成功后自动校时。手动连接和 USB 断线重连成功后也会校时，无需启动 TempoHub。刷新设备状态不会重复校时。

概览页显示“时钟已同步”表示音响已确认。显示“校时未确认”时，其他设备功能仍可使用。没有声明校时能力的设备会跳过写入。命令行自检不会自动校时。

程序先查询 EC `0xD8` 能力，再按 B20、B21、B26 的优先顺序选择 Unix 秒、电脑本地时分秒或本地年月日时分秒。EC `0x77` 回执为 1 时确认成功，仅在设备明确返回 2 时重新取时并再发一次。

## 当前状态（2026-11-15）

- 门禁：`cargo test --workspace --offline` 454 passed / 16 ignored；`cargo clippy --workspace --all-targets --offline -- -D warnings` 全绿。
- UI：Night Console 七页，三档截图见 `docs/ui/*-{1100,1280,1440}.png`，二轮审计 26/35、禁用套路 0（`docs/ui/AUDIT-after.md`）。
- 功能：单实例/自启/托盘/字体/日志、封面、手选 LRC、GB18030、场景网格与本地导入、CM_ED03 守卫式下发、五个播放器、发布资源与 Inno Setup 脚本、概览控制中心（三卡自适应/无滚动）、播放器图标（本机 exe 提取）、QQ 本地 QRC 歌词、歌词下发延迟（0.9 s→约 0.04 s）。
- 总览与遗留：`docs/FINAL_SUMMARY.md`；验收证据：`docs/steps/F21-acceptance.md`；环境限制：`docs/BLOCKERS.md`（B-ENV-1/2/3）。

## 决策（已确认）

| # | 决策点 | 采用 |
|---|---|---|
| 范围 | 本轮实现 | **M0–M6 + F00–F29**：协议/设备/播放器/场景、Night Console 七页 UI、概览控制中心、托盘与自启、字体与日志、播放器图标、QQ QRC 歌词、运行时三修、音量/音效与歌词下发延迟修复、隐藏托盘退出与原生文字回时钟、发布与安装脚本 |
| D1 | GUI 框架 | egui / eframe（自绘玻璃与极光卡片） |
| D2 | 播放器范围 | 已落 demo / lxmusic / windows + 网易云 / QQ / 酷狗 / 酷我 / 汽水；QQ 有真机证据，其余至少 fixture |
| D3 | 强杀冲突播放器 | 保留但**默认关闭**，设置页显式勾选 |
| D6 | 数据兼容 | 允许新版重写格式（不做 v1→v5 逐字节迁移链） |
| D7 | CLI | 重新设计（子命令 + `--page` / `--data-dir` / `--autostart` / `--demo` / `--diagnose` / `--version`） |
| D8 | 打包 | exe + 资源目录 + Inno Setup |
| D9 | 文案 | 全中文硬编码 |

## 目录结构

```
tutools-halo/
├─ Cargo.toml                 # workspace
└─ crates/
   ├─ halo-core/              # 纯逻辑，无 Win32，可在 Linux CI 跑
   │  ├─ src/protocol/        # 帧编解码、命令构造、响应解析、壁纸、像素图
   │  ├─ src/lyrics/          # LRC 解析、播放时钟、本地匹配
   │  ├─ src/audio.rs         # 音量/音效/固件响应解析（原版中文报错逐条对齐）
   │  ├─ src/device_identity.rs # selection_id / stable_id 设备身份
   │  ├─ src/config.rs        # 设置模型、归一化、原子读写
   │  └─ src/scene_restore.rs # 场景持久化（键集精确校验）
   ├─ halo-win/               # Win32 薄封装（DPI/HID/枚举/字体/图标/自启/单实例）
   │  ├─ src/hid_native.rs    # SetupAPI 枚举 + Overlapped 读写
   │  └─ src/enumerate.rs     # 全部 HID → 诊断行 → 候选过滤
   ├─ halo-device/            # 传输、状态机、文本通道、场景、假后端
   │  ├─ src/io_thread.rs     # 单 IO 线程 + oneshot deadline（超时不重发）
   │  ├─ src/device_context.rs # 28 字段 per-device 上下文
   │  └─ src/reconnect.rs     # 自动重连（最小 0.5 s）
   ├─ halo-players/           # 播放器适配器（契约 #1：pause 不得用 toggle 冒充）
   ├─ halo-services/          # 日志滚动、分发开关（无任何联网更新）
   └─ halo-app/               # 可执行文件 halo.exe（CLI + 7 个页面）
```

## 构建与测试

```bash
cd "new app/tutools-halo"
cargo build --offline          # 本机依赖已缓存
cargo test --workspace --offline
cargo clippy --workspace --all-targets --offline -- -D warnings
cargo run --bin halo -- --demo # 打开空窗口
cargo run --bin halo -- --diagnose   # 库层自检：枚举 + 固件/音量/灯光读取
cargo run --bin halo -- --self-test  # 接线自检：走 GUI 用的 DeviceClient 全流程
cargo test -p halo-win --offline -- --ignored hardware_probe  # 真机最小回路
cargo test -p halo-device --offline --test hardware_acceptance -- --ignored --test-threads=1  # 真机验收
```

> 上面的命令一律带 `--offline`：本机已缓存全部依赖，**沙箱内即可完成**（见下两节）。
> 需要新增依赖时，那 1~2 条命令必须申请系统环境执行 —— 沙箱里 HTTPS 不可用。

### 沙箱环境下 HTTPS 不可用 —— 新增依赖必须申请系统环境

DSH 在 Windows 上用 `CreateRestrictedToken` + `TokenIntegrityLevel=Low` 造沙箱进程。
这个受限令牌让 LSA/SSPI 建不出客户端安全上下文，Schannel 连 `AcquireCredentialsHandle` 都过不去，
于是 **HTTP 通、HTTPS 一律失败**：

| 环境 | `curl http://…` | `curl https://…` | `cargo add` 新依赖 |
|---|---|---|---|
| 沙箱（默认） | 200 | `000` / `SEC_E_NO_CREDENTIALS (0x8009030e)` | 失败 |
| 系统（`danger-full-access`） | 200 | 200 | **成功** |

这是**沙箱后端的令牌问题，不是本机网络或证书问题**——同一台机、同一账号在系统环境下 crates.io 索引与下载都正常。
详细取证见 `C:\Users\raozehui\Documents\deepseek-harness\default-workspace\schannel-sandbox-report.md`。

**结论与做法**：

1. 日常编译、测试、clippy 全部用 `--offline`，沙箱内即可完成；
2. **一旦需要拉新 crate（`cargo add` / 改 `Cargo.toml` 的版本约束 / 清缓存重下），必须申请系统环境**执行那一两条命令，
   申请理由写「沙箱令牌导致 Schannel 无法建 TLS 客户端凭证，需在系统环境拉取依赖」；
3. 不要为此改注册表、重装证书或重置 Crypto 目录——系统侧 Schannel、证书库、CSP、服务全部正常，改了只会让机器不一致。

> 实测（2026-11-15）：系统环境下 `cargo add ureq` 成功更新索引并锁定 42 个包，`cargo build` 随后编译通过。
> 也就是说计划 §2.3 里 hidapi / ureq / heed / tray-icon 这批依赖**并非拿不到，只是不能在沙箱内拿**。

### 依赖获取：日常用本机缓存，拉新依赖走系统环境

依赖不在仓库里（**没有 vendor 目录**）。本机 `~/.cargo/registry` 已缓存全部依赖，
所以日常 `cargo build/test/clippy --offline` 在沙箱内即可完成，速度也最快。

**需要拉新依赖时**（`cargo add`、升版本、换机器、清过缓存）：

1. 在**系统环境**执行 1~2 条命令，例如 `cargo add <crate>`；
2. 申请理由写「沙箱令牌导致 Schannel 无法建 TLS 客户端凭证，需在系统环境拉取依赖」；
3. 回到沙箱继续用 `--offline` 构建（依赖已进本机缓存）。

> **为什么不用 `cargo vendor`**：试过，288 个包 555 MB，是源码本体（~796 KB）的 700 倍，
> 而且源替换生效后 `cargo add` 会直接失败，得来回改名配置。换来的「无网即建」在本机并不需要
> —— 缓存本来就在。**代价大于收益，已回退。**
>
> 如果将来要交付到无网机器：那是另一件事，做法是 `cargo fetch` 预取到目标机、
> 或在有网机器 `cargo vendor` 后整包拷过去，而不是把这个仓库常年背着 555 MB。

> `--diagnose` 会先无条件列出**全部** HID collection 的诊断行，再列过滤后的候选，
> 最后连上第一台候选读一次固件/音量/灯光。诊断列表一定比下拉框条目多。
> `hardware_probe` 是 `#[ignore]` 的，无设备机器上不会进 CI 门禁。

> 注意：本仓库的编辑工具会保留原文件的修改时间。内容改过但 mtime 没变时，cargo 的增量判断可能跳过重编译，表现为「单独 `-p` 跑通过、`--workspace` 报旧的编译错误」。遇到这种不一致，先 `touch` 相关源文件再重跑。

### 测试分布（163 个用例 + 8 个真机 `#[ignore]`）

| 文件 | 用例数 | 覆盖 |
|---|---|---|
| `halo-core/tests/protocol_golden.rs` | 14 | 第一批 6 个命令码的金标准帧 |
| `halo-core/tests/protocol_m1_full.rs` | 34 | 15 个命令码全覆盖、4 种响应形态、往返性质、边界与拒绝 |
| `halo-core/tests/config_and_scene.rs` | 10 | 设置归一化、损坏文件备份、场景键集校验 |
| `halo-core/tests/lyrics_and_clock.rs` | 8 | LRC 解析、播放时钟外推与回退 |
| `halo-core/src/audio.rs`（单测） | 5 | 音量取**末字节**、0/16 边界、音效空包与未知值、固件必须 3 段 |
| `halo-core/src/device_identity.rs`（单测） | 5 | `quote(safe="")`、有序列号时换口身份不变 |
| `halo-device/src/io_thread.rs`（单测） | 6 | 超时**不重发**、串行化、shutdown 快速失败、IO 错误不等于超时 |
| `halo-device/src/manager.rs`（单测） | 9 | 5 态文案、防重入、代次取消、冷却清零、array 断言、型号守卫 |
| `halo-device/src/device_context.rs`（单测） | 5 | 28 字段按 `selection_id` 隔离、切换不串台 |
| `halo-device/src/reconnect.rs`（单测） | 3 | 最小 0.5 s、`stop` 立即返回、NaN/∞ 不 panic |
| `halo-device/tests/m2_connection.rs` | 10 | M2 全流程走假后端：连接→音量→音效→固件→灯光→断开 |
| `halo-device/tests/replay_and_channels.rs` | 19 | 假后端回放、文本通道分流与冷却、场景型号守卫、传输层 |
| `halo-device/src/screen_capture.rs`（单测） | 8 | 首屏捕获单次语义、等待唤醒/超时、恢复路径选择、写组回验 |
| `halo-device/tests/m3_screen_and_text.rs` | 17 | 屏幕捕获缓存与失败收尾、恢复退化、文字通道编排、双通道冷却、型号守卫不发帧、上下文隔离 |
| `halo-win/tests/enumeration.rs` | 13 | 三处白名单、候选排序去重、MockHid 0/1/多台、display_label 四分支 |
| `halo-win/src/win_util.rs`（单测） | 4 | `&mi_XX` 接口号按**十六进制**解析、缺失返回 -1 |
| `halo-win/tests/hardware_probe.rs` | 1（`#[ignore]`） | 真机：枚举→连接→读音量/固件 |
| `halo-device/tests/m6_lighting.rs` | 7 | 亮度百分比→档位、写+回读顺序、型号守卫不发帧、回显不污染查询、A106 三档表 |
| `halo-device/src/io_thread.rs`（单测） | 7 | 含排空空帧超时不 panic 的回归 |
| `halo-device/tests/hardware_acceptance.rs` | 7（`#[ignore]`） | 真机：20 轮句柄零泄漏、写入+回滚、灯光 array、屏幕状态读回、文字上屏+还原、歌词 lane、场景型号守卫 |

## 已实现的行为契约

- 帧格式 `[0x2E,0xAA,proto,cmd,len_hi,len_lo,payload…,checksum]`，`checksum = sum(frame[1..]) & 0xFF`，补齐 64 字节。
- 响应帧接受 `2F BB EC` / `55 BB EC` / `2F AA <proto>` / `AA <proto>` 四种已知形态（可带前导 0 号 report id），校验和失败时回退到 `sum(raw[..off])`，两种算法都不符才报错。
- 15 个命令码（含 `HzScreenQuery = 0x01`，本项目新增 `build_hz_screen_query_report`）全部有固定金标准帧，任一字节改动都会让测试失败。
- 音量 0..16、速度 1..10、亮度 **Pro 10 档（10%～100%，array 32）**。
- 文本通道只由 layout 分流：原生 2 s 冷却，歌词 lane 5 s 冷却；连接成功后无条件清零。
- `CM_ED03` 壁纸分片 52 字节；型号守卫：非 41312 一律 `此型号不受支持` 且不发帧。
- LRC：多时间戳展开、`_fraction_ms` 左对齐补零、offset 只叠加一次、逐词时间戳从行文本中剥离。
- PlaybackClock：750 ms 抖动容差 + 20 ms 单次回退修正 + 暂停直接采信。
- 设置：未知键丢弃、损坏文件改名为 `settings.broken.json`、原子替换写入。
- 场景存储：键集合精确相等、`version = 2 iff 有 selection_id`、base64 标准字母表校验。

### M2 新增（设备连接与基础命令）

- **SetupAPI 枚举**：`SetupDiGetClassDevsW` + `HidD_GetAttributes` / `HidD_GetProductString` / `HidD_GetPreparsedData`+`HidP_GetCaps`；接口号从路径的 `&mi_XX` 按**十六进制**解析（缺失为 -1）。
- **原生 Overlapped 读写**：`CreateFileW(FILE_FLAG_OVERLAPPED)` → `WriteFile`/`ReadFile` → `WaitForSingleObject` + `GetOverlappedResult`，超时走 `CancelIoEx`。两个坑记在案：重叠 IO 必须传 NULL 字节数指针；`windows` crate 把 Win32 码经 `HRESULT::from_win32` 编码（997 → `0x800703E5`），不能直接比数值。
- **单 IO 线程 + oneshot deadline**：普通命令 2 s、场景 90 s 总 / 5 s 单包；**超时绝不重发**（契约 #2）。
- **5 态状态机**：`disconnected/scanning/connecting/connected/error`，文案逐条对齐原版。
- **28 字段 per-device 上下文**：按 `selection_id` 隔离，切换设备不串台；连接成功后冷却无条件清零（契约 #10）。
- **自动重连**。桌面端连接后每 2 秒检查一次 Windows HID 接口列表。接口消失或首次连接失败后，按设置的“重连间隔”（1–60 秒）重试。只有一台设备与原 `selection_id` 完全匹配时才自动重连。没有序列号的设备换 USB 口后可能需要重新选择。概览页与托盘菜单均可停止重连，手动断开后不会继续重试。启动时是否尝试连接由“自动连接上一个音响”单独控制。命令行自检仍只连接一次。
- **音频/固件/灯光命令**：音量取 payload **末字节**（不是首字节）；音效空包与未知值文案逐条对齐；固件必须恰好 3 段；灯光 `array_index` 必须等于机型期望值（Pro=32）。

#### 真机验收（PixelBar Pro / A160 / 序列号末 6 位 37350A）

`cargo test -p halo-device --offline --test hardware_acceptance -- --ignored` 三条全绿：

| 验收 | 实测结果 |
|---|---|
| 拔插 20 次不泄漏句柄 | 基线 94 → 20 轮后 94，**零增长** |
| 写入能改设备状态且可回滚 | 音量 6→8→6、音效 音乐→Game→音乐，回读全部一致 |
| 灯光 array 与 Pro 一致 | `array=32`，当前效果 4，7 组 |

`--diagnose` 另外读到固件 `1.0.1`、音效「音乐」。

#### 写命令回显（M2 真机验收暴露的坑，已修）

设备对**写命令**也会回显，而且回显帧带的是**查询命令码**（`0x67` 的回显是 `0x66`）。
后果：写完再查会把滞后的回显当成答案（实测「写 8 回滚到 6，回读仍然是 8」）。两条修复都在 `halo-device`：

1. `IoHandle::request_matching` 按命令码过滤应答（原版 `_query` 的做法），不是盲读第一帧；
2. 写完立刻 `drain_for(120)` 把回显读掉 —— 因为回显的命令码过滤认不出来。

回归用例：`m2_connection.rs::write_echo_is_filtered_out_of_the_next_query`。

### M3 新增（屏幕与文字通道）

- **屏幕状态**：`query_screen_state`（CM_EE）→ `parse_screen_state`；真机读回 12 字节官方布局后归一化成 9 字节写组。
- **首屏捕获**：`CaptureGate`（`Condvar`）复刻原版 `threading.Event` 语义 —— 只有第一个调用者真正查询设备，并发的第二个等 **1.5 s**，超时也返回。**查询失败同样置 `complete` 并唤醒等待者**，否则等待者会白等满 1.5 s。
- **三条恢复路径**：`restore_screen_state`（重放前把 9 字节写组拼回 canonical 再 `parse_screen_state` 回验，坏数据整条拒绝）/ `restore_initial_screen_state`（无状态时退化为「先恢复歌词、再恢复文字」并返回 `false`）/ `restore_last_screen_state`（重放上次场景）。
- **文本通道**：`send_custom_text`（原生 source-0，静态 16 字 / 滚动 32 字，2 s 冷却）与 `send_lyric_text`（歌词 lane source-0E，5 s 冷却）。分流**只由 layout 决定**，与文本长度无关；两个入口互相拒绝对方的专属布局。
- **冷却语义**：失败只记对应通道的冷却，**不自动切到另一条 lane**（原版语义）；重连后无条件清零（契约 #10）。
- **场景下发**：`apply_scene_resource` 型号守卫在最前 —— 非 41312 一律 `UnsupportedModel` 且**不发任何帧**；Pro 走 `CM_ED03` 壁纸分片。

#### M3 真机验收（PixelBar Pro / A160 / 序列号末 6 位 37350A）

`cargo test -p halo-device --offline --test hardware_acceptance -- --ignored` 四条全绿：

| 验收 | 实测结果 |
|---|---|
| 屏幕状态能读回并可捕获 | `1 条写组 [1,155,124,255,0,1,0,0,255]`，首屏捕获第二次走缓存 |
| 原生文字能上屏且可还原 | 发「HALO M3」成功，未进入冷却，随后重放首屏状态 `Ok(())` |
| 歌词 lane 接受 VerticalSwitch | 下发成功，收尾关闭歌词 `Ok(())` |
| 场景型号守卫在真机上拦得住 | A106 资源被拒 `SceneModelMismatch`，不发帧 |

#### 本轮踩到的坑（已记录）

**编辑工具保留 mtime → cargo 跳过重编译**。现象比 README 原来记的更隐蔽：不是「报旧的编译错误」，而是**测试二进制没重编，跑的是上一版**，表现为「同样的代码，单独跑失败、`touch` 后同一份测试直接通过」。凡是改完源文件跑出与代码不符的失败，先 `touch` 再判断，不要顺着假失败去改代码。

### M6 新增（GUI 接线：设备层真正接到界面上）

在此之前 M2/M3 只被测试和 `--diagnose` 证明过，界面上的按钮全部只改状态文字。本轮把这条链打通：

- **DeviceClient + 设备工作线程**（`halo-app/src/device_worker.rs`）：GUI 线程**永远不持有** `DeviceManager`。
  所有设备命令投递给单条工作线程，GUI 每帧只 `poll` 一次快照。这样一次设备超时（普通命令 2 s、场景 90 s）
  不会卡住任何一帧 —— 计划 §3.2 与风险 R4 的落地形态。
- **快照是纯数据**：`DeviceSnapshot` 带 `status_text` / `detail_text`，文案直接取自 `halo-device` 的 5 态状态机，
  不在 UI 里另写一套。
- **五个页面接真机**：概览（设备卡：扫描/连接/断开/刷新）、音效与音量（真实音量 + 音效模式，写后回读）、
  灯光（6 效果 + 10 档亮度 + 速度 + 颜色 + 开关 + 复位）、屏幕（自定义文字 / 纯色 / 场景网格）。
  数值不再写死：音量来自设备回读，不再是常量 8。
- **亮度换算**：`lighting_brightness_index(array, percent)` 把下拉框的百分比换算成 `build_lighting_report` 要的档位下标（1 起），
  越界百分比取最近档而不是发一帧非法亮度。
- **设备卡补位**：下拉框在「已选设备不在扫描结果里」时用当前 label 补一条，避免重连后空白（计划 §1.5）。

#### 本轮暴露并修掉的真实缺陷

**排空超时把 IO 线程打崩**。`drain_for` 发的是**空 report** 的纯排空请求，但超时错误路径无条件取 `report[3]` 拼命令码，
空帧时直接 panic（`index out of bounds: the len is 0 but the index is 3`），整条 IO 线程当场死掉。
触发条件是写命令后的回显排空正好超时 —— 单元测试与假后端都碰不到，只有真机自检才踩到。
回归：`io_thread::tests::draining_with_empty_report_does_not_panic_on_timeout`。

> 再一次印证 README 原来那条记录：改完源文件跑出与代码不符的失败，先 `touch` 再判断。
> 本轮有三处失败是「测试二进制没重编」造成的假象，不是代码问题。

#### 接线自检（无窗口，可进 CI 之外的冒烟）

```bash
cargo run --bin halo -- --self-test
```

走的是 GUI 实际使用的那条 `DeviceClient` 路径：扫描 → 连接 → 读固件/音量/灯光 → 写音量并回读 → 回滚 → 断开。
实测输出（PixelBar Pro）：固件 `1.0.1`、音量 `6`、音效 `音乐`、灯光 `array=32 效果=4 组数=7`、音量 `6→7→6` 回读一致。
它与 `--diagnose` 的分工是：`--diagnose` 验**库**，`--self-test` 验**接线**。

## hidapi 后端已补回

计划 §2.3 里「hidapi 首选（与原版一致）」这条此前落空：`hidapi` 未进本地缓存，且沙箱环境下拉不到。
按 README「沙箱环境下 HTTPS 不可用」一节的流程在**系统环境**补齐后，本轮把这条接回来了。

- **实现**：`halo-win/src/hid.rs` 的 `HidApiBackend` 从「只会返回失败」的占位换成真后端，
  用 `hidapi 2.6.x` 的 `windows-native` 特性 —— 纯 Rust 绑定 Win32 HID，不引入 C 静态库。
- **优先级恢复**：`create_backend()` 现在 **hidapi 首选、原生 Overlapped 兜底**，与原版一致。
  探测结果在进程首次调用时算一次并缓存，避免拔插设备时后端在两路之间抖动。
- **帧语义两条对齐点**（写错任何一条都会让同一份测试得出不同结论）：
  1. 写**不补 report id** —— hidapi 的 `fill_buffer` 只是拷进 `OutputReportByteLength` 缓冲并尾部补 0；
     我们的帧已补齐 64 字节，按原样写出即可，与原生后端 `WriteFile(Some(report))` 等价。
  2. 读**截断到实际字节数** —— 对齐原生后端 `GetOverlappedResult` 后 `truncate` 的口径。
- **可诊断**：`--diagnose` 现在会打印一行 `HID 后端：hidapi`（或 `win32-overlapped`），
  这是「首选路径真的生效」的直接证据，而不是靠「没看到回退警告」去猜。

#### 实测（PixelBar Pro / A160 / 序列号末 6 位 37350A）

| 项 | 结果 |
|---|---|
| `--diagnose` 后端行 | `HID 后端：hidapi` |
| 真机验收 8 条（7 + probe） | 全绿，走 hidapi 路径 |
| `--self-test` | 固件 `1.0.1`、音量 `6→7→6` 回读一致、灯光 `array=32` |

回归用例新增 3 条（`halo-win/tests/enumeration.rs`）：后端选择在同进程内稳定、
过滤链与后端无关、`HidApiBackend` 未打开时的报错文案。

## M4 主链贯通（播放器 → 歌词流水线 → 设备上屏）

在此之前播放器层只有 `demo` 与契约（`base.rs`），歌词页与概览页显示的是写死的示例文本。
本轮把「放歌 → 歌词逐行写到设备上」这条链真正接起来：

- **三个播放器适配器**：`demo`（自带 LRC 的假播放器）、`lxmusic`（洛雪本地 Open API：
  `/status` + `/lyric-all` + `/play|/pause|/skip-*|/seek`）、`windows`（GSMTC /
  Windows 媒体会话，单线程 WinRT actor）。
- **`LyricPipeline`**（`halo-core/src/lyrics/pipeline.rs`，纯逻辑、无 Win32）：文档优先级
  手选 > 本地目录 > 播放器内嵌 > 空；换歌重置时钟并清待发行；播放器直给行优先
  （`line_index = -1` 哨兵）；暂停时滚动/切换类布局降级 `Center`；持续无歌词 3 s 才请求
  「离开歌词模式」，且只请求一次。
- **`LyricSlot`**（`halo-device/src/lyric_slot.rs`）：单槽 latest-wins。慢写不补发过期行，
  写成功才 `confirm`，失败按 0.5 s 退避并强制下次带布局重发。
- **两条工作线程**：`player_worker`（100 ms 采样 → 流水线 → 覆盖歌词槽）与
  `device_worker`（命令通道 + 250 ms tick，tick 时取槽并 `send_lyric_text`）。
  GUI 每帧只读快照，永远不碰 `DeviceManager`，也永远不等 HID。
- **两个页面接真数据**：概览页播放器卡（标题/歌手/进度可点跳转/三个真按钮 + 歌词预览与
  「已下发到设备」回执）、歌词页（真实时间轴、当前行高亮与自动滚动、来源下拉、布局/颜色/
  延迟/同步联动）。

### 真机验收（PixelBar Pro / A160 / 序列号末 6 位 37350A）

```bash
cargo run --bin halo -- --lyric-self-test            # demo → 流水线 → 单槽 → HID → 还原
cargo run --bin halo -- --player-self-test --player demo
cargo run --bin halo -- --player-self-test --player windows
```

| 命令 | 实测结果 |
|---|---|
| `--lyric-self-test` | 3 行逐行写到设备并回执（`Tutools-Halo 内置演示` → `歌词流水线正在运行` → `当前行会发到灯带屏幕上`），随后 `已还原设备文字`；无冷却、无错误 |
| `--player-self-test --player demo` | 12 s 内推进 3 行，带「下一行」预览 |
| `--player-self-test --player windows` | 直接读到系统当前媒体会话真实曲目（`女鞋 (Live) — 黄子弘凡`） |

### 测试（245 用例 + 8 个真机 `#[ignore]`）

本轮新增 82 条：

| 文件 | 用例 | 覆盖 |
|---|---|---|
| `halo-core/src/playback.rs` | 4 | `PlaybackStatus` 往返、`track_key` 边界不撞键 |
| `halo-core/src/lyrics/pipeline.rs` | 13 | 文档优先级、换歌重置、直给哨兵、暂停降级、3 s 去抖、`reset_track_memory` |
| `halo-players/src/throttle.rs` | 6 | 首次必读、间隔、下限夹取、NaN、`invalidate` 保样本、`clear` |
| `halo-players/src/base.rs` | 4 | 换歌键、快照默认值、`unavailable` 构造、与 core 的 `PlaybackStatus` 同型 |
| `halo-players/src/registry.rs` | 4 | 选项唯一、未知 key 回落默认、`create_player` id |
| `halo-players/src/demo.rs` | 2 | 自带 LRC、已暂停时 `pause()` 返回 false 且不改状态（契约 #1） |
| `halo-players/src/lxmusic.rs` | 10 | 本地 stub HTTP：字段串逐字、空 `/lyric-all` 不覆盖旧歌词、换歌清歌词、`/pause` 而非 toggle、失败保留样本且文案带端口、节流、时间单位 |
| `halo-players/src/gsmtc.rs` | 3 | 无会话不 panic、关闭后拒绝控制、WinRT 枚举映射 |
| `halo-device/src/lyric_slot.rs` | 10 | latest-wins、同行不重发、失败退避、作废在途、`dispatch` 清槽/离开模式 |
| `halo-device/tests/lyric_chain.rs` | 7 | **主链接缝**：真实适配器 → 流水线 → 单槽；换歌/直给/慢写/退避/同步关闭/3 s 去抖 |

### 本轮踩到的坑（已记录）

1. **`%TEMP%` 写不进去**：cargo 派生的测试进程在 `C:\Users\...\AppData\Local\Temp` 建目录
   返回 `os error 5`（宿主沙箱限制），三条 `config_and_scene` 用例因此失败。改用
   `CARGO_TARGET_TMPDIR`（`target/tmp`）后稳定，顺带不再依赖机器环境。
2. **又遇到「编辑保留 mtime」**：`halo-core/src/lib.rs` 加了 `pub mod playback;` 但 mtime
   没变，cargo 复用旧 rlib 并报 `unresolved import halo_core::playback`；`touch` 后立刻通过。
   与 README 原记录一致 —— 别再顺着假失败去改代码。
3. **`windows 0.58` 的 WinRT 方法名是 PascalCase**（`GetCurrentSession` / `TryPauseAsync` /
   `IAsyncOperation::get()`），按 snake_case 猜一个也搜不到；`PlaybackStatus` 枚举里
   `Playing = 4` / `Paused = 5`，`TimeSpan` 是 100 ns tick（除 10 000 得毫秒）。

### 与计划的偏离（都记了账）

- 歌词发送**并入 `device_worker` 的 250 ms tick**，没有单独起 §3.3 里的 lyric-sender 线程：
  设备线程本来就串行化 HID 写，独立线程只是把同一把锁搬出去；latest-wins 语义由
  `LyricSlot` + tick 保留（tick 与原版 0.25 s 等待超时等价）。
- **不做 text-only 轻路径**：每行固定带布局帧（多 1 帧，少一条状态机分支）。
- **不做播放控制乐观更新**（§4.9 的 0.9 s 窗口）。
- `seek` 之后会 `reset_playback()`：原版不重置，导致 `PlaybackClock` 分支 (c) 一直按外推值走、
  跳转后歌词不会纠正。这是唯一一处「故意比原版对」的地方。
- GSMTC 只取 `GetCurrentSession()`，并把 `windows` 暴露成可选来源（原版它只是回退源）。
- 洛雪 `/status` 的 `duration`/`progress` 按**毫秒**处理（本机没装洛雪，无法实测；
  换算集中在 `lx_time_to_ms` 一个函数里，实测若为秒只改那一处）。

## 尚未实现（后续里程碑）

- **真实帧抓包 fixture**（hidapi 后端已补回；录制/回放入口随 M1 FakeBackend 就绪）
- 真实场景下发（`CM_ED03` 壁纸协议已就绪，尚未与 TempoHub 资源管线打通）
- `kugou`/`kuwo`/`netease`/`soda`/`qqmusic` 五个适配器与 UIA/共享内存/LMDB/QRC
- 封面管线（本轮播放器卡是品牌字标占位）、字体私有注册、托盘、Inno Setup 安装器
- gb18030 编码表（当前仅做 UTF-8 / UTF-16 回退）
- 手选 LRC 文件入口（优先级分支已在 `LyricPipeline` 里，缺文件对话框）
- 设置 / 日志两页仍是静态控件（其余五页已接真机）
