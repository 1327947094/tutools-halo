# F07 — 封面管线（artwork）

- 状态：**代码完成；16 条新单测通过、clippy 干净；WinHTTP 现场抓取一次真站成功（79 ms / 540×258）；真实播放器联调与 GUI 视觉未验证**（见 §10）
- 影响范围：新增 `crates/halo-app/src/artwork.rs`（约 1.2 k 行，含 16 条单测）；改 `crates/halo-app/src/player_worker.rs`、`crates/halo-app/src/ui/pages/overview.rs`、`crates/halo-app/src/ui/pages/audio.rs`、`crates/halo-app/src/main.rs`（只加 `mod artwork;`）
- 依赖：沿用工作区已有的 `image` 0.25（只开 jpeg+png）与 `windows` 0.58（Win32_Networking_WinHttp）；**未改 Cargo.toml / Cargo.lock**，未引入任何 TLS crate

## 1. 方案

链路（全程不阻塞播放线程）：

```
PlayerSnapshot.track.artwork_url
  → ArtworkLoader::sync(url)          // 每 tick 调；URL 没变直接返回
      ├─ 空 URL        → ArtworkState::None
      ├─ LRU 命中      → ArtworkState::Ready(Arc<CoverImage>)
      ├─ validate_url  → 四拒不通过 → ArtworkState::Failed(原因)，不开线程
      └─ 其余          → Loading + spawn "halo-artwork" 线程
  → 后台线程 fetch_cover(url)
      validate_url → WinHTTP GET（3 s 连接 / 6 s 接收，跟随重定向，≤6 MB）
      → Content-Type 必须 image/* → decode_cover（Content-Type/魔数 → EXIF 转正 → 640 缩略图）
  → ArtworkLoader::poll()             // try_recv，generation 过滤过期结果
      → LRU insert → ArtworkState::Ready
  → PlayerView { artwork_url, artwork }（GUI 每 100 ms 读一份快照）
  → artwork::cover()：按 URL 缓存的 egui::TextureHandle → Image 圆角 10
```

设计原则：

1. **不引 TLS crate**：https 握手交给系统 WinHTTP 栈（本机 ring/rustls 的 C 构建被环境拦，见 B-ENV）。
2. **封面失败不影响播放**：只写 `ArtworkState::Failed(String)`，**不写** `PlayerView::error`；日志用 `log::info!`。
3. **同一 URL 不重复下载**：URL 未变时 `sync` 直接返回；结果按 generation 丢弃过期响应。
4. **GUI 不上传重复纹理**：`TextureHandle` 存在 `ctx.data_mut` 里，键是 URL，最多保留 8 张。

## 2. URL 四拒（`validate_url`，任一条命中都不发请求）

| 类型 | 判定 | 文案（进 `Failed`/日志） |
| --- | --- | --- |
| `Scheme` | 没有 `://`，或 scheme 不是 `http`/`https`（大小写不敏感） | 封面地址必须是 http/https |
| `Host` | authority 以 `[` 开头（IPv6 字面量）；host 为空；能 `parse::<IpAddr>`；`localhost`/`*.localhost`/`*.local`；不含 `.` 的单标签短名（`http://nas/cover.jpg`）；纯数字加点的兜底（`127.1`）；字符集超出 `[A-Za-z0-9.-]`；端口不是 u16 | 封面地址的主机不合法（空 / IP 字面量 / 本机或内网） |
| `Length` | trim 后字节数 > 2048（`MAX_URL_BYTES`） | 封面地址过长（上限 2048 字节） |
| `UserInfo` | authority 段含 `@`（`user:pass@`） | 封面地址不得携带用户名或密码 |

放行示例：`http://example.com/a.jpg`、`https://cdn.example.com:8443/path/a.png?x=1`、`https://example.com`（补成 `/`）。
fragment（`#...`）在解析时丢掉，查询串保留。

## 3. 抓取（`artwork::fetch_cover` / `winhttp::get`）

| 项 | 值 |
| --- | --- |
| API | WinHTTP（Win32_Networking_WinHttp），`WinHttpOpen`/Connect/OpenRequest/SendRequest/ReceiveResponse/ReadData |
| UA | `Tutools-Halo/0.1`（`USER_AGENT`） |
| 超时 | `WinHttpSetTimeouts(3000, 3000, 3000, 6000)`：解析/连接/发送 3 s，接收 6 s |
| 重定向 | 显式 `WINHTTP_OPTION_REDIRECT_POLICY = ALWAYS`（部分系统默认 DISALLOW） |
| 方法 | GET，无请求头、无 body |
| 大小闸 | 先看 `Content-Length`，超 6 MB 直接拒；读取循环按 64 KB 分块，累计超 6 MB 也拒 |
| 状态码 | 非 2xx 报 `HTTP 状态码 N` |
| Content-Type | 空或非 `image/*` 一律拒（`fetch_cover` 里的闸；解码侧的魔数兜底只服务已放行的数据） |
| 句柄 | RAII `Handle`，Drop 里 `WinHttpCloseHandle`；任何一步失败都返回中文原因，不 panic |
| 非 Windows | `#[cfg(not(windows))]` 版本返回「封面抓取只支持 Windows（WinHTTP）」 |

