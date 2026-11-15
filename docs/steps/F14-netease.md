# F14 — 网易云音乐适配器

- 状态：**代码完成、fixture 单测通过；真机内存读取未验证**（本执行环境拒绝跨进程序读取，见 §5）
  - 2026-11-15 13:25 复测：`--player-self-test --player netease` 仍报「未找到网易云音乐进程或媒体会话」
    （tasklist 能看到 cloudmusic.exe，属枚举/会话受限）；结论与 B-ENV-1 一致，无变化。
- 影响范围：`crates/halo-players/src/netease.rs`、`gsmtc.rs`（本轮新增 AUMID 过滤）、`win32.rs`、`lib.rs`、`registry.rs`、`Cargo.toml`
- 对照原版：`src_py/players__netease.py`（674 行）、`reports/spec_players.md` §6 / §11 / §12、`src_py/controller.py:24-31`

## 1. 方案

只读优先，分三层：

1. **原生内存读取（主路径）**：从磁盘读 `cloudmusic.dll` 的 PE 映像算 RVA，
   再用 `ReadProcessMemory` 读播放状态。全程只申请
   `PROCESS_VM_READ | PROCESS_QUERY_LIMITED_INFORMATION`，不写进程、不注入。
   - 两个特征码（含 `??` 通配）按原版逐字节匹配，RIP 相对寻址按
     「指令结束 RVA + disp32」换算；
   - `position` = f64 秒（0..=604800），`play_info` = u64 @ player_rva+80，
     `std::string` 布局：对象 +16 是长度，长度 ≤ 15 内联、否则 +0 是指针；
     文本形如 `<song_id>_<title>`，song_id 必须是十进制；
   - RVA 结果按 `(dll 路径, pid)` 缓存，进程换了就重算。
2. **本地元数据**：`%LOCALAPPDATA%/Netease/CloudMusic/WebData/file/playingList`
   的 JSON，按 `track.id`（缺失时用 `entry.id`）匹配 song_id，取
   name / artists（`/` 连接）/ album.name / picUrl→cover / duration。
   匹配不到时用 `duration=0` 与空曲目，不报错。
3. **降级（本轮重写）**：进程在、但内存布局读不动时，退到 **AUMID 过滤后的** GSMTC
   会话，而不是系统「当前会话」：

   ```rust
   pub const AUMID_CANDIDATES: [&str; 2] = ["cloudmusic.exe", "com.netease.cloudmusic"];
   ```

   - **为什么不再用「当前会话」**：本机实测 `GetCurrentSession()` 拿到的是
     `MSEdge` 的 B 站会话（§5），那会把浏览器视频当成网易云显示出来；
     AUMID 是会话归属的硬证据。
   - **候选为什么是两个**：GSMTC 通常报可执行文件名，但打包应用会报应用标识；
     本环境没有 cloudmusic 的会话可对照，所以按候选列表处理、命中任一即可，
     不赌单一值（待桌面会话确认后可以收窄成一个）。
   - **进程门槛与「没在播放」分开**：`process_running()` 现在等于
     「进程枚举非空 **或** GSMTC 里存在候选 AUMID 的会话」。受限令牌下
     Toolhelp 只能看到本容器内的进程（实测 42 / 420），窗口与会话却看得到，
     所以「看不见进程」不能再直接判成「没打开播放器」。
   - **两条不可用文案分开**：
     - 进程不可见、GSMTC 也没有它的会话 → `未找到网易云音乐进程或媒体会话，请先打开网易云音乐`；
     - 会话在（或进程在）、内存布局读不动 → 降级，并带上
       `网易云内存状态不可用，已降级到 Windows 媒体会话`。
   - 探测与降级共用**本适配器独占**的 `GsmtcPlayer::for_aumids(AUMID_CANDIDATES)`；
     每个 `GsmtcPlayer` 有自己的 actor 线程与请求通道，不与别的适配器抢线程，
     因此不会自锁。

播放状态用 `tracker::StatusTracker`（静默 0.75 s、位移阈值 35 ms），
轮询节流 0.3 s（spec §11）。控制（播放/暂停/上一首/下一首/拖动）全部委托
GSMTC，**不发全局热键**：原版的 `Ctrl+Alt+VK` 组合键会打到前台窗口，
不属于「只读探测」。

