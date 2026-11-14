# 剩余功能开发方案（RUN_PLAN · 夜间执行版）

> 编写时间：2026-11-15 凌晨（Asia/Shanghai）
> 状态：**待你过目**。你确认后我按本文件逐批派发给子代理执行；执行中每完成一个功能就落一份 `docs/steps/` 总结。
> 依据：`README.md`、`PLAN.md`、`docs/RUST_REWRITE_PLAN.md`、`reports/spec_*.md`。

---

## 0. 现状基线（本轮实测，不是转述）

| 项 | 实测结果 |
|---|---|
| 工作区测试 | `cargo test --workspace --offline` → **exit 0 全绿**；README/PLAN 记录 245 passed / 8 ignored（8 条为真机 `#[ignore]`） |
| 可执行文件 | `target/debug/halo.exe` 11.6 MB，7 个页面可跑（`--page`） |
| 真机 | **在线**：`花再 Halo 2026 款 · 37350A`（VID 2D99 / PID A160）；hidapi 后端；固件 1.0.1；当前音量 6；灯光 array=32 / 7 组 |
| 已完成 | M0 骨架、M1 协议层、M2 设备连接、M3 屏幕/文字通道、M4 主链贯通（demo + 洛雪 + GSMTC）、M6 灯光页子集 |
| 未完成 | 见 §1（README「尚未实现」+ PLAN.md「未完成」逐条对照） |

**环境事实（决定方案怎么选）**

1. 本机 **没有安装** 酷狗/酷我/网易云/QQ 音乐/汽水音乐（进程、注册表均查不到）→ M5 后两批**无法真机验收**。
2. 本机 **没有 Inno Setup**（`iscc` 不存在）→ 安装器脚本能交付，安装/覆盖/卸载链路只能静态校验 + 留手工步骤。
3. **网络可用**：`https://index.crates.io/config.json` 可达（HTTP 200），必要时可以 `cargo add`；日常仍坚持 `--offline` 构建。
4. **没有 git 仓库**（`git rev-parse` 失败）→ 先建仓，否则无法做「按功能回滚」和「验收看 diff」。
5. 审批弹窗本会话已关闭：**任何需要审批的系统级操作一律自动拒绝**，所以方案里不安排安装系统软件、不改项目外文件。

---

## 1. 剩余范围（逐条对应文档，不含已完成的 M0–M4）

| # | 功能 | 文档依据 | 现状 |
|---|---|---|---|
| 1 | 单实例 + 第二次启动唤醒 | README「尚未实现」/ M6；`spec_infra` §6 | `halo-win::single_instance` 已写，**未接线** |
| 2 | 开机自启 + `--autostart` 最小化 | M6；`spec_infra` §5 | `halo-win::startup` 已写，**未接线**；设置页勾选不生效 |
| 3 | 托盘常驻 + 关闭到托盘 | M6；`spec_infra` §0/§6 | 未实现（`close_to_tray` 只有设置字段） |
| 4 | 字体私有注册 + 字体选择 | M6；`spec_device_assets` §6 | `halo-win::fonts` 只有注册函数，族名解析与 UI 未接 |
| 5 | 日志贯通（模块 → 文件/环） | M0 交付项；`spec_infra` §7 | `RollingFile`/环已写，但只有启动一行，设备/播放器不写日志 |
| 6 | 设置页补全 | M6；`spec_infra` §2 | 只有少量复选框；缺字体选择、数据目录打开、卸载入口、恢复默认、诊断 |
| 7 | 封面管线（三模式 + LRU） | M4 遗留；`spec_device_assets` §5/§7/§8 | 概览页仍是字标占位 |
| 8 | 手选 LRC + 目录管理 | M4/M6 遗留；`spec_lyrics_ui` §3/§5.3 | `LyricPipeline` 有优先级分支，缺文件对话框 |
| 9 | GB18030 解码 | README「尚未实现」；`spec_lyrics_ui` §1.5 | 当前是**占位实现**（非 UTF-8 返回 None），GBK 歌词会乱码 |
| 10 | 场景索引 + 资源管线 | M3 遗留；`spec_device_assets` §4 | 未实现；A160 索引文件在 `old app/.../assets/`，未入库 |
| 11 | 屏幕页 TempoHub 场景网格 + CM_ED03 下发 | M3 遗留；`spec_device_assets` §3/§4 | `scene.rs` 只有协议构造；UI 网格与下发未接 |
| 12 | kuwo / kugou / netease / soda / qqmusic 五个适配器 | M5 第二/三批；`spec_players` §5–§10 | 只有 demo / lxmusic / GSMTC |
| 13 | 打包：assets/图标/distribution/Inno Setup/卸载入口 | M7；`spec_infra` §2/§9 | `installer/` 是空目录；`assets/` 不存在 |
| 14 | 视觉对齐（R9） | R9；`spec_lyrics_ui` §6 | 未验收，只有「不崩」证据 |
| 15 | 总验收 + 总结文档 | 你的要求 | — |

