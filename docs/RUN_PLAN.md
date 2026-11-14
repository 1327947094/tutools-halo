# 剩余功能开发方案 v2（UI 重设计 + 夜间执行）

> 更新时间：2026-11-15 04:05（Asia/Shanghai）
> 状态：**待你确认后开始**。git 基线、UI 审计、截图、播放器复核已完成（见 §0）。
> 依据：README.md、PLAN.md、docs/RUST_REWRITE_PLAN.md、reports/spec_*.md、docs/ui/AUDIT-before.md、docs/ui/DESIGN_DIRECTION.md。

---

## 0. 已完成的准备（不需要你操作）

| 项 | 证据 |
|---|---|
| git 基线 | new app/tutools-halo 已 git init，基线提交 7b5bb69（91 个文件，target 已忽略） |
| 7 页基线截图 | docs/ui/before-{overview,audio,lyrics,screen,lighting,settings,logs}.png（DPI-aware，1600×1025 @125%，即 1280×820 逻辑） |
| 截图脚本 | scripts/capture-window.ps1（修正了 DPI 虚拟化导致的裁切误判） |
| UI 审计 | docs/ui/AUDIT-before.md：七项评分 + 4 个真实缺陷 + 命中 4 条禁用套路 |
| UI 方向 | docs/ui/DESIGN_DIRECTION.md：Night Console / 夜航控制台，tokens / 外壳 / 七页布局 / 状态 / 验收 |
| 播放器复核 | 网易云 3.0.12（D:\\CloudMusic，3 进程，桌面歌词窗口）；QQ 音乐 22.16（D:\\QQMusic，**正在播放「女鞋 (Live) — 黄子弘凡」**） |
| 设备 | 在线：花再 Halo 2026 款 · 37350A；固件 1.0.1；音量 6；灯光 array=32 |

> 说明：此前「本机没装播放器」的结论是错的，已按进程+注册表复核并纠正。P4 的 netease / qqmusic 可以真机验收。

---

## 1. 基线上必须先修的 4 个真实缺陷（不是审美问题）

| # | 现象 | 根因 | 归属 |
|---|---|---|---|
| B1 | 启动显示「设备离线」，实际设备在线 | 持久化 selection_id 是 serial:...，当前枚举是 path:...，精确匹配失败（controller.rs:91-101 / device_worker.rs:374-390） | P1 第一项 |
| B2 | 窗口右上角没有最小化/最大化/关闭 | title_bar 的 right_to_left 布局另起一行，按钮被 68px 高度裁掉（widgets.rs:12-35） | U1 |
| B3 | 概览卡内容溢出、歌词逐字竖排 | glass_card 继承父级 horizontal 布局，卡片内未强制 vertical（widgets.rs:162-182） | U1 |
| B4 | 复选框方块在上、标签在下 | checkbox 先画 18×18 再画 label（widgets.rs:454-482） | U1 |

---

## 2. UI 重设计（你本次明确要求，排第一）

方向：**Night Console（夜航控制台）**——近黑石墨底、1px 细线、唯一琥珀行动色，30 段 LED 光谱是唯一彩色元素；去掉紫蓝渐变与玻璃拟态。完整 tokens 见 docs/ui/DESIGN_DIRECTION.md。

| 批次 | 内容 | 验收 |
|---|---|---|
| U1 | 设计 token + 外壳（标题栏/侧栏）+ 组件库（Panel/Button/Segmented/Slider/Checkbox/Switch/StatusChip/LEDStrip/EmptyState）+ 概览页 + 修 B2/B3/B4 | 1100/1280/1440 三档截图无裁切；窗口按钮可见可用；概览无竖排；新增布局快照测试或等价断言 |
| U2 | 音效与音量 / 歌词 / 屏幕 / 灯光 四页重排（含空态、禁用态、焦点态） | 每页三档截图；hover/focus/empty 证据；滑块/复选整行可点 |
| U3 | 设置 / 日志两页重排 + 全局状态规范（Toast/InlineError/Empty） | 设置页无溢出、行式布局；日志 1000 行/秒不卡 |
| U4 | ds-design-audit 二轮：前后评分并排 + 修正剩余项 | 七项 ≥3、无禁用套路、无横向滚动 |

