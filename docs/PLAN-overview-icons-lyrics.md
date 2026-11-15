# 计划：概览改版 · 播放器图标 · QQ 歌词获取

依据：用户反馈（原始 Python 应用截图：左「正在播放」、右「Halo PixelBar」、下「歌词预览」，无滚动条，三卡随窗口自适应）+「歌词没有获取到，照原版逻辑查」。本计划只覆盖这三件事，不改 §1.4 行为契约、不联网获取歌词、不打包第三方 logo。

## 已核实的事实（不是推测）

1. **原版图标来源**（`src_py/player_icons.py`）：读取*已安装播放器 exe 自带图标资源*，不打包 logo、不联网。
   - 候选 exe：qqmusic.exe / cloudmusic.exe / kugou.exe / lx-music-desktop.exe / sodamusic.exe / kwmusic.exe。
   - 发现顺序：运行中进程路径 → 注册表 `App Paths\<exe>`（HKCU/HKLM/32 位视图）→ 开始菜单与桌面 .lnk（IShellLink）。
   - 本机实测：网易云在 `App Paths` 有 `D:\CloudMusic\cloudmusic.exe`；**QQ 音乐不在 App Paths**，只在开始菜单 `C:\ProgramData\Microsoft\Windows\Start Menu\Programs\腾讯软件\QQ音乐\QQ音乐.lnk`，目标 `D:\QQMusic\QQMusic.exe`。所以 .lnk 解析是 QQ 图标的必经路径，不能省。
2. **原版 QQ 歌词**：`QqLyricCache` 扫本地 `.qrc` 缓存，`_configured_directories` = APPDATA/LOCALAPPDATA 下 `Tencent/QQMusic/{QQMusicLyricNew,Lyric,Cache/QQMusicLyricNew,QQMusic}` + `WebkitCachePath.ini`/`CachePath.ini` 的 `Path|CachePath|LyricPath` 派生目录 + `Documents/Tencent Files/QQMusic`、`Music/QQMusic`。本机 ini 指向 `D:\QQMusicCache\WebkitCache`，歌词实际在 `D:\QQMusicCache\QQMusicLyricNew`（1533 个文件，命名 `艺人 - 曲名 - 时长秒 - 专辑_qm.qrc`）。
3. **QRC 解码链**（已用参考 JS 实现在本机样本上验证）：11 字节魔数 `9825B0ACE3028368E8FC6C` → 128 字节 XOR → QQ 私有"坏 DES"三连（D(K3)-E(K2)-D(K1)，非标准 S 盒/置换）→ zlib → XML，取 `LyricContent` 属性 → QRC 行转 LRC。样本 `黄子弘凡 - 女鞋 (Live) - 242 - ..._qm.qrc` 解出 6339 字节、首行 `[0,1974]女鞋 (Live) - 黄子弘凡`。
4. **现有 Rust 实现只有两处错**：`crates/halo-players/src/qqmusic.rs` 的 `QRC_MAGIC` 多了一个 `0x00`（12 字节，真实 11 字节），且没有 XOR 阶段；其坏 DES 移植本身正确（用真实样本 + 手工 XOR 实测可解出 XML）。另外缺 XML `LyricContent` 提取。
5. `halo-win/src/icons.rs` 目前是占位（`extract_app_icon` 恒 None）；`halo-app` 的封面占位只有 ♪/暂无封面。
6. 概览当前被 `ui/mod.rs` 的全局 `ScrollArea` 包住，内容高于视口就出滚动条；播放器卡用 132px 封面，设备卡还有音量/音效/固件等行，整体高于 680 最小窗口。

## 目标（可验收）

- A. 概览页改成截图布局：标题 + 左播放器卡（大封面、播放器徽标、曲名/艺人/状态、进度、上一首/播放/下一首）+ 右设备卡（LED 条/频谱、设备选择、VID/PID、连接文案、断开/扫描、同步开关）+ 通栏歌词预览（当前行/下一行）；**三卡随窗口自适应、概览页不出现纵向滚动条**，1040×680、1100×700、1280×820、1440×900 无裁切。
- B. 播放器图标：从已安装 exe 提取（进程→注册表→.lnk），歌词页在未检测到播放器时显示所选播放器图标 + 名称；提取不到时用默认样式（自绘字母/音符徽标），不崩溃。概览大封面无封面图时也用该图标。
- C. 歌词：QQ 适配器优先读本地 QRC 缓存（真实解码），UIA 路径保留；播放《女鞋 (Live)》时 `--player-self-test` 能打印出歌词行数 > 0（QQ 未运行时用真实样本 + 缓存扫描单测取证）。