**明确不做**（沿用已定案）：赞赏/关于/反馈、联网更新与上报、`update.xinshentu.top`、A106(41222) 的 CM_17/三档亮度、PixelBar AI 放行。

---

## 2. 执行批次（每批独立验收，按此顺序）

### P0 基线固化（约 20 分钟，先做）
1. `git init`（只在 `new app/tutools-halo` 内，不碰工作区其他地方），确认 `.gitignore` 已忽略 `target/`，提交基线 `chore: baseline M4 (245 tests green)`。
2. 一次性加齐本轮需要的依赖并验证能编译：`encoding_rs`（GB18030）、`image` + `egui_extras`（封面/场景预览）、`rfd`（文件/目录选择）、`ttf-parser`（字体族名）。加完立即 `cargo build --offline` 并提交。
   > 若某个依赖拉不下来：只跳过该依赖对应的功能，其余照做，记入 `docs/BLOCKERS.md`。
3. 建文档骨架：`docs/RUN_PLAN.md`（本文件）、`docs/PROGRESS.md`、`docs/DECISIONS.md`、`docs/BLOCKERS.md`、`docs/steps/`。
4. 复核真机：`halo --diagnose` 一次，把音量设为 **0**（后续所有真机测试都先置 0、结束保持 0）。

**验收**：`git log` 有基线提交；`cargo test --workspace --offline` 仍全绿；`halo --diagnose` 能读到设备与固件。

### P1 基础设施接线（M6 前半，约 3 小时）
| 编号 | 功能 | 关键改动 | 验收证据 |
|---|---|---|---|
| F01 | 单实例 | `main.rs` 启动最前面 `SingleInstanceGuard::acquire()`，失败则 `wake_existing()` 后退出 | 二次启动只剩一个进程、第一窗口前置；`--page` 丢弃符合契约 #12；单测覆盖「已存在时返回 None」 |
| F02 | 自启 | 设置页读写 Run 键（写前删 `HaloLyrics`）；`--autostart` 且 `minimize_on_start` 时直接进托盘 | 勾选后 `reg query` 有 `"...halo.exe" --autostart`；取消后删除；开机自启项只有一条 |
| F03 | 托盘 + 关闭到托盘 | 新增 `halo-win::tray`（Shell_NotifyIcon + 隐藏窗口 + 菜单：显示/隐藏、扫描、连接/断开、退出）；`ui/mod.rs` 拦截关闭事件 | 托盘图标存在、菜单四项可用；关窗进程存活、菜单恢复；托盘退出走 `player.pause()`（契约 #11）且不残留进程 |
| F04 | 字体 | `halo-win::fonts` 补族名解析；设置页选字体 → 私有注册 + egui 加载；回退雅黑 | 选一个系统字体后重启进程仍生效（进程私有语义）；族名断言用 `C:\\Windows\\Fonts\\msyh.ttc` 单测 |
| F05 | 日志贯通 | `halo-services` 实现 `log::Log` → `RollingFile` + 环；设备/播放器/场景关键路径写 `info!/warn!` | `--self-test` 跑完后 `halo.log` 含连接/音量/断开行，日志页可见；连续写 10 MB 只剩 3 个备份 |
| F06 | 设置页补全 | 字体选择、数据目录打开、版本、卸载入口（读注册表 `unins*.exe`，缺失则隐藏并说明）、恢复默认、诊断按钮 | 每项点一次有明确反馈；卸载入口在无安装器时隐藏；重启后设置保持 |

