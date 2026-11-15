# F25 — QQ 音乐本地 QRC 歌词

- 状态：**完成**（不联网、不新增 crate 依赖；`cargo test -p halo-players --offline` 103 passed / 8 ignored，`cargo clippy -p halo-players --all-targets --offline -- -D warnings` 干净）
- 影响范围：`crates/halo-players/src/qqmusic.rs`、`crates/halo-players/src/qrc_cache.rs`（新增）、`crates/halo-players/src/lib.rs`、`crates/halo-players/testdata/qrc/{nvxie_qm.qrc,songhua_qm.qrc}`、`docs/steps/F15-qqmusic.md`（增补小节）
- 对照原版：`src_py/players__qqmusic.py` 的 QRC 解密与 `QqLyricCache`；计划见 `docs/PLAN-overview-icons-lyrics.md` S1–S3
- 不改 `halo-app` / `halo-win` / 其它 docs；提交 `b61948d`

## 1. 目标

QQ 音乐只看 GSMTC 时拿不到歌词（`lrc_text` 为空）。桌面端 QQ 音乐会把播放过的歌词缓存在本机
`.qrc` 文件里，本任务把这条链路接上：

1. 修正 QRC 解密：11 字节魔数（旧实现多了一个 `0x00`）+ 128 字节循环 XOR；
2. 从解出的 XML 的 `LyricContent` 属性取正文并做 HTML 反转义；
3. 新增 `QrcCache`：发现缓存目录、按「歌手 / 歌名 / 时长」匹配文件、按路径缓存解码结果；
4. `QqMusicPlayer` 在每次 `poll()` 后把命中的 LRC 填进 `PlayerSnapshot.lrc_text`；
5. 只输出正文：削掉 `LyricContent` 开头连续的「歌名 - 歌手」/制作名单/版权声明，时间轴保持原值。

## 2. 解码链路

顺序固定，任何一步失败都返回 `None`（播放器不受影响）：

| 步骤 | 处理 | 失败 |
|---|---|---|
| 1 | 去掉 11 字节魔数 `98 25 B0 AC E3 02 83 68 E8 FC 6C` | 空 → `Empty` |
| 2 | 整段正文按 128 字节密钥循环 XOR：`body[i] ^= KEY[i % 128]` | — |
| 3 | 每 8 字节用自定义 3DES 解密（K2+K1+K0，键 `!@#)(*$%123ZXC!@!@#)(NHL`） | 长度不是 8 的倍数 → `Misaligned` |
| 4 | zlib 解压（`flate2` rust_backend，上限 16 MiB） | `InflateFailed` |
| 5 | UTF-8 解码 XML | `NotUtf8` |
| 6 | 取 `LyricContent="…"` 属性值并反转义 `&quot; &amp; &lt; &gt; &apos;` 与数字实体 | 没有该属性 → `None` |
| 7 | `[start,len]text` → `[mm:ss.mmm]text`，删 `(a,b)` 逐字标签，削开头元数据块 | 没有正文 → `None` |

XOR 密钥（128 字节 hex，照原版）：

```
629F5B0900C35E95239F13117ED8923FBC90BB740EC347743D90AA3F51D8F411849FDE951DC3C609D59FFA66F9D8F0F7A090A1D6F3C3F3D6A190A0F7F0D8F966FA9FD509C6C31D95DE9F8411F4D8513FAA903D7447C30E74BB90BC3F92D87E11139F23955EC300095B9F6266A1D852F76790CAD64AC34AD6CA9067F752D8A166
```

**元数据过滤**（只削开头连续块，`qrc_to_lrc`）：

- 第 0 行起逐行判断，命中才丢；遇到第一行不命中立即停止，之后的行即使长得像「词：」也保留；
- 命中规则：`歌名 - 歌手`（与 `[ti:]`/`[ar:]` 对得上；没有头部信息时按「短 - 短」两段式兜底）、
  `CREDIT_LABELS` 里的制作名单标签（词/曲/编曲/制作/混音/母带/吉他/贝斯/鼓/和声/录音/监制/出品/
  发行/统筹/企划/封面/OP/SP 等，`/` 分隔的复合标签逐个匹配）、版权声明关键字（`©`、版权、
  未经许可、未经授权、著作权、违者必究、QQ音乐、酷狗、网易云）；
- 至少保留 1 行；若整份都像元数据，回退保留全部并用 `log::warn!` 记一次；
- 正文时间轴不做任何平移（第一句在 24.611 s 就还是 24.611 s，不合成 0 秒）。