## 2. 改动

| 文件 | 内容 |
|---|---|
| `netease.rs` | 新增：PE 解析、特征码扫描、RIP 换算、string_object 读取、playingList 解析、`NeteasePlayer`；本轮：`AUMID_CANDIDATES`、`media()` 改走 `for_aumids`、`process_running()` / `media_session_available()`、两条不可用文案分开 |
| `gsmtc.rs` | 本轮新增：`for_aumid` / `for_aumids`、`select_session_index`、会话枚举与 AUMID 匹配 |
| `support.rs` | 新增：时间戳/LRC 时钟解析、身份归一化、GB18030 解码、zlib 解压（QQ/KRC 共用） |
| `tracker.rs` | 新增：`StatusTracker`（网易云/QQ/酷狗共用） |
| `win32.rs` | 新增：`Process` / `process_ids` / `module_info` 等只读封装 |
| `registry.rs` | 注册 `netease` → `NeteasePlayer` |
| `Cargo.toml` | 依赖 `sha2`、`flate2`（均为 Cargo.lock 已有版本）；windows features 追加 `Win32_System_Diagnostics_ToolHelp/Debug`、`Win32_System_Threading`、`Win32_Globalization` |

## 3. 测试（7 条：6 单选 + 1 真机 `#[ignore]`）

| 测试 | 覆盖 |
|---|---|
| `raw_offset_maps_through_the_section_table` | 合成 PE：`MZ`/`e_lfanew`/节表 40 字节布局，raw→RVA 换算与越界返回 None |
| `signature_scan_respects_wildcards_and_rip_displacement` | `??` 通配、RIP disp32 目标（0x2000）、错误 offset 返回 None |
| `string_object_reads_length_and_inline_text` | std::string 长度字段、SSO 内联、长度 0/129/超界全部拒绝 |
| `song_id_requires_decimal_prefix` | `12345_夜曲` 命中；非十进制前缀拒绝 |
| `playing_list_matches_by_song_id_and_joins_artists` | 命中 song_id、artists 用 `/` 连接、picUrl 优先 |
| `playing_list_falls_back_to_cover_and_entry_id` | `track.id` 缺失时用 `entry.id`、picUrl 缺失用 cover |
| `real_machine_reads_current_track` `#[ignore]` | 打印三项诊断（进程数 / OpenProcess / AUMID 会话）+ 轮询 3 次真实快照 |

AUMID 选择逻辑的单测在 `gsmtc.rs::session_selection_tests`（6 条）：
大小写、缺失（含前缀/后缀近似值不算命中）、重复取第一个、空列表、空目标、
两端空白、多候选顺序。

## 4. 验收证据

```
$ cargo test -p halo-players --offline
running 91 tests
test result: ok. 85 passed; 0 failed; 6 ignored; 0 measured; 0 filtered out; finished in 4.12s

$ cargo clippy -p halo-players --all-targets --offline -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.63s
（0 warning / 0 error）
```

真机（`cargo test -p halo-players --offline -- --ignored --nocapture`，原文摘录）：

```
netease diagnostics: process_ids(cloudmusic.exe)=[]（0 个）
netease diagnostics: AUMID="cloudmusic.exe" 会话存在=false status=Unavailable title=""
netease diagnostics: AUMID="com.netease.cloudmusic" 会话存在=false status=Unavailable title=""
netease round 0: status=Unavailable title="" artist="" album="" position=0ms duration=0ms error=Some("未找到网易云音乐进程或媒体会话，请先打开网易云音乐") module=None
netease round 1: status=Unavailable title="" artist="" album="" position=0ms duration=0ms error=Some("未找到网易云音乐进程或媒体会话，请先打开网易云音乐") module=None
netease round 2: status=Unavailable title="" artist="" album="" position=0ms duration=0ms error=Some("未找到网易云音乐进程或媒体会话，请先打开网易云音乐") module=None
test netease::tests::real_machine_reads_current_track ... ok
```

本轮**没有**看到网易云的 GSMTC 会话（§5 最后一段），所以降级分支只跑到
「也没有会话 → 不可用」这一条；带真实曲目的降级由 QQ 音乐那条路径证明
（见 F15 §4：同样走 `for_aumid`，读到了 `女鞋 (Live)` / `黄子弘凡` / 24799 ms）。