**并行**：F04/F05 可与 F01–F03 串行做；本批全部落在 `halo-app`+`halo-win`+`halo-services`，**不并行**（避免同文件冲突）。

### P2 封面与歌词入口（约 2 小时）
| 编号 | 功能 | 关键改动 | 验收证据 |
|---|---|---|---|
| F07 | 封面管线 | `halo-players/src/artwork.rs`（URL 四拒、下载、EXIF 摆正、Lanczos 640、LRU 16/12MB）+ `artwork_worker`；概览页显示，失败回退品牌字标；三模式切换 | 4 条 URL 拒收单测；LRU 逐出单测；生成的 PNG 解码/缩放单测；切歌 50 次内存不涨 |
| F08 | 手选 LRC + 目录 | 歌词页「选择文件」、设置页歌词目录增删；选中即生效并持久化 | 选一个 LRC 后歌词页时间轴变化；目录增删持久化；坏文件提示不崩 |
| F09 | GB18030 | 用 `encoding_rs` 替换占位 `decode_gb18030`，保留 4 级回退顺序 | GBK 编码「周杰伦」样例行解析出正确汉字；UTF-8/UTF-16 用例不回归 |

### P3 场景资源与屏幕页（M3 遗留，约 3 小时）
| 编号 | 功能 | 关键改动 | 验收证据 |
|---|---|---|---|
| F10 | 场景索引 | 复制 `scene-preview-index-a160.json` 到 `crates/halo-app/assets/`；新增 `halo-core/src/scene_index.rs` 解析 + 身份计算 | 107 KB 索引解析出条目数与分类；损坏索引不 panic；golden 断言 |
| F11 | 屏幕页场景网格 | 分类/场景网格、选中态、预览（无图用占位）、「下发」按钮 | 网格可滚动、选中态与配置持久化；空资源目录提示 |
| F12 | CM_ED03 下发 | `device_worker` 新增 `ApplyScene`；`halo-device` 串行等待/槽位/型号守卫/失败回滚 | FakeBackend 全流程：发帧顺序、槽位满文案、A106 被拒且**不发帧**；**不向真机写未知壁纸数据**（无真实资源时不测真机） |
| F13 | 场景资源导入 | 设置页「场景资源目录」；扫描本地导入的资源文件并校验型号 | 目录增删、缺文件/型号不符的文案；fixture 目录集成测试 |

### P4 播放器适配器（M5 后两批，约 4–5 小时，**无真机**）
按风险从低到高：`kuwo`（共享内存）→ `netease`（内存扫描）→ `soda`（LMDB+msgpackr）→ `kugou`（UIA+KRC）→ `qqmusic`（QRC 自定义 DES）。

| 编号 | 适配器 | 验收证据（静态） |
|---|---|---|
| F14 | kuwo | 双读一致性、`[76:1612]/[1624:1628]` 一致才采样；COPYDATA 控制；fixture 单测 |
| F15 | netease | 签名扫描纯函数化 + 失效降级 GSMTC；不 panic；fixture 单测 |
| F16 | soda | LMDB 只读、msgpackr ext(114)、GSMTC 外推；fixture 单测 |
| F17 | kugou | UIA actor（STA/超时 fail-closed/毒化禁用）、KRC 解密、6 级降级顺序；fixture 单测 |
| F18 | qqmusic | QRC DES 算法 + 窗口探测；与已知明文对照；fixture 单测 |

> **本批统一口径**：每个适配器都必须有「检测不到播放器 → 返回 unavailable，不阻塞、不唤醒暂停播放器」；日志记 info 不刷屏。**真机验收做不到，文档里如实写「未验证」**，不伪装通过。