**UI 验收口径**：桌面程序按 1100×700 最小、1280×820 默认、1440×900 大三档截图；正文对比度 ≥4.5:1；焦点环可见；点击区 ≥32（触控 44 口径在此注明不适用）。

---

## 3. 功能批次（UI 之后，或与 UI 并行）

### P1 基础设施接线（M6 前半）
| 编号 | 功能 | 验收 |
|---|---|---|
| F00 | 修 B1：自动连接按 VID:PID 唯一候选回退 + 成功后回写 selection_id | 启动即显示在线；serial/path 两种 id 单测 |
| F01 | 单实例 + 唤醒 | 二次启动只留一个进程、窗口前置 |
| F02 | 开机自启（Run 键，写前删 HaloLyrics）+ --autostart 最小化 | reg query 只有一条；取消即删 |
| F03 | 托盘（Win32 Shell_NotifyIcon 独立线程，不引 tray-icon）+ 关闭到托盘 | 托盘菜单四项；关窗存活；托盘退出走 pause() |
| F04 | 字体私有注册 + 族名 + 设置页选择 | 选字体重启仍生效；msyh.ttc 族名单测 |
| F05 | 日志贯通（log::Log → RollingFile + 2000 行环） | --self-test 后日志有连接/音量/断开行 |
| F06 | 设置页补全（数据目录、版本、卸载入口、恢复默认、诊断） | 每项有反馈；无安装器时卸载入口隐藏 |

### P2 封面与歌词入口
| F07 | 封面管线（URL 四拒 / 下载 / EXIF / 640 / LRU 16 项 12MB）+ 概览显示 | 4 条拒收单测；LRU 单测；切歌 50 次内存不涨 |
| F08 | 手选 LRC + 歌词目录管理 | 选中即生效并持久化；坏文件内联错误 |
| F09 | GB18030（encoding_rs 替换占位实现） | GBK 样例正确；UTF-8/16 不回归 |

### P3 场景资源与屏幕页
| F10 | 场景索引解析（assets 里已有 scene-preview-index-a160.json）+ 身份计算 | 107KB 索引解析、损坏不 panic、golden |
| F11 | 屏幕页场景网格 + 预览占位 + 选中态 | 网格可滚动；空资源目录有指引 |
| F12 | CM_ED03 下发接线（FakeBackend 全流程、槽位/型号守卫） | 帧顺序、槽位满、A106 拒发；**无真实资源不写真机壁纸** |
| F13 | 场景资源本地导入目录（替代 TempoHub 联网下载） | 目录增删、缺文件/型号不符文案 |

### P4 播放器适配器（netease / qqmusic 可真机验收）
| F14 | netease（内存扫描 + 失败降 GSMTC） | 真机：读到当前曲目/进度；签名失效时降级不崩 |
| F15 | qqmusic（窗口探测 + QRC DES） | 真机：读到「女鞋 (Live)」与进度；QRC 明文对照 |
| F16 | kuwo（共享内存双读 + COPYDATA） | fixture 单测；未装播放器，标注未验证 |
| F17 | kugou（UIA + KRC + 6 级降级） | fixture 单测；UIA 毒化 fail-closed |
| F18 | soda（LMDB 只读 + msgpackr + GSMTC 外推） | fixture 单测；未验证 |

> 真机口径：测试前把设备音量置 0，结束时保持 0；不暂停/不切歌用户的播放器（只读探测，控制命令仅在专门验收时发）。

### P5 打包
| F19 | assets/图标/distribution.json/版本一致 | 全工程 grep 无 update.xinshentu.top / service-config |
| F20 | Inno Setup 脚本（无 iscc，交付脚本 + 静态校验 + 手工步骤） | 脚本字段完整；卸载入口与 F06 对齐 |

### P6 终审
| F21 | 全量 test + clippy -D warnings + 7 页 smoke + 真机自检（音量 0） | 全绿证据 |
| F22 | FINAL_SUMMARY.md（每功能：方案/结果/遗留）+ PROGRESS/DECISIONS/BLOCKERS | 你早上可直接读 |