## 5. 本机实测环境限制

本代理会话的执行环境（受限令牌 / AppContainer）对**跨进程**访问有限制，
同一台机器上 PowerShell 看到的与 cargo 进程看到的不是同一个世界：

| 探测 | 宿主机（PowerShell） | 本 crate 编译出的进程 |
|---|---|---|
| 进程枚举 | `Get-Process` 420 个，含 `cloudmusic.exe` 3536/16428/12852、`QQMusic.exe` 39348 | `CreateToolhelp32Snapshot` 只返回 42 个；`process_ids("cloudmusic.exe")` = 空 |
| `OpenProcess` | — | 对 39348 / 3536 / 16428 / 12852（`PROCESS_VM_READ\|PROCESS_QUERY_LIMITED_INFORMATION`）全部失败 |
| 窗口枚举 | — | `EnumWindows` 正常：632 个顶层窗口，`TXGuiFoundation` 7 个（pid 39348，可见的那一个标题 `女鞋 (Live) - 黄子弘凡`） |
| UIA | — | `ElementFromHandle` 成功，`FindAll(Descendants, TrueCondition)` 返回 **0** 个元素 |
| GSMTC | — | 正常：`GetSessions()` 返回 2 个会话（见下） |

```
gsmtc sessions=2
gsmtc #0 aumid="QQMusic.exe" raw_status=5 status=Paused pos=24799ms dur=242674ms title="女鞋 (Live)" artist="黄子弘凡" album="音乐缘计划3 第2期"
gsmtc #1 aumid="MSEdge" raw_status=5 status=Paused pos=112539ms dur=344000ms title="如何帮 DeepSeek Harness 做出有设计感、没 AI 味的内容？_哔哩哔哩_bilibili" artist="" album=""
```

结论：

- 这是**执行环境**的限制，不是过滤条件写得太严（用 `danger-full-access` 重跑结果不变）；
- 生产环境（用户双击运行）不受此限，但本轮的网易云真机取证因此做不到；
- GSMTC **可以**读，且能给出 AUMID —— 所以 QQ 音乐改用 AUMID 取证（F15），
  网易云一旦注册会话也能按同一路径读。

## 6. 未验证项（如实列出）

1. **真机内存读取未验证**：`cloudmusic.dll` 的特征码、`+80` / `+16` 偏移、
   f64 秒位置都只由合成夹具覆盖；本机虽有网易云 3.x，但 `process_ids` 看不到、
   `OpenProcess` 被拒，`read_native` 走不到第一步。
2. **网易云的 AUMID 未实测**：本环境与宿主都没有 cloudmusic 的 SMTC 会话
   （`GetSessions()` 只有 QQMusic.exe 与 MSEdge），
   `["cloudmusic.exe", "com.netease.cloudmusic"]` 是「实测进程名 + 常见应用标识」
   的组合候选，需要真机确认后收窄。
3. **降级路径的曲目归属**：AUMID 过滤解决了「借到浏览器」的问题，但前提是
   播放器真的注册了 SMTC；网易云若不注册，就只剩原生内存一条路。
4. 特征码按 3.x 反推（版本号未在本环境核实），升级后可能失效；失效时走 GSMTC 降级，不会崩溃。
5. 控制只走 GSMTC，未实现原版的后台热键通道（有意：避免全局按键误伤前台）。
6. `playingList` 缺失/结构变化时曲目为空但不报错；是否显示「未知曲目」由 UI 决定。

## 7. 用户侧验证命令（桌面会话，非本执行环境）

在**普通桌面会话**里让网易云播放歌曲，然后运行：

```powershell
target\release\halo.exe --player-self-test --player netease
```

期望看到 `曲目：<歌名> — <歌手> (netease)` 以及逐行推进的
`[通过] 第 N 行 @<秒>s：<当前行>（下一行：<下一行>）`；
若显示 `[提示] 适配器：未找到网易云音乐进程或媒体会话，请先打开网易云音乐`，
说明进程/会话都没读到（先确认网易云确实在播放）。
12 s 的窗口内一行都没推进，说明内存路径没命中，把输出原样贴回即可。