## 3. 缓存目录发现（`QrcCache::default_directories`）

顺序（去重、保持稳定）：

1. `APPDATA/Tencent/QQMusic/{QQMusicLyricNew, Lyric, Cache/QQMusicLyricNew, QQMusic}`
2. `APPDATA/Tencent/QQMusic` 下的 `WebkitCachePath.ini` / `CachePath.ini`：读 `Path` / `CachePath` / `LyricPath`
   行（大小写不敏感），去引号、展开环境变量、相对路径按 ini 所在目录解析，派生
   `{configured}/QQMusicLyricNew`、`{configured}/Lyric`、`{configured}`、`{configured}.parent/QQMusicLyricNew`
3. `LOCALAPPDATA/Tencent/QQMusic` 的同样四个固定候选与 ini 派生
4. `USERPROFILE/Documents/Tencent Files/QQMusic`
5. `USERPROFILE/Music/QQMusic`

本机实测（`real_machine_qrc_cache_finds_nvxie`）的候选里包含
`D:\QQMusicCache\QQMusicLyricNew`：它来自
`%APPDATA%\Tencent\QQMusic\WebkitCachePath.ini` 的 `Path=D:\QQMusicCache\WebkitCache`
（`configured.parent/QQMusicLyricNew`）。

## 4. 文件名匹配与打分

文件名格式：`{歌手} - {歌名} - {时长秒} - {专辑}_qm.qrc`；`_qmts`（时间戳版）、`_qmRoma`（音译版）
也识别，只是优先级更低。

| 规则 | 行为 |
|---|---|
| 后缀优先级 | `_qm`（正文）> `_qmts` > `_qmRoma`，同分取高分 |
| 大小写 | 扩展名不区分大小写 |
| 歌名 / 歌手 | 用 `support::normalize_identity`（小写、去空白、去分隔符）精确比较 |
| 歌手 | 不一致直接排除；缺失时 -5 分 |
| 时长 | 有快照时长时，与文件名秒数相差 > 2 s 直接排除，否则 +15 分 |
| 解析 | 时长段取第一个「下标 >= 2 且纯数字」的片段：前面是歌名、后面是专辑；没有时长段时按两段式/三段式兜底 |

解析示例：`浮萍草_东北宣传队 - 松花 - 212 - 松花江的浮萍_qm.qrc` →
artist `浮萍草_东北宣传队`（规范化后与 `浮萍草/东北宣传队` 相同）、title `松花`、duration 212 s、album `松花江的浮萍`。

## 5. 播放器接入

- `QqMusicPlayer` 持有 `QrcCache`（`new()` 里用同一个单调时钟创建），扫描间隔 5 s；
- `poll()` 的三个出口（UIA 成功 / 降级到 GSMTC AUMID / 宽限期返回上一帧）之后统一调用
  `apply_cached_lrc(&mut snapshot)`；
- 只在 `track.key()` 变化时查缓存；命中后填 `snapshot.lrc_text`，并把 `lyric_line` 清空；
- 快照里已经有 `lrc_text` 时不覆盖（播放器自己给的优先）；
- 换歌时立即清空上一首的本地歌词，避免残留；
- 换歌那一拍 UIA 可能还没读到新时长（快照里仍是上一首的 duration），此时时长按 0 传入缓存，
  避免被「时长不符」误筛。

## 6. 测试与证据

```
$ cargo test -p halo-players --offline
test result: ok. 103 passed; 0 failed; 8 ignored

$ cargo clippy -p halo-players --all-targets --offline -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.82s
```

QRC 相关新增测试：