---

## 4. 子代理与并行

| 角色 | 职责 | 约束 |
|---|---|---|
| ui-dev | 按 DESIGN_DIRECTION 做 U1–U3；先读 skill（ds-design）与审计文档 | 只改 app/ui 层；不改协议/设备语义 |
| ui-audit | ds-design-audit 二轮评分 + 截图对比 | 不改代码，只出结论 |
| dev | 各功能实现 + 自测 + step 文档 | 不改项目外文件；不装软件 |
| acceptance | 独立复核：规格 + diff + 重跑测试 + 契约逐条 | 不改业务代码，发现问题退回 |
| auditor | 项目外修改/系统操作审核 | 通过才执行；需审批的一律放弃并记账 |

- **并行**：Stream A（halo-app：U1→U2→U3→P1→P2→P3）与 Stream B（halo-players：F14→F15→F16→F17→F18）文件集不重叠，可同时跑；cargo 构建锁会让两者排队，属预期。
- **串行**：所有真机测试；同一时刻只允许一个进程持有 HID。
- 每个功能固定：任务书 → dev 自测 → acceptance 独立复核 → 我提交 + 文档；同一问题两轮不过即记 BLOCKERS 跳过。

---

## 5. 设备与音量纪律

- 所有写设备的测试前先把音量置 **0**，结束后保持 **0**（你睡觉期间不突然出声）。
- 设备保持连接；不做拔插压测。
- **没有真实场景资源时，不向真机写壁纸数据**；场景链路只用 FakeBackend。
- 播放器只读探测优先；需要发控制命令的验收单独标出，且验证后恢复原状态（播放/暂停）。
- 每批结束跑一次 --diagnose，确认在线与固件读数。

---

## 6. 风险与降级

| 风险 | 处理 |
|---|---|
| netease 3.0.12 与反编译版本不一致 | 签名失效即降 GSMTC，记录为已知降级；不阻塞 |
| QQ 音乐 QRC 无法对照明文 | 用当前播放歌曲做端到端验证；失败降级空歌词并记录 |
| kuwo/kugou/soda 未安装 | 只做 fixture 单测 + 降级；文档标注未验证 |
| 无 Inno Setup | 交付 .iss + 静态检查 + 手工步骤；不装系统软件 |
| 无真实场景资源 | 本地导入 + FakeBackend；真机不写 |
| 托盘与 eframe 事件循环冲突 | 独立 Win32 线程 + crossbeam channel；不引 tray-icon |
| 时间不够 | 顺序 U1→U2→U3→P1→P2，P3/P4/P5 按剩余时间；每批完成即提交并写文档 |

---

## 7. 需要你确认（不回复就按默认）

| # | 问题 | 默认 |
|---|---|---|
| 1 | UI 方向采用 Night Console（近黑 + 琥珀 + LED 光谱），放弃现有紫蓝玻璃 | **采用**；不满意可只换 token，不动结构 |
| 2 | UI 重设计排第一，功能批次随后 | **是** |
| 3 | netease/qqmusic 做真机验收，其余三个标注未验证 | **是** |
| 4 | 场景资源用本地导入目录替代 TempoHub 下载 | **是** |

---

## 8. 交付物

- 代码：每功能一个 commit（基线 7b5bb69 之后）。
- UI：docs/ui/DESIGN_DIRECTION.md、AUDIT-before.md、after 截图、U1–U4 文档。
- 功能：docs/steps/Fxx-*.md（方案/改动/测试/验收/遗留/耗时）。
- 台账：docs/PROGRESS.md、docs/DECISIONS.md、docs/BLOCKERS.md。
- 总结：docs/FINAL_SUMMARY.md。

## 9. 秩序与时间

U1（≈2h）→ U2（≈2h）→ U3（≈1h）→ U4（≈0.5h）→ P1（≈3h）→ P2（≈2h）→ P3（≈3h）→ P4（≈3h）→ P5（≈1h）→ P6（≈1h）。
夜间优先保证 U1–U4 + P1；其余按时间推进，任何时刻停下都能从 PROGRESS.md 接上。
