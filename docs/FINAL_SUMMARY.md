# FINAL_SUMMARY — Tutools-Halo 夜间执行

> 日期：2026-11-15 凌晨到上午。基线：`7b5bb69`（M0–M4，245 tests，7 页可跑）。
> 状态：**U1–U4 + F00–F30 全部 done**；工作区门禁全绿（467 passed / 16 ignored）；真机只读自检通过；F28 隐藏托盘退出与原生文字回时钟、F29 歌词下发延迟、F30 长歌词分页已用硬件探针验证（只写文字/屏幕，未改音量）；F27–F30 未改音量（现场音量 9，用户已调离 0）。
> 台账：[PROGRESS.md](PROGRESS.md)（一表看全）· [DECISIONS.md](DECISIONS.md)（42 条决策）· [BLOCKERS.md](BLOCKERS.md)（3 条环境限制）。

## 1 三分钟了解

1. 界面按 Night Console 重做：深墨底、单一琥珀行动色、Consolas 数字、七页统一组件；三档截图 21 张在 `docs/ui/`，二轮审计 26/35（before 14/35），禁用套路 0。
2. 你点的四个 bug 全部修掉并有真机/单测证据：B1 启动离线（身份回退链 + 回写 selection_id）、B2 窗口按钮（绝对坐标）、B3 卡片溢出（面板强制竖排）、B4 复选框（整行可点 28px）。
3. 五个播放器适配器全部落地：QQ 音乐真机取证（GSMTC-AUMID：女鞋 (Live)/黄子弘凡）、网易云受本环境跨进程限制只做了降级与文案；酷狗/酷我/汽水 fixture 全绿、标注未验证。
4. 基础设施：单实例唤醒、开机自启（HKCU 写入本沙箱被拒，已用工作区外副本取证）、Win32 托盘、字体私有注册 + 族名解析、日志 facade（halo.log 2MB×3 + 内存 2000 行）。
5. 场景、文字、灯光、音量、设置、日志全部接真机读路径；场景下发（CM_ED03）有完整守卫和行内二次确认，但因无真实资源包且红线要求，**没有向真机写壁纸/场景**。
6. 追加交付（F23–F25）：概览按原版「控制中心」重做（三卡自适应、1040–1440 无滚动条）、播放器图标从本机 exe 提取并缓存（未安装时画矢量音符）、QQ 本地 QRC 歌词接入（松花 98→75 行，真机截图 `docs/ui/qq-playing/`）。
7. 运行时三修（F26）：托盘「退出」真正结束进程（不再被关闭到托盘吞掉）、暂停 2 s 让 Halo 回默认时钟（恢复播放立即重发当前行）、外部拖动进度条前后跳都跟随。
8. 音量/音效延迟（F27）：界面写成功即更新，不再等两次回读；工作线程只写滑块最终值。真机单写 633 ms、回读 275 ms，原先 16 档逐条排队到几十秒。
9. 隐藏托盘退出与原生文字回时钟（F28）：托盘事件先原生 ShowWindow 唤醒隐藏窗口；离开歌词时恢复音乐歌词、原生文字和场景/时钟，不再停在最后一帧；454 passed / 16 ignored。
10. 歌词下发延迟（F29）：文字更新改为按批写帧、只排空一次回显，读闭包按请求超时读，歌词槽 250→50 ms；真机一次更新 0.9 s→约 0.04 s，全量 454 passed / 16 ignored。
11. 长歌词分页（F30）：真机探针确认 A106 文字缓冲只有 48 字节，超长不是截断而是整屏黑掉；改为客户端按 32 个半列切页、每页停留 = 本行显示时间 ÷ 页数（1.2–3.5 s），原生通道再按 16 字封顶防黑屏；467 passed / 16 ignored。

## 2 批次与提交