## 4. 解码、EXIF 方向与缩略图（`decode_cover`）

1. 空数据 / >6 MB 直接拒。
2. 候选格式：`Content-Type` 给出的 jpeg/png 优先，失败再用魔数兜底（`FF D8 FF` / `89 50 4E 47`）；CDN 常把类型写错。
3. 识别到 WebP 但没开特性时给出专门文案：「webp 封面未启用解码（只开了 jpeg/png 特性）」；其他格式「无法识别封面格式（只支持 jpeg/png）」。
4. JPEG 才读 EXIF：`exif_orientation` 逐段走 marker（跳过填充 `FF`、无长度段、`FFD9`/`FFDA` 停），只认 `APP1` 且 payload 以 `Exif\0\0` 开头的段；TIFF 头手工判 `II`/`MM`，IFD0 找 tag `0x0112`（SHORT），越界/异常一律按 1。
5. `apply_orientation` 的 2–8 映射（5–8 交换宽高）：

| Orientation | 含义 | 源 (x, y) → 目标 (x', y') |
| --- | --- | --- |
| 2 | 水平镜像 | (w-1-x, y) |
| 3 | 180° | (w-1-x, h-1-y) |
| 4 | 垂直镜像 | (x, h-1-y) |
| 5 | 主对角线镜像 | (y, x) |
| 6 | 顺时针 90° | (h-1-y, x) |
| 7 | 副对角线镜像 | (h-1-y, w-1-x) |
| 8 | 逆时针 90° | (y, w-1-x) |

6. 缩放：`thumbnail_size` 把最长边缩到 640（`THUMBNAIL_LONG_EDGE`），四舍五入后 clamp 到 1..=640，保持比例；本身不超 640 不放大；`image::imageops::resize` + `FilterType::Triangle`。
7. 输出 `CoverImage { width, height, rgba: Vec<u8> }`（RGBA8，长度恒为 w*h*4），外面套 `Arc` 供 GUI 与 LRU 共享。

## 5. 缓存

### 5.1 像素 LRU（`ArtworkCache`）

- 上限：`CACHE_CAPACITY = 16` 项、`CACHE_MAX_BYTES = 12 MB`；两个上限任一超出都从最旧开始淘汰。
- `entries[0]` 是最近使用项：`get` 命中原位挪到队首；`insert` 先按 URL 去重（同 URL 只留一份），再淘汰。
- 单图超过 12 MB 字节预算时进 `skipped`，不占缓存。
- `CacheStats { hits, misses, evictions, inserts, skipped }`；`describe()` 输出一行「项 / 字节 / 写入 / 命中 / 未命中 / 淘汰 / 跳过」，成功抓取后 `log::debug!` 打一次。

### 5.2 纹理缓存（GUI）

- 键 `egui::Id::new(("halo-artwork-texture", url))`，值 `TextureHandle`，存 `ctx.data_mut`。
- 顺序表 `Vec<String>` 维护最近使用顺序，超过 `TEXTURE_CACHE_LIMIT = 8` 张就 `data.remove` 掉最旧的（纹理句柄随之释放）。
- 命中直接返回 clone（Arc 语义），不发新的 `load_texture`，避免每帧重传。

## 6. 播放器线程接入（`player_worker.rs`）

- L21 `use crate::artwork::{ArtworkLoader, ArtworkState};`
- PlayerView 新增 `pub artwork_url: String`（L47）与 `pub artwork: ArtworkState`（L49）；Default 补 `String::new()` / `ArtworkState::None`（L70-71）。
- `PlayerWorker` 新增 `artwork: ArtworkLoader`（L255），构造处 `ArtworkLoader::new()`（L273）。
- `tick()` 在 `self.adapter.poll()` 之后：`self.artwork.sync(&snapshot.track.artwork_url); self.artwork.poll();`（L330-331）——sync 只在 URL 变化时起线程，poll 是 `try_recv`，都非阻塞。
- `build_view` 填 `artwork_url` 与 `artwork: self.artwork.state().clone()`（L366-367）。

`ArtworkState`：`None` / `Loading` / `Ready(Arc<CoverImage>)` / `Failed(String)`，`Failed` 的原因只用于悬停提示与日志。

## 7. UI 接入