| 测试 | 覆盖 |
|---|---|
| `real_qrc_fixture_decodes_and_converts` | 女鞋真实样本：XML → 32 行、首行 `[00:24.611]你在故事的扉页`、无逐字标签、每行带时间轴 |
| `real_songhua_qrc_drops_leading_metadata_block` | 松花真实样本：98 → 75 行、首行 `[00:09.910]小皮球 架脚踢`、不含制作名单/版权声明、打印前 3 行 |
| `qrc_conversion_trims_only_the_leading_metadata_block` | 只削开头连续块，正文里的「作词：」保留 |
| `qrc_conversion_keeps_all_lines_when_everything_looks_like_metadata` | 全部命中元数据时回退保留全部 |
| `qrc_conversion_drops_the_header_line_without_credits` | 没有制作名单时「歌名 - 歌手」首行也削掉 |
| `qrc_magic_is_eleven_bytes_and_alignment_is_checked_after_stripping` | 魔数 11 字节、`Misaligned` 检查在剥魔数之后 |
| `cached_qrc_lrc_is_attached_and_cleared_on_track_change` | 命中填 `lrc_text`、清 `lyric_line`、不覆盖已有 `lrc_text`、换歌清空 |
| `stale_duration_from_previous_track_does_not_hide_lyrics` | 上一首时长残留时仍能命中 |
| `filename_parses_artist_title_duration_album_and_kind` | 文件名解析（含 `_qmts`/`_qmRoma`、两段式、非法后缀） |
| `matching_prefers_primary_suffix_and_duration` | `_qm` 优先、时长 ±2 s、歌手不匹配拒绝 |
| `load_lrc_decodes_fixture_and_caches_by_path` | 按路径缓存解码结果、坏文件返回 `None` |
| `scan_is_throttled_to_five_seconds` | 5 s 内不重复扫描 |
| ini / 目录 / 变量展开 6 条 | `derive_directories_from_ini`、引号、相对路径、去重、默认目录 |
| `real_machine_cache_directory_has_decodable_qrc` | 本机 302 个 `.qrc` 至少解出一份 |
| `real_machine_qrc_file_decodes`（`#[ignore]`） | 直接读本机女鞋文件并打印全链路 |
| `real_machine_qrc_cache_finds_nvxie`（`#[ignore]`） | 默认目录命中女鞋并解码 |

真实机器取证（`cargo test -p halo-players --offline qrc -- --ignored --nocapture`）：

```
qrc real file: bytes=3403
qrc real xml: bytes=6339
qrc real lyric content: bytes=6143
qrc real lrc: lines=32 first=Some("[00:24.611]你在故事的扉页") second=Some("[00:29.160]我看见漫天星辰的碎片")
qrc cache hit: lines=32 first=Some("[00:24.611]你在故事的扉页")
test result: ok. 2 passed; 0 failed
```

松花（真实样本，`real_songhua_qrc_drops_leading_metadata_block` 的 `--nocapture` 输出）：

```
songhua lrc lines=75
songhua lrc[0]="[00:09.910]小皮球 架脚踢"
songhua lrc[1]="[00:12.421]马兰开花二十一"
songhua lrc[2]="[00:15.113]二五六 二五七"
```

（修复前 98 行，前 23 行是「松花 - 浮萍草/东北宣传队」、词/曲/编曲/…、版权声明。）

## 7. 未验证项与已知风险

1. 元数据过滤是启发式：`CREDIT_LABELS` 之外的新标签可能漏进歌词；只削开头连续块，
   如果制作名单出现在正文中间不会被删。
2. 真实样本只有女鞋、松花两首；`_qmts` / `_qmRoma` 没有真实文件，只验证了文件名解析与优先级。
3. 匹配依赖 `title` 规范化后精确相等；歌名里的 `feat.`、版本后缀（如 `(Live)`）与快照不完全一致时
   会匹配不到，此时按无歌词处理（不猜）。
4. 时长匹配依赖 UIA/GSMTC 的 `duration`；换歌抖动时按 0 匹配，可能在同一歌名的多个版本里选中
   文件名排序靠前的一个。
5. 目录只做 5 s 轮询扫描，没有文件系统监听；数百个 `.qrc` 的重扫开销可接受（本机约 300 个文件）。
6. 非 Windows 平台未验证；`default_directories()` 的路径规则是 Windows 语义。
7. 未实现 QRC 加密（不需要回写）。

## 8. 真机 UI 证据（lead 复核）

- `docs/ui/qq-playing/overview-1100.png`：QQ 音乐正在播放「松花 / 浮萍草/东北宣传队 / 松花江的浮萍」，
  概览显示「LRC 实时同步 · 75 行」，设备已连接（花再 Halo 2026 款 · 37350A）。
- `docs/ui/qq-playing/lyrics-1100.png`：歌词页时间轴首句「小皮球 架脚踢」，前 23 行元数据不再出现。
- 复现：把数据目录 `settings.json` 的 `lyrics.source` 设为 `qqmusic`，运行
  `HALO_CAPTURE_EXE=target/debug/halo.exe HALO_CAPTURE_PAGES=overview,lyrics powershell -File scripts/capture-pages.ps1`。

## 9. 复现命令

```powershell
cargo test -p halo-players --offline
cargo clippy -p halo-players --all-targets --offline -- -D warnings
# 真实文件（需要本机 QQ 音乐缓存）
cargo test -p halo-players --offline qrc -- --ignored --nocapture
```