| 批次 | 内容 | 状态 | 提交 |
|---|---|---|---|
| P0 | 基线审计/方向/计划 | done | 7b5bb69 之前 |
| U1–U3 | Night Console 设计系统、组件库、七页重写 | done | c235c15 |
| U4 | 二轮审计 + 三档截图 + 列宽/字体修复 | done | bcd8c13 |
| B1 | 启动离线身份回退 + 窗口最小尺寸 1040×680 | done | a99f917, 0828d2e |
| B2/B3/B4 | 窗口按钮 / 面板布局 / 复选框 | done | c235c15 |
| F01–F05 | 单实例、自启、托盘、字体、日志 | done | e7e5e0c |
| F06 | 设置页补全 | done | 849180c |
| F07 | 封面管线 | done | cdc083b |
| F08 | 手选 LRC | done | 60ff41e |
| F09 | GB18030 | done | 88d9405 |
| F10 | 场景索引 | done | 88d9405 |
| F11 | 场景网格 | done | 978562e |
| F12 | CM_ED03 下发接线 | done | 9e5e0a0 |
| F13 | 场景资源本地导入 | done | 978562e |
| F14–F18 | 五个播放器适配器 | done | 2b55a2d |
| F19/F20 | 发布资源 + Inno Setup 脚本 | done | 96a9e31 |
| F23 | 播放器图标提取与 UI 接线 | done | 61a71fd |
| F24 | 概览「控制中心」重做 | done | 61a71fd |
| F25 | QQ 本地 QRC 歌词 | done | b61948d |
| F26 | 托盘退出/暂停回时钟/进度跟随 | done | 8b519e6 |
| F27 | 音量/音效写入延迟 | done | b3db195 |
| F28 | 隐藏托盘退出 / 原生文字回时钟 | done | 99ca110 |
| F29 | 歌词下发延迟 | done | c9d930d |
| F30 | 长歌词分页 | done | 25f1d2e |
| F21 | 全量验收 | done | 本文 + docs/steps/F21-acceptance.md |
| F22 | 本总结 | done | 本文 |

## 3 每个功能的方案 → 结果 → 遗留

### F00 · B1 启动显示离线
- 方案：设置里的 `selection_id` 是 serial 形态，枚举现在给 path 形态；`DevicePool::connect` 从精确匹配改为「精确 → 同型号唯一 → serial/标签唯一 → 多台拒绝」，成功后回写 selection_id；多台拒绝的理由是盲连会把音量/灯效写到隔壁那台。
- 结果：真机首启日志「serial:…→path:…」并写回；二次启动精确命中、mtime 不变；10 条单测。
- 遗留：serial/标签两条分支只有单测（现场只有一台设备）。

### B2/B3/B4 布局缺陷
- 方案：窗口按钮用标题栏绝对坐标；`widgets::panel` 内部强制 top_down；复选框整行 28px 可点、box 与文案同一中心线。
- 结果：三条布局单测；U4 后 21 张三档截图无裁切，窗口按钮三枚在每页可见。
- 遗留：无。

### U1–U4 Night Console
- 方案：tokens（ink/surface/raised/hairline/text/soft/accent/signal/…）+ 组件（panel/card_header/chip/button/segmented/slider/checkbox/switch/tile/led_strip/media_progress/title_bar/sidebar）+ 七页布局；展示字 26/22、正文 14、数字 Consolas。
- 结果：审计七项 4/4/4/4/3/3/4 = 26（before 14），四类禁用套路清零；U4 修了两栏/三列列宽被 egui item_spacing 叠加撑出画布、日志等宽字体无 CJK 回退两个真缺陷。
- 遗留（2026-11-15 13:2x 补修后）：日志按 `[error]/[warn]` 前缀与中文「失败/错误/警告」着色（保存设置失败已显示红色），筛选同口径；「已暂停」改用中性灰 chip；封面缺图显示「♪ 暂无封面」；日志字号 12px。仍未验证：hover/focus 截图、键盘 Tab 顺序。

### F01 单实例
- 方案：`CreateMutexW` + `FindWindowW` 唤醒已有窗口；GUI 前失败则唤醒并 exit 0。
- 结果：真机双进程 → 第二实例 exit=0、进程数保持 1。
- 遗留：无。

### F02 开机自启
- 方案：HKCU Run 值 `Tutools-Halo`，带 `--autostart`；清理旧值 `HaloLyrics`；设置页开关。
- 结果：非沙箱副本 `--startup-self-test` 写入/读回/删除全通，机器无残留；本会话沙箱拒绝写 HKCU（B-ENV-2）。
- 遗留：桌面会话双击安装后需人工确认一次。

### F03 托盘
- 方案：独立线程 `Shell_NotifyIconW`，四项菜单（显示/连接/断开/退出），关闭到托盘只隐藏，退出才 shutdown（只 Disconnect）。
- 结果：`--tray-self-test` 建/删图标通过；关闭隐藏、托盘退出均真机走过。
- 遗留：托盘菜单在真机的鼠标交互截图未留。