## 步骤与验收

### S1 QRC 解码修正（crates/halo-players，负责人：lyrics-qrc）
- 魔数改 11 字节（保留对带 `0x00` 旧常量的兼容：从前缀 11 字节匹配，忽略后面可有可无的 0）。
- 加 128 字节 XOR 阶段（十六进制常量照原版）；顺序：去魔数 → XOR → 坏 DES → zlib → UTF-8。
- 加 `extract_lyric_content`（XML 属性 + `&quot;/&amp;/&lt;/&gt;/&apos;` 与数字实体反转义），`qrc_to_lrc` 支持直接传 XML 或纯正文。
- 测试：把真实样本复制为 `crates/halo-players/tests/fixtures/qrc/nvxie_qm.qrc`（3.4 KB），断言解出 LRC 含 `[00:00.000]女鞋 (Live) - 黄子弘凡`、行数 > 50、无 `(` 逐字标签；坏输入仍报错。
- 验收：`cargo test -p halo-players --offline` 全绿；`cargo clippy -p halo-players --all-targets --offline -- -D warnings` 干净。

### S2 QRC 缓存扫描与匹配（crates/halo-players/src/qrc_cache.rs，负责人：lyrics-qrc）
- `QrcCache::new(clock)`；目录发现照原版（含 ini 解析、相对路径、引号、环境变量）；递归扫描 `.qrc`，扫描间隔 5 s（时钟可注入）。
- 匹配：文件名规范化后同时看 title/artist；`_qm.qrc` 优先于 `_qmts`/`_qmRoma`；文件名里的时长（秒）与快照时长差 ≤ 2 s 加分；多个候选取最高分，无匹配返回 None。
- `load_lrc(title, artist, duration_ms) -> Option<String>`：解码 + 转 LRC，按路径缓存结果；IO 错误返回 None，不 panic。
- 测试：临时目录构造 4 个假文件名（`A - 歌 - 200 - 专辑_qm.qrc`、`_qmts`、不匹配、时长不符），加真实文件路径存在时的只读测试（`#[ignore]` 或存在性守卫）；fake clock 验证扫描间隔。
- 验收：同上 + `QrcCache::default_directories()` 在本机返回的目录里能找到 `D:\QQMusicCache\QQMusicLyricNew`（用一次性 example 打印，不留在仓库）。

### S3 QQ 适配器接入（crates/halo-players/src/qqmusic.rs，负责人：lyrics-qrc）
- `QqMusicPlayer` 持有 `QrcCache`；poll 拿到带 title 的快照后（UIA 或 GSMTC 都算），若 track 变化或当前无 `lrc_text` 则查缓存；命中时填 `lrc_text`，同时清空 `lyric_line` 以免覆盖时间轴。
- 未命中不报错、不改变现有 error；缓存查询不得拖慢 0.9 s 轮询（扫描有节流）。
- 测试：用 fixture 目录 + 注入 cache 构造 track，断言 snapshot.lrc_text 非空；换歌后清空。
- 文档：`docs/steps/F15-qqmusic.md` 增加「本地 QRC 缓存」小节与实测命令；新增 `docs/steps/F25-qq-qrc-lyrics.md` 记录算法、目录、验证与未验证项（UIA 仍受环境限制）。
- 真机：QQ 播放《女鞋 (Live)》时 `target/release/halo.exe --player-self-test --player qqmusic` 歌词行数 > 0；若 QQ 未运行，记录「需用户打开 QQ 播放」并给 fixture 证据。