- `ui/pages/overview.rs`：L8 `use crate::artwork;`；L63 把原来的本地占位函数调用换成 `artwork::cover(ui, 132.0, &view.artwork_url, &view.artwork)`；删除本地 `fn cover`。播放器卡里 title 22 px / artist 14 / album 12 的布局未动。
- `ui/pages/audio.rs`：L9 引入；L50 克隆一份 `PlayerView`；L60-61 在「音量」卡片标题和滑块之间插入 `current_track(ui, &view)`（仅 `has_track()` 时）；L125 新增 helper：56 px 封面 + 曲名（13 px，truncate）+ 艺术家（12 px），封面沿用同一套占位。
- `artwork::cover(ui, size, url, state)`：`allocate_exact_size` 占位；有 `Ready` 且 URL 非空时画 640 缩略图，圆角 `theme::CONTROL_RADIUS = 10`，外加 hairline 描边；无图时画 `colors::RAISED` 圆角块 + `♪`（字号 height×0.26，clamp 14–34）——与原占位视觉一致。`Failed` 时占位块上有悬停提示（失败原因）。

## 8. 单测（`cargo test -p halo-app --offline`，16 条）

| # | 名称 | 覆盖 |
| --- | --- | --- |
| 1 | `rejects_non_http_scheme` | ftp/file/javascript/无 scheme → `Scheme` |
| 2 | `rejects_ip_and_local_hosts` | 127.0.0.1、192.168、10.x、`[::1]`、localhost、单标签 nas、127.1、空 host → `Host` |
| 3 | `rejects_overlong_url` | >2048 字节 → `Length` |
| 4 | `rejects_userinfo` | `user:pass@` → `UserInfo` |
| 5 | `accepts_plain_http_urls` | 正常域名/端口/路径/查询串放行，fragment 丢弃 |
| 6 | `lru_evicts_oldest_entry` | 17 项时最旧被淘汰 |
| 7 | `lru_keeps_recently_used_entry` | 命中后挪队首，再插入时不淘汰它 |
| 8 | `lru_respects_byte_budget` | 12 MB 字节上限独立生效 |
| 9 | `lru_deduplicates_same_url` | 同 URL 重复 insert 不涨条目 |
| 10 | `exif_orientation_reads_app1` | 合成 APP1（`Exif\0\0` + II TIFF + tag 0x0112）读出 orientation |
| 11 | `exif_orientation_defaults_without_app1` | 无 APP1 / 坏段 → 1 |
| 12 | `orientation_rotates_pixels` | 2×2 四色验证 orientation 6（顺时针 90°）与 3（180°）的落点、1 原样 |
| 13 | `thumbnail_keeps_aspect_ratio` | 1280×800 → 640×400；小图不放大 |
| 14 | `content_type_gate` | image/jpeg、image/png;charset、text/html、空串、image/webp 的判定 |
| 15 | `decode_rejects_oversized_payload` | 6 MB+1 直接拒 |
| 16 | `decode_png_and_scale` | 合成 PNG 解码 → RGBA8 → 缩到最长边 640 |

单测里所有 `APP1`、PNG 都是内存合成，不读磁盘、不联网。

## 9. 验收

- 真实工作区 `cargo test -p halo-app --offline` → **48 passed; 0 failed**，其中 `artwork::tests` 16 条全过。
- 隔离验证（把 HEAD 树 + 仅本任务 5 个文件复制到工作区外，重跑）：`cargo test -p halo-app --offline` → **34 passed; 0 failed**（本任务之前基线 18 条 + 新增 16 条）；`cargo clippy -p halo-app --all-targets --offline -- -D warnings` → **退出码 0**（`Finished dev profile ... in 0.96s`）。
- 真实工作区 `cargo clippy -p halo-app --all-targets --offline -- -D warnings` → **退出码 101**，唯一报错在 `crates/halo-app/src/ui/mod.rs:237:29`：`families.entry(display).or_insert_with(Vec::new)` 触发 `clippy::unwrap_or_default`（建议 `or_default()`）。该文件属他人并行改动、在本任务禁改清单内，未触碰；同一时刻隔离副本的 clippy 为 0，说明本任务改动本身干净。
- WinHTTP 现场实测（隔离副本里临时 `#[ignore]` 探针，未提交）：抓 `http://www.baidu.com/img/PCtm_...png`（HTTP 200，重定向后 PNG），**79.0 ms 取到 540×258**，证明 WinHTTP + 解码 + 缩放整条链路在本机可用。

## 10. 未验证