### F04 字体
- 方案：`AddFontResourceExW` FR_PRIVATE + 自己解析 name 表取族名；设置页可选自定义字体文件。
- 结果：msyh.ttc → 族名 Microsoft YaHei UI，展示字体注册成功；修了 `WINDIR` 与环境变量、REG_SZ 尾 NUL 两个坑。
- 遗留：`font_scale_percent` 保留 110 但未应用（zoom 会改变 1100/1280/1440 三档逻辑尺寸，会破坏验收；见 DECISIONS）。

### F05 日志
- 方案：`halo-services` facade，滚动文件 `halo.log` 2MB×3 + 内存环 2000 行；日志页筛选/搜索/跟随/复制/清空。
- 结果：`--self-test` 日志五阶段贯通；U4 修了中文豆腐块。
- 遗留：级别前缀/颜色缺失（见上）。

### F06 设置页
- 方案：启动/外观/歌词与设备/诊断四组 44px 行；诊断含连接状态、刷新、打开日志目录、复制摘要、卸载入口（仅安装版且有 unins*.exe 才显示）。
- 结果：6 条纯函数单测；三档截图；卸载入口按 6 个候选路径实测不存在时隐藏。
- 遗留：`artwork_mode`/`scene_preview_directory` 等字段仍无消费方；`font_family` 无写入来源（只读展示）。

### F07 封面
- 方案：WinHTTP 抓取（3s 解析/连接、6s 接收、重定向、6MB 闸、Content-Type 闸）、EXIF 旋转、640 缩略、16 项/12MB LRU、egui 纹理缓存。
- 结果：16 单测；百度的 PNG 实测 200 → 540×258；概览 132px / 音频 56px 已接。
- 遗留：QQ/网易云接口不提供封面 URL，端到端真机出图未验证；webp 未开、无磁盘缓存、无 ETag。

### F08 手选 LRC
- 方案：Win32 `GetOpenFileNameW`，`decode_text` 自动编码，无时间轴行给明确文案；歌词目录去重保序。
- 结果：9 单测；歌词页手动歌词组。
- 遗留：对话框真机点击未录屏（需要人操作）。

### F09 GB18030
- 方案：`decode_text` 顺序 UTF-8(剥 BOM) → GB18030(CP 54936) → lossy；LRC 解码同序。不新增 crate（encoding_rs 不在离线缓存）。
- 结果：9 单测。
- 遗留：`「女鞋」GBK 字节 C5 AE D0 AC 本身是合法 UTF-8`，UTF-8 优先会读成乱码（与原版 Python 一致），要「猜对」需另立项。

### F10 场景索引
- 方案：`SceneIndex::parse/load`，整份校验（version/product_id/firmware/file_name/64 位 hex/URL 成对/(category,scene) 唯一），未知字段忽略。
- 结果：13 单测；真实资产 189 场景、product 41312、官方 603、9 分类均通过。
- 遗留：资产 `firmware_version="1.0.1"` 与 spec §4.1 的 6.0.3 冲突（F12/F13 未按固件分目录，改用整体匹配）。

### F11 场景网格 / F13 导入
- 方案：本地目录约定 `<dir>/<file_name>` + 可选 `previews/`；3 列自适应（1040→241、1100→261、1280→321、1440→374）；缺文件红 chip；索引缺失给统计文案。
- 结果：8 单测；分类筛选 + 选中态；资源只允许本地导入、不联网。
- 遗留：缺图时预览区只显示占位；索引固件冲突同上。

### F12 CM_ED03
- 方案：`DeviceCommand::ApplyScene` → `apply_scene_resource(PIXELBAR_PRO)`；守卫顺序 未连接 → 型号 41312 → scene≠255 → 1..=8MiB；UI disabled 原因 + 行内二次确认「已写」才允许。
- 结果：8 单测；协议无槽位，用保留号 + 大小上限 + 型号三重守卫代替。
- 遗留：**未向真机下发**（无真实资源包，红线要求）。

### F14–F18 播放器
- 方案：统一 `PlayerAdapter`（poll → PlayerSnapshot，control → PlayerCommand）；网易云/QQ 走窗口 + GSMTC-AUMID 双来源，酷狗/酷我/汽水按原版 Python 移植解析与时钟配对；demo/lxmusic/windows 保留。
- 结果：85 passed / 6 ignored；QQ 真机读到「女鞋 (Live) — 黄子弘凡 / 音乐缘计划3 第2期 / 24.8s / Paused」，来源 GSMTC-AUMID；网易云进程与 AUMID 会话在本环境都不可见，文案区分「未找到进程」与「会话不可读」。
- 遗留：网易云原生内存读取（特征码/+80/+16/f64 位置）只有夹具；QQ UIA 真机布局 descendants=0；酷狗 UIA/快时间轴未移植；汽水 LMDB B 树遍历未接；三个播放器真机未安装（fixture only）；控制命令只做了契约层，未真机验证 play/pause（红线：只读）。

