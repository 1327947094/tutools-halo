# F15 — QQ 音乐适配器

- 状态：**完成**（fixture 单测全绿；QRC 解密对着已知答案向量验证通过；真机验收证据来自 **GSMTC AUMID 会话**——UIA 在本执行环境读不到元素，见 §5；本地 QRC 歌词缓存见 §8 与 F25）
- 影响范围：`crates/halo-players/src/qqmusic.rs`、`uia_qq.rs`、`gsmtc.rs`（本轮新增 AUMID 过滤）、`support.rs`、`lib.rs`、`registry.rs`
- 对照原版：`src_py/players__qqmusic.py`（217 行）、`src_py/players__desktop.py`、`reports/spec_players.md` §5 / §11、`src_py/controller.py:24-31`

## 1. 方案

只读优先，三层，按「拿到多少信息」排序：

1. **窗口 + UIA（主路径）**：窗口类 `TXGuiFoundation`；多个窗口按标题打分
   （含 ` - ` 100 分、`QQ音乐`/`QQ Music` 20 分、`桌面歌词` -1 分），
   取分数最高且可见的窗口。UIA 只读：`FindAll(Descendants)` 后只留
   Text/Button 控件，跳过不可见元素。
   - **进程门槛放宽（本轮）**：进程枚举非空时按 pid 绑定窗口
     （`window.pid ∈ pids`），避免同名窗口误判；**进程枚举为空时**
     退而取可见的 `TXGuiFoundation` 窗口直接走 UIA。原因是受限令牌下
     Toolhelp 看不到 `QQMusic.exe`，而 `EnumWindows` 看得到——
     「进程不可见」不等于「没在运行」，两者都没有才判 Unavailable。
   - 标题 `artist - title` 用 `rsplit(" - ", 1)`；
   - 播放状态优先用按钮名（含 `暂停`/`pause` → Playing，
     含 `播放`/`play` → Paused）；
   - 进度用「同一水平基线配对」：只在窗口下部 40% 找基线，容差
     `max(高/50, 8)`，同一基线上最左是当前、最右是总长。
2. **空观察不算成功（本轮）**：`ElementFromHandle` 成功、但
   `FindAll(Descendants, TrueCondition)` 返回 **0 个元素**时，
   `Observation::is_reading()` 为假 → 不走成功分支，而是失败计数 +1，
   连续 6 次 / 2.5 s 后降级。否则「标题 + 0 个按钮/时钟」会被当成有效快照，
   把正在播放的歌曲显示成暂停、进度 0。
3. **GSMTC + AUMID（本轮重写降级）**：`GsmtcPlayer::for_aumid(AUMID)`，
   `pub const AUMID: &str = "QQMusic.exe"`。
   - 为什么必须按 AUMID：`GetCurrentSession()` 返回的是**最近活跃**的会话，
     本机实测拿到的是 MSEdge 的 B 站视频（§5），会把浏览器视频当成 QQ 音乐。
   - 命中 → `snapshot_from`；未命中 → `PlayerSnapshot::default()`，不报错，
     下一轮继续尝试 UIA / 会话（QQ 音乐暂停时也会保留会话）。
   - 降级时把「当前数据来自哪层」记进 `ReadingSource`
     （`None` / `Uia` / `GsmtcAumid`），便于取证与 UI 提示；
     未拿到曲目时 message 保持原样，不覆盖成误导性的「已连接」。
4. **QRC 歌词解密**：魔数改为 11 字节 `9825B0ACE3028368E8FC6C`（旧实现多了一个 `0x00`），
   去魔数后先按 128 字节密钥循环 XOR，再按 8 字节分组用自定义 DES 的三重解密
   （K2+K1+K0 = `!@#)(*$%123ZXC!@!@#)(NHL`）逐块解密，zlib 解压、UTF-8 解码；
   取 XML 的 `LyricContent` 属性并做 HTML 反转义，正文按 `[start,len]text` 转标准 LRC，
   删逐字标签 `(a,b)`，并削掉开头的「歌名 - 歌手」/制作名单/版权声明。
   用已知答案向量与两个真实样本（女鞋、松花）锁住正确性。
5. **控制**：全部委托 GSMTC，不点 UI、不发全局按键。

## 2. 改动

| 文件 | 内容 |
|---|---|
| `qqmusic.rs` | 新增：QRC 解密器、LRC 转换、时钟配对、窗口打分、`QqMusicPlayer`；本轮：`AUMID`、`ReadingSource`、`last_source()`、窗口优先的 `observe()`、空观察按失败处理、`snapshot_from_observation()`；F25：11 字节魔数 + 128 字节 XOR、`LyricContent` 提取、元数据过滤、接入 `QrcCache` |
| `qrc_cache.rs` | 新增（F25）：本地 QRC 缓存目录发现、文件名匹配、按路径缓存解码结果 |
| `uia_qq.rs` | 新增：UIA MTA 线程局部初始化、`Observation { buttons, clocks }` 只读抓取；本轮：`Observation::is_reading()` |
| `gsmtc.rs` | 本轮新增：`for_aumid` / `for_aumids`、`select_session_index`、会话枚举与 AUMID 匹配 |
| `support.rs` | 复用：`timestamp` / `parse_clock_ms` / `split_artist_title` / `inflate_zlib` |
| `registry.rs` | 注册 `qqmusic` → `QqMusicPlayer` |
| `Cargo.toml` | windows features 追加 `Win32_UI_Accessibility`、`Win32_System_Variant` |