1. **真实封面源**：QQ 音乐（UIA）与 GSMTC 都不提供封面 URL；netease 的 `artwork_url` 走内存读取，受 B-ENV-1（跨进程读取被环境拦）限制。因此当前只有 netease/lxmusic 的适配器会填 URL，端到端「真机播放 → 出图」未验证。
2. **网络**：本机境内可达（百度 200），境外/部分 CDN（`picsum.photos`）6 s 超时；只成功抓过 1 个真站图片，未覆盖 302 链、Content-Length 缺失、超 6 MB 的真实响应。
3. **EXIF**：只用手写合成 APP1 测过 1/2/3/6 与无 EXIF；4/5/7/8 的落点由映射表推导，未用真机照片比对。
4. **GUI 视觉**：未启动常驻 GUI（任务要求），132 px / 56 px 的观感、圆角与占位对齐只能按主题常量推断，未截图验收。
5. **真实播放器联调**：未在网易云/QQ 播放中观察换曲时的封面切换与纹理缓存行为。

## 11. 遗留

1. **webp 未开**：`image` 只开了 jpeg+png；遇到 WebP 封面按「未启用解码」处理。要支持只需给特性加 `webp`，解码分支已经能识别 RIFF/WEBP。
2. **EXIF 只处理 orientation**：其他 tag（色彩空间、缩略图、GPS）一律忽略；PNG 的 `eXIf`/APNG 也未处理。
3. **无磁盘缓存**：重启后同一封面会重新下载。
4. **无重试/退避**：失败后只有 URL 变化（换曲）才重试，同一首不会自动重试。
5. **无条件请求**：没带 `If-None-Match`/`If-Modified-Since`，304 省流未利用。
6. **常量写死**：16 项 / 12 MB / 640 / 8 张纹理都是常量；没有配置项。
7. **Content-Type 严格**：缺失 Content-Type 的响应一律拒，即使魔数是合法 JPEG/PNG。

## 12. 耗时

约 40 分钟（2026-11-15 05:38–06:05 CST）：勘察与依赖 API 核对 ~12 min（windows 0.58 / egui 0.29 的签名逐个从 vendored 源码核对）、实现 ~15 min、编译与修 1 条方向断言 ~8 min、文档 ~5 min。

## 13. 修订：封面改从 GSMTC 缩略图取（2026-11-16）

§10 第 1 条说的「QQ 音乐（UIA）与 GSMTC 都不提供封面 URL」只对 URL 成立 —— **GSMTC 提供缩略图字节**。
原版 `players__media_artwork.py` 就是从 Windows 媒体会话读缩略图（`_read_thumbnail_bytes`，上限 2 MiB、2 s 超时、后台线程），
Rust 移植时把 `artwork_url` 填成空串就结束了，于是 QQ 播放时永远没有封面。

改动：

| 位置 | 内容 |
| --- | --- |
| `crates/halo-players/src/base.rs` | `TrackInfo.artwork: Option<Arc<[u8]>>`：播放器直接给的封面字节，优先于 `artwork_url` |
| `crates/halo-players/src/gsmtc.rs` | `read_thumbnail`：`IMediaProperties.Thumbnail()` → `OpenReadAsync` → `DataReader`，先看 `Size()`，0 或 >2 MiB 放弃；`ArtworkSlot` 以曲目键缓存，**每首歌只读一次**（读失败也记下来，不每拍重试） |
| `crates/halo-players/src/qqmusic.rs` | UIA 只给文字，换歌时向 GSMTC 的 QQ 会话补一次缩略图；`same_track` 把标题/歌手按集合比较（窗口标题与媒体会话可能颠倒），防止把上一首的封面贴到新歌 |
| `crates/halo-app/src/artwork.rs` | `ArtworkLoader::sync_bytes(key, bytes)` 与 `sync(url)` 共用同一套线程/缓存/generation，只是把 `fetch_cover` 换成 `decode_cover(bytes, "")`（走魔数识别） |
| `crates/halo-app/src/player_worker.rs` | 有字节走 `sync_bytes(track.key())`，否则仍走 `sync(artwork_url)` |

真机取证（`cargo test -p halo-players --offline real_machine_lists_media_sessions -- --ignored --nocapture`）：

```
gsmtc #0 aumid="QQMusic.exe" raw_status=5 status=Paused pos=90836ms dur=160100ms title="从南到北" artist="刘淼" album="再见" art=33000B
gsmtc #1 aumid="MSEdge" raw_status=5 ... art=14158B
```

QQ 会话确实带 33 000 字节缩略图；`qqmusic::tests::real_machine_reads_current_track` 的每轮输出也带 `art=33000B`。

已知代价与边界：

1. 缩略图读在播放线程上同步做（每首歌一次）；原版放在守护线程 + 2 s 超时，这里没做。真机读数在毫秒级，先接受这个取舍。
2. 只认 `jpeg/png`（§11 第 1 条），缩略图若是 WebP 仍会失败。
3. `same_track` 比对不上时不贴封面，下一拍再试；一直对不上就一直没封面（不会贴错）。
4. 封面缓存键从 URL 换成 `track.key()`（`标题|歌手|专辑`），同一首歌重播命中缓存、不重读缩略图。