### F19/F20 发布与安装
- 方案：`distribution.json` 如实写 `self_update=false`/`install_reporting=false`（原版 true 但红线禁止）、`load_checked` 惰性报错不 panic；ico 16/32/48/64/256；`check-packaging.ps1` 校验三处版本一致；`installer/tutools-halo.iss`（AppId、{autopf}\Tutools-Halo、[Files] exe+两个 json+图标、卸载默认保留用户数据、autostart 任务写 HKCU Run）。
- 结果：`packaging ok 0.1.0`、`installer check ok`（-RequireExe 也过）；红线字符串只在检查清单与文档里。
- 遗留：**无 iscc，未编译安装包**；.iss 全 ASCII 无中文 isl；卸载器删除范围只在 {app}\assets。

### F23 播放器图标
- 方案：`halo-win::player_icons` 按 Toolhelp → App Paths（HKCU/HKLM/WOW6432Node）→ 开始菜单/桌面 .lnk 找 exe，再 SHDefExtractIconW/ExtractIconExW 取 256/64/48/32 图标；`halo-app::player_icons` 后台线程取一次、按 key 缓存纹理。
- 结果：QQ 与网易云真机均 256×256 RGBA，颜色/朝向/透明目检正确；`cargo test -p halo-win` 26+16 passed，clippy 干净。
- 遗留：酷狗/酷我/汽水/lxmusic 本机未安装，只有「找不到返回 None」路径；失败结果不重试（重启应用才再取）；只取 exe 的 index 0 图标。

### F24 概览控制中心
- 方案：标题 + 7/5 双卡 + 通栏歌词；`ui/mod.rs` 让概览不走 ScrollArea，卡片用 `panel_fixed` 精确占高；`available = max_rect.bottom - cursor - 16`，歌词卡 `clamp(25%, 132, 176)`；卡片内高 <340 走紧凑档（4 px 间距、封面按剩余高度反算）。
- 结果：1040/1100/1280/1440 四档截图全部无裁切、无滚动条（`docs/ui/overview-new/`）；无曲目时显示真实播放器图标 + 操作提示；歌词页空态同风格；封面左下角加播放器徽标。
- 遗留：拖动窗口实时重排未逐帧录屏；封面徽标因无封面 URL 源没有端到端真实图；150%/4K DPI 未验证。

### F25 QQ 本地 QRC 歌词
- 方案：修正 11 字节魔数 + 128 字节循环 XOR → 8 字节 3DES → zlib → XML → `LyricContent` 反转义；新增 `QrcCache`（APPDATA/LOCALAPPDATA + WebkitCachePath.ini 派生目录，`_qm` 优先、歌手规范化、时长 ±2s、5s 扫盘节流）；`QqMusicPlayer` 三个 poll 出口统一回填。
- 结果：真机松花 98 行（前 23 行歌名/词曲/版权）→ 75 行正文，首句 `[00:09.910]小皮球 架脚踢`；女鞋 32 行、首句 24.611s；概览显示「LRC 实时同步 · 75 行」；103 passed / 8 ignored。
- 2026-11-16 修订：按用户要求取消首部元数据过滤（与原版 `qrc_text_to_lrc` 一致），松花恢复 98 行、女鞋 46 行，开头会显示「歌名 - 歌手」「词：…」「曲：…」。
- 遗留：~~元数据过滤是启发式~~（已取消）；`_qmts`/`_qmRoma` 无真实样本；歌名带 feat./版本后缀可能匹配不到；无文件系统监听。

### F26 运行时三修
- 方案：托盘退出置 `quit_requested` 绕过 close_to_tray；暂停 2 s 清歌词槽并发 `LeaveLyricMode`，恢复播放重发当前行；进度上报后拖 >750 ms、前拖 ≥1 s 直接采信，小幅差异仍防抖。
- 结果：三条单测 + 全量门禁 **451 passed / 16 ignored**，clippy 干净；release 已包含三处改动。
- 遗留：**界面行为未复测**——QQ 未运行、截图被前台浏览器遮挡、PrintWindow 脚本被只读 `$PID` 拦住；需用户按 F26 §4 的三步验一次。