## 3. 测试（F15 自身 9 条：8 单选 + 1 真机 `#[ignore]`；本地 QRC 缓存新增测试见 F25）

| 测试 | 覆盖 |
|---|---|
| `qrc_known_answer_decrypts_and_converts` | 56 字节已知密文 → 3DES → zlib → `[00:00.000]Hello World` |
| `qrc_conversion_keeps_timestamps_and_strips_word_tags` | `[ti:]` 跳过、`(a,b)` 删除、`[start,len]` → `[mm:ss.mmm]` |
| `qrc_rejects_bad_inputs` | 空 → Empty、3 字节 → Misaligned、8 个零字节 → InflateFailed |
| `clock_pair_uses_the_bottom_baseline_not_the_playlist` | 播放队列里的时长不参与配对，只认窗口下部基线 |
| `clock_pair_assigns_by_position_not_by_value` | 当前 05:00 > 另一首 04:00 时仍按左右分配 |
| `window_scoring_prefers_track_titles` | 曲目标题 100 / `QQ音乐` 20 / 空 20 / 桌面歌词 -1 |
| `buttons_map_to_explicit_status` | 暂停按钮 → Playing、播放按钮 → Paused、其它 → None |
| `an_empty_uia_observation_is_not_a_successful_read` | buttons 与 clocks 都空 → 不算读出；任一非空 → 算读出 |
| `real_machine_reads_current_track` `#[ignore]` | 打印诊断（进程数 / 窗口列表 / AUMID 会话）+ 16 轮 × 0.9 s 轮询，打印每轮数据来源 |

AUMID 选择逻辑的单测在 `gsmtc.rs::session_selection_tests`（6 条）：
大小写、缺失、重复取第一个、空列表、空目标、两端空白、多候选顺序。

## 4. 验收证据

```
$ cargo test -p halo-players --offline
running 91 tests
test result: ok. 85 passed; 0 failed; 6 ignored; 0 measured; 0 filtered out; finished in 4.12s

$ cargo clippy -p halo-players --all-targets --offline -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.63s
（0 warning / 0 error）
```

已知答案向量：

```
SAMPLE_HEX = 61EA...7206（56 字节，7 个 DES 块）
解密结果  = "[0,…]Hello World" → LRC "[00:00.000]Hello World"
```

真机（`cargo test -p halo-players --offline -- --ignored --nocapture`，原文摘录）：

```
qqmusic diagnostics: process_ids(qqmusic.exe)=[]（0 个）
qqmusic diagnostics: window class="TXGuiFoundation" pid=39348 visible=false title=""
qqmusic diagnostics: window class="TXGuiFoundation" pid=39348 visible=false title="播放队列"
qqmusic diagnostics: window class="TXGuiFoundation" pid=39348 visible=true title="女鞋 (Live) - 黄子弘凡   "
qqmusic diagnostics: window class="TXGuiFoundation" pid=39348 visible=false title="已开始播放提示"
qqmusic diagnostics: window class="TXGuiFoundation" pid=39348 visible=false title=""
qqmusic diagnostics: window class="TXGuiFoundation" pid=39348 visible=false title="TXMenuWindow"
qqmusic diagnostics: window class="TXGuiFoundation" pid=39348 visible=false title="TXMenuWindow"
qqmusic diagnostics: AUMID="QQMusic.exe" session status=Paused title="女鞋 (Live)" artist="黄子弘凡" album="音乐缘计划3 第2期" position=24799ms
qqmusic round 0: source=none status=Unavailable title="" artist="" album="" position=0ms duration=0ms error=Some("QQ 音乐尚未连接")
qqmusic round 1: source=none status=Unavailable title="" artist="" album="" position=0ms duration=0ms error=Some("QQ 音乐尚未连接")
qqmusic round 2: source=none status=Unavailable title="" artist="" album="" position=0ms duration=0ms error=Some("QQ 音乐尚未连接")
qqmusic round 3: source=GSMTC-AUMID status=Paused title="女鞋 (Live)" artist="黄子弘凡" album="音乐缘计划3 第2期" position=24799ms duration=242674ms error=None
...
qqmusic round 15: source=GSMTC-AUMID status=Paused title="女鞋 (Live)" artist="黄子弘凡" album="音乐缘计划3 第2期" position=24799ms duration=242674ms error=None
qqmusic diagnostics: 出现过的数据来源=["none", "GSMTC-AUMID"]（UIA / GSMTC-AUMID）
test qqmusic::tests::real_machine_reads_current_track ... ok
```

读法：窗口每轮都能找到（`EnumWindows` 正常），但 UIA 返回空观察 →
宽限期内（前 3 轮，约 2.7 s）返回初始占位快照 → 6 次失败后按 AUMID
切到 GSMTC，从第 3 轮起稳定拿到曲目、时长与 24799 ms 的进度。
**这就是本轮验收：标题/歌手/专辑/进度全部正确，数据来源可辨。**