### S4 图标后端（crates/halo-win/src/player_icons.rs，负责人：player-icons）
- `pub struct RgbaIcon { pub width: u32, pub height: u32, pub rgba: Vec<u8> }`。
- `find_executable(exe_name) -> Option<PathBuf>`：运行中进程路径（现有 Toolhelp helper）→ App Paths（HKCU/HKLM/WOW6432Node）→ 开始菜单/桌面 .lnk（IShellLinkW，`CoInitializeEx` + `IPersistFile`）；全部失败返回 None。
- `extract_icon(exe, size) -> Option<RgbaIcon>`：`PrivateExtractIconsW` 取最大边长 256 的 HICON → `GetIconInfo` → `GetDIBits` 32bpp top-down BGRA → 转 RGBA；alpha 全 0 时用 AND mask 补透明；`DestroyIcon` 收尾。
- `player_icon(key) -> Option<RgbaIcon>`：映射 qqmusic/netease/kugou/lxmusic/soda/kuwo → exe 名；demo/windows 返回 None。
- 测试：exe 名映射单测；`extract_icon(D:\QQMusic\QQMusic.exe)` 的真实测试用存在性守卫，断言宽高 ≥ 16 且 alpha 不空。附一个 `examples/icon_probe.rs` 一次性打印（合并后删除）。
- 验收：`cargo test -p halo-win --offline`、clippy 干净；手动运行探针能拿到 QQ 图标尺寸。

### S5 图标缓存与 UI 组件（crates/halo-app/src/player_icons.rs + artwork.rs，负责人：player-icons）
- `player_icons::player_icon(ui, key, size)`：首帧在后台线程提取（失败落默认样式），纹理按 key 缓存在 `ctx.data`；提供 `pub fn label(key) -> &'static str`（复用 `PLAYER_OPTIONS`）。
- 默认样式：圆角方形 RAISED 底 + 首字母/音符 glyph（主题色），不依赖任何第三方 logo。
- `artwork.rs` 新增 `pub fn cover_with_badge(ui, size, artwork_url, state, player_key, player_label)`：有封面照旧画图并在左下压一个「图标+名称」小徽标；无封面时以大图标 + 播放器名替代 ♪/暂无封面。
- 验收：无图标/有图标两条路径都不 panic；halo-app 单测 + clippy 绿；截图由 lead 在 S6 统一拍。

### S6 概览改版与歌词页空态（crates/halo-app/src/ui/**，负责人：lead）
- `ui/mod.rs`：概览页不再套全局 ScrollArea（其它页保持），内容区用 `ui.available_height()` 精确分配。
- `overview.rs`：标题行（大标题 + 右侧无装饰）；上排高度 = 可用高 - 歌词卡高 - 间距；左 7/12 播放器卡：封面尺寸随上排高度 clamp（约 128–190），右侧曲名/艺人/`LRC 实时同步`/状态、底部进度与三控制按钮；无曲目时用 `cover_with_badge` + 「未检测到播放器」。右 5/12 设备卡：LED 条 + 频谱装饰、设备下拉、VID/PID 文案、状态文案、断开（danger）/扫描、同步开关；去掉音量/音效/固件行。下通栏歌词卡：当前行 + 下一行，固定高约 132。
- `lyrics.rs`：时间轴空态改为「播放器图标 + 播放器名 + 未检测到播放器/未在播放 + 提示」，用 S5 的 `player_icon`。
- 验收：1040×680/1100×700/1280×820/1440×900 三档截图无裁切、概览无滚动条；ds-design-audit 七项仍 ≥3、禁用套路 0；`cargo test -p halo-app --offline`、clippy 绿。

### S7 台账与总验收（负责人：lead）
- 新增 `docs/steps/F23-player-icons.md`（player-icons 起草）、`F24-overview-console.md`（lead）、`F25-qrc-lyrics.md`（lyrics-qrc）；更新 F15、PROGRESS、DECISIONS（QRC 修正、图标发现顺序、默认样式）、BLOCKERS（若真机项受 QQ 未运行限制）。
- `cargo test --workspace --offline`、`cargo clippy --workspace --all-targets --offline -- -D warnings`；截图归档 `docs/ui/`；`present` 概览 1440 截图；更新 FINAL_SUMMARY 的概览/歌词段落。

## 风险与边界
- 图标提取依赖 COM/GDI；后台线程各自 `CoInitializeEx`，失败一律返回 None 走默认样式，不允许 panic。
- 概览在 1040×680 高度最紧：封面取 128、卡片内边距 20、歌词卡 120 作为兜底；实现后必须看截图确认无裁切/无滚动条。
- QQ 未运行时无法真机验证歌词；以真实样本 + 缓存目录扫描 + 单测为主证据，真机项在文档里标明需要用户打开 QQ。
- 不改设备写入路径；测试期间设备音量保持 0；不引入新 crate（XOR/zlib/DES 都用手写或现有依赖）。