### P5 打包与分发（M7，约 1 小时）
| 编号 | 功能 | 验收证据 |
|---|---|---|
| F19 | assets/图标/distribution/版本 | `assets/`（icon、scene index、distribution.json）进仓；设置页版本与 `--version` 一致；全工程 grep 不出现 `update.xinshentu.top`/`service-config` |
| F20 | Inno Setup | `installer/Tutools-Halo.iss`（安装/覆盖/卸载、快捷方式、`--autostart` 说明）；无 `iscc` 则做脚本静态校验 + 写清手工验证步骤 |

### P6 视觉对齐（R9，约 1.5 小时）
| 编号 | 功能 | 验收证据 |
|---|---|---|
| F21 | 主题/控件对照 | 14 色与 `spec_lyrics_ui` §6.1 逐值核对；标题栏/侧栏/卡片/滑块/复选框/像素条按 §6.3 修正；7 页各跑 7 s 不崩；记录仍存在的观感差异 |

### P7 总验收与总结（约 1 小时）
| 编号 | 内容 |
|---|---|
| F22 | `cargo test --workspace --offline` 全绿 + clippy `-D warnings` 全绿 + 7 页 smoke + 真机自检（音量 0）+ 写 `docs/FINAL_SUMMARY.md`（每功能：方案/结果/遗留） |

---

## 3. 子代理分工与固定流程

**角色**（每次只给一个明确目标，提示词自包含：路径 + 依据章节 + 约束 + 验收）

| 角色 | 职责 | 不允许 |
|---|---|---|
| dev（开发） | 读规格、改代码、写测试、跑 `cargo test/clippy --offline`、写 step 文档草稿 | 改项目外文件；装软件；跳过失败测试；改规格文档 |
| acceptance（验收） | 独立复核：读 diff + 规格 + step 文档，自己重跑测试/clippy，逐条对行为契约，给出「通过/不通过 + 证据」 | 改业务代码（发现问题退回 dev） |
| auditor（审核） | 只处理「项目外修改/系统级操作」申请：核对必要性、影响面、可回滚；通过才允许 | 直接执行业务开发 |
| ui-polish（UI 专项） | P6 的对照与修正 | 改设备层/协议层 |

**单功能固定 6 步**

1. 我下发任务书（目标、文件、依据、验收、约束）。
2. dev 实现并自测，产出 step 文档草稿 + 提交。
3. 我发起 acceptance 子代理独立验收（新会话，不复用 dev 上下文）。
4. 验收不通过 → 退回 dev 修；同一问题连续两轮不过 → 我记为阻塞并跳过，写 `BLOCKERS.md`。
5. 验收通过 → 我更新 `PROGRESS.md` / `DECISIONS.md`，commit（`feat(Fxx): ...`）。
6. 进入下一功能。

**并行规则**：最多 2 路；只在文件集不重叠时并行（典型：`halo-players` 的适配器 与 `halo-app` 的 UI/基础设施）；**真机测试永远串行**，且测试前把音量置 0。

**文档规范**

`docs/steps/Fxx-短名.md`：
```
# Fxx 功能名
- 依据：文档 + 章节
- 方案：为什么这么做，放弃了什么
- 改动：文件清单（新增/修改）
- 测试：新增 N 条，覆盖什么（列文件名）
- 验收：命令 + 实测输出摘要（真机/无真机要写清）
- 遗留 / 降级：如实写
- 耗时：
```
`docs/PROGRESS.md` 一张总表（编号/状态/提交/tests/备注）；`docs/DECISIONS.md` 一行一个决策；`docs/BLOCKERS.md` 跳过项与原因。

---

## 4. 项目外修改与审批（按你的要求）