### F27 音量/音效延迟
- 方案：界面路径只写不立刻回读，写成功即采用请求值；工作线程 `coalesce_volume` 把排队中的连续音量命令收敛为最后一个值，非音量命令进 `pending` 保持顺序；`SetVolumeAndConfirm` 只给 `--self-test`。
- 结果：两条合并单测 + 全量门禁 **453 passed / 16 ignored**，clippy 干净；真机探针 `set_sound_mode(Movie)`=633 ms、`query_audio_state`=275 ms（未改音量）。
- 遗留：界面端到端未复测；单条写入仍是设备侧 ~0.6 s，若单击音效仍嫌慢，下一步改成写后延迟一次刷新。

### F28 隐藏托盘退出与原生文字回时钟
- 方案：托盘线程先调 `show_main_window`（FindWindowW + ShowWindow/SW_SHOWNOACTIVATE），再发 viewport 消息，让隐藏窗口的 update 恢复；`hidden_to_tray` 记录原本隐藏状态，Toggle 执行完重新隐藏。歌词侧 `restore_lyric_display` 按原版顺序恢复音乐歌词 → 原生文字（仅改过时）→ last_scene/Clock，清 pending；`shutdown` 先 Leave 再 Disconnect。
- 结果：隐藏窗口托盘退出、托盘显示、Toggle 隐藏三套脚本 exit 0；歌词自检「已还原设备文字」；CM_EE 原生文字离开后由 mode 2 回到 mode 1 时钟；新增 1 条设备单测；**454 passed / 16 ignored**，clippy 干净；release 7,299,072 bytes smoke 通过。
- 遗留：QQ 实际暂停的界面端到端未验证（QQ 主窗口隐藏、`--player-self-test` 报未找到），需用户用 release 按 F28 §7 复测；现场音量 9，本轮未写音量。
- 详见 [docs/steps/F28-hidden-tray-clock.md](steps/F28-hidden-tray-clock.md)。

### F29 歌词下发延迟
- 方案：`write_frames` 连续写文字/效果/对齐（或歌词/开关/布局）后只 `drain_for(30)` 一次；IO 读闭包改用请求里的单包超时，不再硬编码 1200 ms；`LYRIC_TICK_MS` 250→50。根因是 `drain_for(120)` 被 1200 ms 读超时拖成 ~630 ms，一次 3 帧更新约 0.9 s。
- 结果：真机发送侧 native 636.6/908–918 ms → 38–48 ms，lyric 900–918 → 37–41 ms，restore 3357 → 165 ms；连续 5 次更新后恢复查询仍正确；454 passed / 16 ignored，clippy 干净；debug/release 的 `--lyric-self-test` 均通过（release 7,300,608 bytes）。
- 遗留：QQ/网易云实际播放的界面端到端未复测（本环境 QQ 主窗口隐藏），需用户播放带歌词的歌确认；30 ms 是经验窗口，若偶发查询读到旧回显先调回 60–120 ms。
- 详见 [docs/steps/F29-lyric-latency.md](steps/F29-lyric-latency.md)。

### F21 验收
- 结果：F21 当轮 workspace test 423 passed / 8 ignored；F23–F28 合并后复跑 **454 passed / 16 ignored**（新增 31 条），clippy -D warnings 全绿；release 构建 41.70s；release 七页三档 21 张 smoke；`--self-test-readonly` 真机通过（音量 0、无写命令）；打包/安装器静态校验通过。
- 详见 [docs/steps/F21-acceptance.md](steps/F21-acceptance.md)。

## 4 证据索引

| 类别 | 位置 |
|---|---|
| 每功能步骤文档 | `docs/steps/F00…F29-*.md`（29 篇） |
| 追加 UI 证据 | `docs/ui/overview-new/`（1040–1440 四档概览）、`docs/ui/icon-demo/`（真实/默认图标）、`docs/ui/qq-playing/`（QQ 75 行真机） |
| UI 方向/审计/截图 | `docs/ui/DESIGN_DIRECTION.md`、`AUDIT-before.md`、`AUDIT-after.md`、`U1-U3-implementation.md`、`U4-evidence.md`、`*.png`（21 张 debug 三档） |
| release smoke | `docs/f21-smoke/*.png`（21 张，release 构建 + 真实数据目录） |
| 最小尺寸 | `docs/ui/*-1040.png`（7 张，1040×680 逻辑，物理 1300×850） |
| 门禁日志 | `target/f21-tests.log`（本机，不入库） |
| 台账 | `docs/PROGRESS.md`、`docs/DECISIONS.md`、`docs/BLOCKERS.md` |