## 5. 本机实测环境限制

本代理会话的执行环境（受限令牌 / AppContainer）对**跨进程**访问有限制：

| 探测 | 宿主机（PowerShell） | 本 crate 编译出的进程 |
|---|---|---|
| 进程枚举 | `Get-Process` 420 个，含 `QQMusic.exe` 39348 | `CreateToolhelp32Snapshot` 只返回 42 个；`process_ids("qqmusic.exe")` = 空 |
| `OpenProcess` | — | 对 39348（`PROCESS_VM_READ\|PROCESS_QUERY_LIMITED_INFORMATION`）失败 |
| 窗口枚举 | — | **正常**：632 个顶层窗口，`TXGuiFoundation` 7 个，pid 39348，可见的那一个标题 `女鞋 (Live) - 黄子弘凡` |
| UIA | — | `ElementFromHandle` 成功，`FindAll(Descendants, TrueCondition)` 返回 **0** 个元素 |
| GSMTC | — | 正常：`GetSessions()` 2 个会话（`QQMusic.exe`、`MSEdge`） |

结论：

- 早期判断「沙箱里 EnumWindows 也看不到窗口」**不成立**——窗口是可见的，
  打不开的是进程句柄与 UIA 子树；本文档旧版本此处有误，已按实测更正。
- UIA 抓取的真实布局（按钮名、时钟坐标）在本环境**无法验证**，
  只能由单元测试覆盖解析逻辑；桌面会话重跑 `#[ignore]` 测试即可对照。
- GSMTC 可用且带 AUMID，所以真机验收走它；UIA 是保底，不是唯一。

## 6. 未验证项

1. **UIA 真机未验证**：本环境 `FindAll(Descendants)` 返回 0，真实按钮名
   （暂停/播放）、时钟控件坐标、多显示器 DPI 下的基线容差都未与 22.16 对照。
   若 QQ 音乐改版导致解析失败，会 6 次/2.5 s 后切 GSMTC，不阻塞播放显示。
2. **UIA 空观察到降级**的切换时间在真机上是 2.7 s（本机实测），
   期间显示上一份（初始为空）快照；如果需要更快可以调小宽限，
   但会放大瞬时抖动。
3. QRC 只实现解密，没有加密（回写/迁移不需要）；S 盒表里第 4 行有两个
   连续的 10 是公开实现的原始错误，为兼容必须保留。
4. 时钟配对的「下部 40%」与 `max(高/50, 8)` 容差是规格里的启发式，
   窗口缩放/多显示器 DPI 下可能需要调。
5. 桌面歌词窗口（标题含 `桌面歌词`）直接排除；若用户只开桌面歌词，
   会拿不到时钟，只能看到曲目与按钮状态。
6. 控制只走 GSMTC，未实现原版 `WM_APPCOMMAND` 兜底。

## 7. 用户侧验证命令（桌面会话）

```powershell
target\release\halo.exe --player-self-test --player qqmusic
```

期望看到 `曲目：<歌名> — <歌手> (qqmusic)`；若 UIA 布局变化，
输出里会先短暂显示 `[提示] 适配器：QQ 音乐尚未连接`，约 3 s 后切到媒体会话的曲目——
这说明降级路径在工作，把输出原样贴回即可。

## 8. 本地 QRC 缓存（F25）

QQ 音乐只给 GSMTC 会话时没有歌词文本。播放器现在会扫描本机 QQ 音乐歌词缓存：

- 目录：`APPDATA`/`LOCALAPPDATA` 下 `Tencent/QQMusic/QQMusicLyricNew`、`Lyric` 等，加上
  `WebkitCachePath.ini`/`CachePath.ini` 的 `Path` 派生目录（本机 `D:\QQMusicCache\QQMusicLyricNew`）；
- 匹配：文件名 `{歌手} - {歌名} - {时长秒} - {专辑}_qm.qrc`，`_qm` 优先，时长 ±2 s，歌手必须一致；
- 解码：11 字节魔数 → 128 字节循环 XOR → 自定义 3DES → zlib → `LyricContent` → LRC；
- 接入：`poll()` 三个出口都调用 `apply_cached_lrc`，只在换歌时查缓存，命中填 `lrc_text` 并清 `lyric_line`，
  已有 `lrc_text` 不覆盖，换歌清空旧文本；IO/解码失败返回 `None`，不 panic、不影响播放器；
- 元数据：`LyricContent` 开头常有「歌名 - 歌手」和词/曲/编曲/…、版权声明（松花 23 行），
  这些行本身也是 `[start,len]`。2026-11-16 起与原版一致、全部保留（初版曾削掉开头连续块）。

证据：女鞋 (Live) 真实文件解出 46 行（首行 `[00:00.000]女鞋 (Live) - 黄子弘凡`）；
松花解出 98 行（首行 `[00:00.000]松花 - 浮萍草/东北宣传队`），正文首句 `[00:09.910]小皮球 架脚踢`。
算法、目录、匹配规则与未验证项详见 `docs/steps/F25-qrc-lyrics.md`。