1. 任何子代理认为必须改项目外文件（注册表、系统目录、其他仓库、安装系统软件）时，**不得直接做**，向我提交：改什么、为什么、影响、回滚办法。
2. 我另起一个 auditor 子代理独立审核，只有审核通过且**不需要弹审批**才执行；本会话审批弹窗关闭，需要审批的一律放弃并记 `BLOCKERS.md`。
3. 只读访问（如从 `old app` 拷资源进项目）不算项目外修改，但要记录来源。

---

## 5. 设备与音量纪律（你睡觉期间的硬约束）

- 所有会写设备的测试（音量/音效/灯光/文字/场景）执行前先把音量设为 **0**，结束后保持 **0**，不擅自调回去。
- 设备保持连接，不主动拔插；不做 20 次拔插压测（已有历史结论，不再打扰）。
- 真机测试串行，同一时刻只有一个进程持有 HID。
- **没有真实场景资源时，绝不向真机写壁纸数据**（写坏设备状态的代价高于验收收益）；场景链路只用 FakeBackend 验。
- 每批结束跑一次 `--diagnose`，确认设备仍在线、固件/音量读数正常。

---

## 6. 风险与降级（遇到就按右列处理，不停下来等）

| 风险 | 处理 |
|---|---|
| 5 个播放器无真机 | 按规格实现 + fixture 单测 + 降级 GSMTC；文档标「未验证」；不阻塞其余批次 |
| 无 Inno Setup | 交付 .iss + 静态检查 + 手工步骤；不装系统软件 |
| 无真实场景资源 | 本地导入目录 + 合成 payload 走 FakeBackend；真机不写 |
| 新依赖拉取失败 | 只用已缓存依赖；对应功能降级/跳过并记账 |
| 托盘与 eframe 事件循环冲突 | 托盘用独立 Win32 线程 + crossbeam channel，不引入 `tray-icon`（避免 winit 耦合）；API 不兼容时用隐藏窗口 + 自定义消息兜底 |
| UIA/内存扫描脆弱 | 失败一律降级 + 永久禁用该路径；绝不 panic |
| 时间不够 | 按 P0→P1→P2→P3→P4→P5→P6→P7 顺序截断；每批完成即提交并写文档，任何时刻停下都可交接 |

---

## 7. 需要你确认的 4 件事（不回复就按默认执行）

| # | 问题 | 默认 |
|---|---|---|
| 1 | 是否在 `new app/tutools-halo` 建 git 仓库（便于回滚与验收 diff） | **建** |
| 2 | 5 个播放器本机无法真机验收，是否接受「实现 + fixture 单测 + 降级」，放最后做 | **接受** |
| 3 | 安装器只交付 Inno Setup 脚本，不安装系统软件（无法现场验安装链路） | **接受** |
| 4 | 场景资源改用「本地导入目录」替代 TempoHub 联网下载（项目已明令去掉分发域名） | **接受** |

---

## 8. 交付物

- 代码：按批次提交（每功能一个 commit）。
- 单功能文档：`docs/steps/F01…F22-*.md`（22 份左右，含方案/测试/验收/遗留）。
- 过程台账：`docs/PROGRESS.md`、`docs/DECISIONS.md`、`docs/BLOCKERS.md`。
- 总结：`docs/FINAL_SUMMARY.md` —— 每个功能的开发方案、开发结果、遗留问题；附全量测试/clippy/真机证据。
- 你早上只需看：`PROGRESS.md`（一屏看完进度）→ `FINAL_SUMMARY.md` → 各 `steps/Fxx`（需要细节时）。

---

## 9. 执行顺序与时间（不承诺完成全部，按优先级推进）

```
P0 (20m) → P1 (≤3h) → P2 (≤2h) → P3 (≤3h) → P4 (≤5h) → P5 (≤1h) → P6 (≤1.5h) → P7 (≤1h)
```

- 优先保证 P0–P3 完成（用户可见的功能与数据链路），P4 按时间尽量推进，P5/P6/P7 至少完成文档与总验收。
- 每批结束我会更新 `PROGRESS.md`；你若中途醒来，看它就知道停在哪、下一批是什么。
- 任何一步失败超过两轮，我按 §6 降级并继续，不在一处卡死。
