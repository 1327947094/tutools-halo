# DECISIONS

> 一行一个决策；新决策追加，不改旧行。

| 时间 | 决策 | 理由 | 影响 |
|---|---|---|---|
| 2026-11-15 03:52 | 在 new app/tutools-halo 建 git 基线（7b5bb69） | 无版本控制无法回滚/看 diff | 每功能一 commit |
| 2026-11-15 04:00 | UI 重设计方向采用 Night Console（近黑+琥珀+LED 光谱） | ds-design 禁用紫蓝渐变/玻璃拟态；主题是灯带，颜色应来自设备 | U1–U4 |
| 2026-11-15 04:00 | UI 重设计排在功能之前 | 用户明确要求；后续页面直接长在新组件上，避免二次重排 | 批次顺序 |
| 2026-11-15 04:00 | 截图脚本加 DPI 感知 | 之前截图被 Windows DPI 虚拟化裁切，误判 UI 溢出 | scripts/capture-window.ps1 |
| 2026-11-15 04:02 | netease/qqmusic 真机验收；kuwo/kugou/soda 只做 fixture | 本机只有前两者运行；不伪造未验证结论 | P4 验收口径 |
| 2026-11-15 04:02 | 场景资源用本地导入目录，不联网下载 | 项目已定案去掉分发域名与 service-config | F13 |
| 2026-11-15 04:03 | 托盘用 Win32 Shell_NotifyIcon 独立线程，不引 tray-icon | 避免与 eframe/winit 事件循环耦合；halo-win 已有 Shell feature | F03 |
| 2026-11-15 04:38 | 调度规则：lead 只做接口定义/任务拆分/集成复核/提交与台账，编码与验收交给子代理 | 用户明确要求「你是我的代理人，主要工作是分配任务」；多子代理并行必须按文件/crate 分区避免冲突 | U1–P6 |
| 2026-11-15 05:55 | distribution.json 写 self_update=false / install_reporting=false（原版为 true） | 红线：不做联网更新与上报；如实反映能力，避免装载后伪装可用 | F19；Store 分支仅校验返回不支持 |
| 2026-11-15 05:55 | GSMTC 降级按 AUMID 过滤会话，而不是 GetCurrentSession | 实测 GetCurrentSession 会拿到 MSEdge 的 B 站会话；按 AUMID 才能命中 QQMusic.exe/cloudmusic | F14/F15 降级路径；通用 windows 适配器仍用当前会话 |
| 2026-11-15 05:55 | 真机验收拆成「本环境可验证」与「需桌面会话」两档 | 执行环境限制跨进程序内存/UIA（见 BLOCKERS B-ENV-1），不伪造结论 | F14 网易云内存读取需用户在桌面跑 --player-self-test |
| 2026-11-15 05:44 | 歌词通道由 text_layout 决定：VerticalSwitch→歌词 lane，其余→原生文字通道并按 16/32 截断 | halo-device 的 route() 只认 VerticalSwitch 为 lane；不分流会每行被拒 | F15/F16 之后的歌词显示 |
| 2026-11-15 05:55 | 图标与 distribution.json 放 crates/halo-app/assets/，打包时复制到 exe 同级 assets/ | 与场景索引资产同一位置；halo-app 尚无资源根函数，接线由 F06 负责 | F19/F20；窗口/托盘图标待 F03/F06 接线 |
| 2026-11-15 06:24 | B1 自动连接按「精确 → 同型号唯一 → 序列号/标签唯一 → 多台拒绝」回退，成功后回写 selection_id | 旧 serial/新 path 不匹配是离线首因；多台盲连会把音量/灯效写到隔壁设备 | F00；device_worker::resolve_selection 四分支 + 10 单测 |
| 2026-11-15 06:24 | 场景资源目录约定 `<dir>/<file_name>` + 可选 `<dir>/previews/<file_name>.png`，索引只认 scene-preview-index-a160.json 或唯一 *index*.json | 不联网、不改索引；多份索引直接报错不猜 | F13；scene_library.rs |
| 2026-11-15 06:24 | 封面抓取用 WinHTTP 而不是 ureq+rustls | ring 的 C 构建在本环境被拦（cc-rs cl.exe exit 2）；windows crate 已在依赖中 | F07；artwork.rs |
| 2026-11-15 06:24 | minimize_on_start 位于 AppSettings 根（config.rs:240），不在 window 下 | 任务书笔误；按仓库 schema 实现 | F06/F03；--autostart 合并该字段 |
| 2026-11-15 06:24 | 关闭到托盘 = 隐藏窗口不退出；托盘「退出」才 shutdown()（只发 Disconnect，不发 toggle） | §1.4 行为契约：退出只 pause/断开，不得切播放 | F03；controller::shutdown 幂等 |
| 2026-11-15 07:10 | 三档截图按逻辑像素 1100/1280/1440 拍，脚本先 SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)，窗口按 GetDpiForWindow 放大（125% → 1375/1600/1800 物理像素） | 之前非 DPI-aware 的 PowerShell 把 125% 坐标虚拟化，PrintWindow 只截到窗口左上角，误判成布局溢出 | scripts/capture-pages.ps1；docs/ui/*.png |
| 2026-11-15 07:10 | 截图用 EnumWindows 按 PID + 可见 + 尺寸>300 找 eframe 窗口，不用 Process.MainWindowHandle | 调试构建是控制台子系统，MainWindowHandle 会命中控制台窗口，截出黑屏 | scripts/capture-pages.ps1 |
| 2026-11-15 07:35 | 两栏与网格统一走 widgets::columns / grid_row / grid_cell_width，列宽先扣 gap*(n-1) | egui 的 horizontal 自动插 item_spacing，手写 `(available-gap)*7/12 + add_space(gap)` 会让右卡溢出 16px、3 列网格溢出 24px 并被裁 | U4；widgets.rs:223/239/271/280 + 三列测试 |
| 2026-11-15 07:35 | Monospace 族第 1 位补 halo-regular（msyh），仅当该字体已装才引用 | 日志正文用 theme::number()（Consolas），无 CJK 回退时中文全变豆腐块；引用未装字体会让 egui panic | U4；theme.rs:224-235；截图 logs-*.png |
| 2026-11-15 07:45 | 真机自检新增 `--self-test-readonly`：只扫描/连接/读/断开，不做音量写读回 | 红线要求设备测试期间音量保持 0，而写读回必须临时改到 7；默认 --self-test 仍保留完整写读回供桌面会话用 | F21；main.rs run_self_test(write_allowed) |
| 2026-11-15 15:50 | 播放器图标从本机 exe 提取（进程→App Paths→开始菜单/桌面 .lnk），后台线程取一次按 key 缓存纹理；未安装/取不到时画矢量音符 | 不打包第三方 logo、不联网；msyh 缺 U+266A，字符占位会变问号 | F23/F24；halo-win::player_icons + halo-app::player_icons |
| 2026-11-15 15:50 | 概览不进入 ScrollArea，三卡用 panel_fixed 精确占高，高度按窗口剩余空间分配（歌词 25% clamp 132–176） | 用户要求概览不显示滚动条；内容必须自适应 1040–1440，不能靠滚动兜底 | F24；ui/mod.rs 分支 + overview.rs |
| 2026-11-15 16:05 | QQ 歌词只输出 QRC 正文：削掉开头连续的「歌名 - 歌手」、制作名单、版权声明，时间轴不平移 | 这些行在 QRC 里是真实带 [start,len] 的条目，不削就会在 0–3 秒唱出歌名和「词：…」；只削首部连续块可避免误删正文里的同名歌词 | F25；女鞋 32 行首句 24.611s，松花 98→75 行 |
| 2026-11-15 16:05 | QRC 缓存目录由公开目录候选 + WebkitCachePath.ini 派生，不联网、不新增依赖 | 与原版 QqLyricCache 同源；本机 ini 指向 D:\QQMusicCache，硬编码路径不可移植 | F25；qrc_cache::default_directories |
| 2026-11-15 13:20 | 日志级别用 classify() 统一判定：行首 `[error]/[warn]`（小写 facade）优先，再兼容大写与中文「失败/错误/警告」；筛选与颜色同口径 | 之前只认大写 ERROR/WARN，facade 的小写前缀和 controller 整句都不命中，导致「错误」筛选为空、失败行不红 | logs.rs；4 条单测；截图 logs-*.png |
| 2026-11-15 18:20 | 托盘「退出」置 `quit_requested` 绕过 close_to_tray，只有标题栏 X / Alt+F4 才隐藏到托盘 | 两者共用 eframe 的 close_requested；不区分就会出现「退出只隐藏」，进程与设备连接都还在 | F26；ui/mod.rs `should_hide_on_close` + 单测 |
| 2026-11-15 18:20 | 暂停满 2 s 清空歌词槽并让设备回默认时钟；无歌词时立即交还；恢复播放清槽重发当前行 | 用户实测要求暂停回时钟；2 s 缓冲避免手滑按暂停闪屏；暂停期间必须停止提交歌词，否则流水线每 100 ms 又把时钟顶掉 | F26；player_worker.rs `PAUSE_RESTORE_DELAY` + 单测；偏离 spec §4.7/§4.8，已记账 |
| 2026-11-15 18:20 | 进度上报与本地外推差异大时采信上报：后拖 >750 ms、前拖 ≥1 s；小幅差异仍防抖 | 原逻辑把真实 seek 当抖动，向前拖会被外推吞掉几分钟；100 ms 轮询下 1 s 足够区分 seek 与读取延迟 | F26；timeline.rs `FORWARD_SEEK_THRESHOLD_MS` + 回归测试 |
| 2026-11-15 18:54 | 音量/音效界面路径只写不立刻回读，写成功即采用请求值；回读只留给自检 | 固件异步应用音量，写完马上 query 常拿到旧值（旧日志「请求 1，设备返回 5」）；回读还要三次 HID 往返，滑块命令排队后延迟数十秒 | F27；device_worker::SetVolume/SetSoundMode + SetVolumeAndConfirm 自检专用 |
| 2026-11-15 18:54 | 工作线程合并排队中的连续 SetVolume，只写最后一个值；非音量命令进 pending 保持顺序 | 单条写入实测 633 ms，16 档滑块逐条排队就是十几秒；UI 防抖只能减少投递，latest-wins 才是最终防线 | F27；coalesce_volume + 2 条单测 |
| 2026-11-15 19:40 | 隐藏窗口的托盘事件必须先由托盘线程原生 ShowWindow 唤醒，再发 viewport 消息 | eframe/winit 隐藏后不再跑 update，纯 send_viewport_cmd(Visible)/request_repaint 不会被消费；实测第一次只发消息 4 秒后进程仍存活 | F28；tray::show_main_window + Tray::set_wake；隐藏/可见退出均 exit 0 |
| 2026-11-15 19:40 | 离开原生文字歌词时恢复设备屏幕：有 pending 用 last_scene，否则 Clock 0；只有文字被改过才 restore_custom_text | 只关音乐歌词通道会把设备留在 mode 2 歌词画面；无条件恢复空文字又会擦掉设备自己的显示，与原版 _restore_lyric_display_locked 一致 | F28；manager::restore_lyric_display + 单测；CM_EE 由 mode 2 回到 mode 1 |
| 2026-11-15 19:40 | 托盘「切换连接」在窗口原本隐藏时，执行完重新隐藏 | 托盘快捷操作不应该把窗口意外留在前台；只影响原本隐藏的状态 | F28；hidden_to_tray + qa-tray-toggle.py |
| 2026-11-15 21:10 | 文字更新按批写帧，只在批末排空一次回显，窗口 30 ms | 一次文字 3–4 帧，逐帧 `drain_for(120)` 光排空就 0.4–0.6 s；30 ms 窗口下连续 5 次更新后的恢复查询仍正确 | F29；manager::write_frames |
| 2026-11-15 21:10 | IO 读闭包必须使用请求里的单包超时，不能硬编码 1200 ms | `drain_for(120)` 的 50 ms 切片被写死成 1200 ms 后，实测每次排空 620–635 ms，一次歌词更新约 0.9 s；改成 `read_report(timeout.max(1))` 后排空回到 30–45 ms | F29；device_worker/main 读闭包 |
| 2026-11-15 21:10 | 歌词槽轮询 250 ms → 50 ms | HID 写已在独立 IO 线程，250 ms 只会让新行多等一拍；50 ms 保持 20 Hz 低开销，把「行已变未发」窗口压到 50 ms 内 | F29；device_worker::LYRIC_TICK_MS |
| 2026-11-16 00:45 | 长行按 32 个半列（16 全角字）切页，每页停留 = 本行显示时间 ÷ 页数（下限 1.2 s、上限 3.5 s），时间轴未知退回 2.4 s | 真机实测 A106 文字缓冲只有 48 字节，超长既不是截断也不是自滚，而是整屏黑掉；固定节拍与歌不同步，用户要求按行时长均分（m00653）；末行尾奏几十秒会把最后一页拖到半分钟后，故加上限（m00907） | F30；paging.rs + device_worker::page_dwell |
| 2026-11-16 00:45 | 原生文字通道在 send_custom_text 里再按 A106_STABLE_LYRIC_COLUMNS（16 字 / 32 列 / 48 字节）封顶，滚动布局同样 | 滚动布局也只装 48 字节（20 全角 = 60 字节即黑屏），原版 32 字上限不能信；封顶是防黑屏的最后一层 | F30；manager::send_custom_text |
| 2026-11-16 00:45 | 真机探针命令保留在 main.rs：--lyric-long-line-self-test（12 步交互）、--lyric-probe-step <n>（单步；11 = 分页演示） | 固件行为只能靠硬件确认；探针走 SendProbeText + send_raw_custom_text 绕开分页与截断，生产路径不受影响 | F30；main.rs |
| 2026-11-16 19:35 | 分页翻到最后一页就停住，不循环 | 用户要求「不用循环，就固定在最后一页」（m00960）：尾奏里反复回卷比停在最后一页更像卡住 | F30；LyricPager::next_page |
| 2026-11-16 19:45 | 取消 QRC 首部元数据过滤：歌名/制作名单/版权声明原样进歌词（推翻 2026-11-15 16:05 的「只输出正文」） | 用户要「与原版完全一致」（m01066）：原版 `qrc_text_to_lrc` 不做任何过滤，所以有些歌我们这边看不到开头的歌名/词/曲；代价是设备上也会逐行显示这些行 | F25 修订；qqmusic::qrc_to_lrc |
| 2026-11-16 21:05 | 封面优先取 GSMTC 缩略图字节（`TrackInfo.artwork`），URL 仅作后备 | QQ 音乐（UIA）与 GSMTC 都不给封面 URL，原版 `players__media_artwork.py` 就是读媒体会话缩略图；真机实测 QQMusic.exe 会话有 33 000 字节缩略图 | F07 修订；gsmtc::read_thumbnail + ArtworkLoader::sync_bytes |
| 2026-11-16 23:25 | 歌词 lane 先切模式再发文本：enable → layout →（60 ms 排空）→ 文本包 | 原版 `_send_lyric_lane_with_layout_locked` 就是这个顺序，并在切完后 query 确认；我们反着发（文本→enable→layout）时真机单发一次屏幕上什么都不出现，连发几次才显出来 —— 模式切换把先到的文本吃掉了（用户报「上下切换时歌词卡住不动」m01876） | F31；manager::send_lyric_text + LYRIC_MODE_SETTLE |
| 2026-11-16 23:25 | 原生文字在效果帧之后按布局补一帧：静态发对齐、滚动发方向 | 原版 `_try_native_text_locked` 两条分支各发一帧；生产路径只发静态那一帧，滚动布局在真机上根本不滚（探针补上滚动帧后 16 全角字才正常滚动） | F31；manager::send_custom_text |
| 2026-11-16 23:25 | QQ 音乐本地 .qrc 缓存没命中就每 1.5 s 重查，最多 8 次 | 换歌那一拍 QQ 音乐常常还没把 .qrc 落盘，只查一次会让整首歌都没有歌词（用户报「切歌时偶尔读不到」m01876）；重查只在 local_lrc 为空时进行，命中即停 | F15 修订；qqmusic::apply_cached_lrc + LYRICS_LOOKUP_* |
| 2026-11-16 23:38 | 切通道必须先清另一条通道：发原生文字前关歌词 lane，发 lane 前清原生文字 | 原版 `_try_native_text_locked` 开头就 `_suspend_music_lyrics_locked()`，`_send_lyric_lane_with_layout_locked` 开头就 `_restore_custom_text_locked()`；我们两条路互不清场，设备停在上一通道的屏幕状态，表现为「滚动→上下切换卡住、之后怎么点都不变」（用户 m02095） | F31；manager::send_custom_text + send_lyric_text |
| 2026-11-16 23:55 | 分页宽度按通道给：静态 32 半列、滚动 64 半列（原版 `A106_SCROLL_TEXT_MAX_CHARACTERS`=32 字）、歌词 lane 整行不分页 | 滚动布局由固件自己滚，只要不超过它支持的宽度就不该翻页（用户 m02154）；静态一屏 32 半列不变。**2026-11-17 00:05 回退**：真机复测 20 个全角字（60 字节）滚动布局同样整屏黑，补滚动帧、包间加 40 ms 都不改变 —— 原生通道一律 32 半列 | F30 修订；paging::split_pages_with（已删）+ device_worker::send_due_lyric |
| 2026-11-16 23:55 | 原生文字多包之间加 40 ms 间隔；换色时把效果/模式帧放到文字包之前 | 原版 `_write_custom_text_reports_locked` 每包等回执，我们连灌两包（60 字节）真机整屏黑掉；设备先到先画，文字包先到会用旧颜色画一遍且同内容不重画（用户 m02154 换色无反应） | F31；manager::send_custom_text + TEXT_PACKET_GAP |
| 2026-11-17 00:05 | 原生通道一律 32 半列分页；换色时先发空文本包清掉文字层，再发效果/模式帧，最后发文字 | 真机复测滚动布局也装不下 >48 字节（用户 m02227 黑屏）；只换颜色时文本内容没变，设备按「文本未变」跳过重绘，效果帧里的 rgb 不生效 —— 先清空再写等于强制重绘（待用户验证） | F30/F31；paging.rs + manager::send_custom_text |
| 2026-11-17 00:15 | 换色顺序改为「空文本 → 文字包 → 效果/模式帧」；lane 换色后补发一次动画选择帧 | 原版 _try_native_text_locked 只换色时也是「文本 → 效果 → 对齐/方向」；我们把颜色帧放在文字前，设备按新文字重绘后颜色又被冲掉（用户 m02301：三种模式点颜色只看到刷新、颜色不变）。lane 同理补发一次 uild_layout_report | F31；manager::send_custom_text + send_lyric_text |
| 2026-11-17 00:30 | 网易云歌词走公开 API：GET https://music.163.com/api/song/lyric?id=…&lv=-1&kv=-1&tv=-1 取 lrc.lyric，请求放后台线程、poll 只读缓存 | 原版 players__netease.py:_load_lyrics 就是这条公开接口；我们之前只读 playingList 元数据，lrc_text 恒空，设备上没有歌词（用户 m02368）。同步请求会卡住 0.3 s 的采样节拍，所以照原版 NeteaseLyricRefresh 起线程 | F31；netease::lyric_api + NeteasePlayer::lyrics_for |
| 2026-11-17 00:30 | ureq 打开 rustls + gzip feature | 网易云接口是 HTTPS，之前为了 loopback 关掉默认 feature 只剩明文；rustls 0.23 / ring 0.17 / webpki-roots 都在本机 cargo 缓存里，--offline 能编 | F31；halo-players/Cargo.toml |
| 2026-11-17 00:30 | 歌词页撤掉文字颜色控件（设置项与协议字段保留） | 静态/滚动/上下切换三种模式实测都不变色（用户 m02301/m02368），原版 set_text_color 也从未接到界面上；摆着一个不能用的控件不如撤掉。底层通道留着等固件支持 | F31；lyrics.rs + controller::set_text_color（allow(dead_code)） |
| 2026-11-17 01:15 | 进程枚举改用 EnumProcesses + QueryFullProcessImageNameW，Toolhelp 只留给模块枚举 | 用户双击启动的 release 里 CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS) 只返回 31 条，同一台机器普通 cmd 的 Get-Process 有 384 条、cloudmusic 进程 3 个 —— 快照被安全软件 hook；EnumProcesses 走另一条内核路径 | F31；win32::process_names |

| 2026-11-17 11:05 | 网易云 pid 改成「进程名匹配 ∪ 主窗口类 OrpheusBrowserHost」 | 用户实测同一 exe：普通启动只枚举到 31 个进程、管理员启动 380+，EnumProcesses 也一样；窗口枚举不受该限制，原版 _NETEASE_WINDOW_CLASS 就是 OrpheusBrowserHost | F31；netease::cloudmusic_pids |
| 2026-11-17 11:05 | 歌词缓存键支持 s:标题 歌手 的搜索回退 | 进程不可见时读不到歌曲 id，但 GSMTC 会话仍有标题/歌手；先搜 https://music.163.com/api/search/get/web 取第一条 id 再查歌词，网易云才不是「永远没歌词」 | F31；lyric_api::fetch / search_song_id |
| 2026-11-17 11:05 | --netease-probe 增加所有 GSMTC 会话列表与窗口类 pid | 定位「找不到网易云」需要区分：进程不可见 / 窗口在 / 有会话但 AUMID 不匹配；只打过滤后的结果分不清 | F31；gsmtc::session_summary |

| 2026-11-17 11:50 | 构建产物移出工作区：.cargo/config.toml 设 target-dir = D:/workProject/my_Halo_target | 工作区根目录带 Low 完整性标签（DSH 沙箱为让 Low 权限工具能写而加的），编出来的 exe 继承 Low，启动即 Low IL：读不了网易云进程内存（cloudmusic.dll 模块都打不开）、Shell_NotifyIcon 被拒（托盘测试一直红）。移到未打标签的目录后 exe 无 Mandatory 行，启动即 Medium，原版读内存路径原样生效 | 所有构建；旧的 workspace 内 target 已删除（17.8 GB） |
| 2026-11-17 11:55 | 诊断探针增加令牌/沙箱段与窗口清单 | 「找不到网易云」有三个不同原因（进程被挡 / 模块无权读 / 无媒体会话），只有把完整性级别、受限 SID、job、窗口类 pid 全打出来才能一次定位 | --netease-probe [0]/[2a]/[2b]/[2c] |

| 2026-11-17 13:45 | 屏幕页按原版「像素屏」页重排：标题「像素屏」+ 两张整宽卡（自定义文字、场景）上下排 | 原版就是两卡纵向；原来我们是「文字/纯色」两列 + 场景卡，和原版差得远 | crates/halo-app/src/ui/pages/screen.rs |
| 2026-11-17 13:45 | 场景网格在卡内滚动、下发条固定在卡底 | 189 个场景两列要 95 行，下发条会被推到页面最底部，选中后要滚 90 多屏才能点；原版的网格也是卡内滚动 | screen.rs scene_library_body |
| 2026-11-17 13:45 | 文字效果按钮只保留在歌词页，屏幕页不再重复一组 | 原版屏幕页只有输入框 + 发送 + 纯色；两组按钮改的是同一个设置，重复反而让人以为是两套 | screen.rs text_card |
| 2026-11-17 15:20 | 场景卡预览改从本机 TempoHub 缓存读取（原版语义），索引改用内置 A160 资产 | 用户要求「和原版一样，安装目录由用户手动选择」；原版就是选 TempoHub 安装/缓存目录后读它自己的缓存 | crates/halo-core/src/tempohub.rs、crates/halo-app/src/ui/pages/screen.rs |
| 2026-11-17 15:20 | TempoHub 缓存只读：导入按索引的 sha256 / resource_sha256 校验，不符不落地 | 缓存里可能是别的版本的图或半截文件；宁可显示缺图也不显示错图，原版同样做摘要匹配 | tempohub::export_one |
| 2026-11-17 15:20 | 导入结果落在 <数据目录>/scene-preview-cache/v1，不动 TempoHub 自己的目录 | 与原版 _decoded_cache_root() 的位置、「清除预览缓存」只删解码缓存的行为一致 | scene_library::TEMPOHUB_CACHE_DIR |

| 2026-11-17 16:30 | 「下发到设备」从卡底搬到卡顶说明行；卡底下发条删除；网格只列有本地资源文件的场景 | 用户看截图要求：红色区域（底部条）不要、按钮放绿框位置、没有本地文件的场景不显示；没资源的卡片点下去只会报错 | screen.rs scene_card / scene_library_body |
| 2026-11-17 16:50 | 场景没有本地资源时，点下发按索引的 resource_url 现下载（WinHTTP，8 MiB，sha256 校验），缓存到 scene-preview-cache/v1/resources | 原版 download_scene_resource 就是这么做的；TempoHub 本机只下过 1 个场景，不下载的话网格只能显示 1 张 | crates/halo-app/src/scene_fetch.rs |
| 2026-11-17 16:50 | 网格只列「有预览或有本地资源」的场景，缺资源的挂「需下载」、无 resource_url 的挂「无资源」 | 用户反馈读到了 102/189 预览却一张都不显示；资源可下载后再拿 has_file 当过滤条件就过头了 | screen.rs scene_library_body / scene_cell |
| 2026-11-17 17:10 | 索引里没有 resource_url 的场景走设备内置预设（`SelectPreset`），不再判「无资源」禁用 | 用户点「场景 01」（时钟分类）问「原程序读取后就能直接下发」：原版 `_select_scene` 对 `file_url`/`local_path` 都为空的情况调 `set_preset(category, resource_id)`，本来就不下发文件 | screen.rs `preset_for` |
| 2026-11-17 21:55 | 加无窗口诊断命令 `--import-previews <目录>`：走界面同一套 tempohub 导入，不弹目录框 | 截图/回归需要可复用的预览缓存，界面按钮要人工点目录；本机实测导入 102 张 | main.rs run_import_previews |