## 5 环境限制（不是代码问题，需要你在桌面会话补一刀）

| 编号 | 现象 | 你要做什么 |
|---|---|---|
| B-ENV-1 | 本执行环境只看到 42/420 进程、OpenProcess 跨进程被拒、QQ 窗口 UIA 子元素为 0 | 桌面会话打开网易云播放后跑 `target\release\halo.exe --player-self-test --player netease`，把输出给我 |
| B-ENV-2 | HKCU Run 写入被沙箱拒绝 | 桌面双击安装/运行后确认 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 出现 Tutools-Halo |
| B-ENV-3 | 真实 `%LOCALAPPDATA%\Tutools-Halo` 在本沙箱不可写（日志有 os error 5） | 桌面会话改任一设置重启确认持久化；工作区内 `--data-dir` 已验证可写 |
| 安装包 | 本机无 Inno Setup | 装 iscc 后编译 `installer/tutools-halo.iss`，按 F20 文档核对安装/卸载 |
| 真机下发 | 无真实场景资源包 | 准备好资源包后按 F12 文档走一次（先确认壁纸红线已解除） |

## 6 与原始需求的有意偏差（都已记账）

1. **不做联网更新/上报**：`distribution.json` 两个开关写 false（原版 true），没有 update.xinshentu.top / service-config 代码。
2. **不做赞赏/关于/反馈**；未实现 A106 的 CM_17 与三档亮度；未放行 PixelBar AI。
3. **字体缩放不生效**：保留字段与只读说明，避免 zoom 改变三档逻辑尺寸破坏 1100 验收。
4. **播放器 key `cloudmusic` → `netease`**（本项目内部统一；UI 显示「网易云音乐」）。
5. **minimize_on_start 放 AppSettings 根**（任务书写的 window 下，仓库 schema 本来就在根）。
6. **场景资源只允许本地导入**（原版 TempoHub 下载已去掉）。
7. **真机自检默认写读回音量，新增 `--self-test-readonly`** 以满足「测试期间音量保持 0」。
8. **QRC 首部元数据按启发式削掉**（含「歌名 - 歌手」行），女鞋首行因此是 24.611s 的第一句歌词，而不是 0 秒的歌名；比原验收「首行歌名」更接近听感，已记账。
9. **播放器图标失败不重试**：取不到就固定画默认音符，避免每帧探测受保护进程；重启应用可重取。
10. **暂停 2 s 回默认时钟**：原 `spec_lyrics_ui` §4.7/§4.8 只要求暂停退化为 Center、离开歌词模式限切换/关同步/无歌词/断开；用户实测要求暂停回时钟，因此新增延时恢复，短暂暂停不闪屏。

## 7 建议的下一步（按价值排序）

1. 桌面会话补齐 B-ENV-1/2/3 三项人工验证 + 用 iscc 编译安装包。
2. 真实场景资源准备好后，先在一个可回滚的条件下跑一次 CM_ED03，并录下发字节与设备表现。
3. 网易云：若内存读取长期不可用，考虑只用 GSMTC 会话（标题/进度/控制）并明示「无原生位置」。
4. 封面：加磁盘缓存与 ETag；QQ/网易云若后续提供封面 URL 直接复用现有管线。
5. UI：日志级别颜色、暂停态换色、封面空态文案（U4 遗留 3 条，成本很低）。
6. QRC：补 `_qmts`/`_qmRoma` 真实样本；歌名匹配加 feat./版本后缀归一化；考虑目录文件监听替代 5 s 轮询。

## 8 结论

夜间目标全部完成：四个 bug 关闭、九项基础设施/功能落地、五个播放器、场景与下发、发布与安装脚本、七页 UI 重做与二轮审计、概览控制中心重做、播放器图标、QQ 本地 QRC 歌词、运行时三修、音量/音效延迟修复、隐藏托盘退出与原生文字回时钟、歌词下发延迟，全量门禁绿（454 passed / 16 ignored）。
未验证项都写了「为什么没验」「怎么验」，没有用 fixture 冒充真机、没有用文案冒充功能。
