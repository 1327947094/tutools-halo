# F23 — 播放器图标提取（halo-win / player_icons）

- 状态：**后端完成；新增 7 条单测全绿，halo-win 全量测试 26 + 16 条通过（1 条需要硬件的用例仍 ignored），clippy 干净；QQ 音乐与网易云在本机实测取到 256×256 图标，导出 PNG 目检颜色/朝向/透明正确；kugou / soda / kuwo / lxmusic 本机未安装，只有映射单测**
- 影响范围：新增 `crates/halo-win/src/player_icons.rs`（672 行，含 7 条单测）；改 `crates/halo-win/src/lib.rs`（加 `pub mod player_icons;`，与其它模块一样挂 `#[cfg(windows)]`）；改 `crates/halo-win/Cargo.toml`（只多一个 windows feature：`Win32_System_Diagnostics_ToolHelp`，Toolhelp 进程枚举用）
- 依赖：沿用 `windows` 0.58；**未新增任何 crate**。原有占位 `crates/halo-win/src/icons.rs` 保持不动（`extract_app_icon` 仍恒返回 `None`），新代码独立成模块，两者互不引用
- 未改动：`crates/halo-app`、`crates/halo-players`、其它 crate、git

## 1. 来源

对齐原版 `src_py/player_icons.py` 与 `docs/PLAN-overview-icons-lyrics.md` S4：

- 图标来自**用户机器上已安装播放器 exe 自带的图标资源**，不打包第三方 logo、不联网。
- 候选 exe：`qqmusic.exe` / `cloudmusic.exe` / `kugou.exe` / `lx-music-desktop.exe` / `sodamusic.exe` / `kwmusic.exe`。
- 本模块只负责「找到 exe → 取出 RGBA 像素」；画多大、什么时候画、取不到时画什么由 halo-app 决定（见 §6）。

## 2. 发现顺序

`find_executable` 严格按下面的顺序找，命中即返回，全部失败返回 `None`：

| 顺序 | 手段 | 实现要点 | 本机证据 |
| --- | --- | --- | --- |
| 1 | 运行中进程 | `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS)` → `Process32FirstW/NextW` 比 `szExeFile` → `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` → `QueryFullProcessImageNameW` | 取证时 QQ 音乐与网易云都没运行，这一步未命中（`tasklist` 无匹配） |
| 2 | 注册表 App Paths | 三个根依次查 `App Paths\<exe>` 的**默认值**：`HKCU\Software\Microsoft\Windows\CurrentVersion\App Paths`、`HKLM\...` 同名、`HKLM\Software\WOW6432Node\...` 同名 | `HKLM\...\App Paths\cloudmusic.exe` = `D:\CloudMusic\cloudmusic.exe`（REG_SZ）；QQMusic.exe 三个根都不存在 |
| 3 | 开始菜单 / 桌面 .lnk | 递归收集 `.lnk` → `CoCreateInstance(ShellLink)` + `IShellLinkW::GetPath`（`IPersistFile::Load` 传 `STGM_READ`）→ 目标文件名与 `exe_name` 大小写不敏感相等 | QQ 音乐不在 App Paths、进程也没运行，唯一可能是本步：探针拿到 `D:\QQMusic\QQMusic.exe`，与计划里记录的 `C:\ProgramData\...\腾讯软件\QQ音乐\QQ音乐.lnk` 目标一致 |

细节：

- 注册表只认 `REG_SZ` / `REG_EXPAND_SZ`；值带引号时去掉引号；不展开 `%VAR%`（见 §7）。
- 快捷方式扫描根：`%APPDATA%\Microsoft\Windows\Start Menu\Programs`、`%ProgramData%\Microsoft\Windows\Start Menu\Programs`、`%USERPROFILE%\Desktop`、`%PUBLIC%\Desktop`；深度上限 8，一次最多解析 1024 个 `.lnk`（实测本机开始菜单扫描毫秒级，7 条单测整体 0.19 s）。
- COM：`CoInitializeEx(COINIT_APARTMENTTHREADED)`；只有 HRESULT 成功（`S_OK` / `S_FALSE`）才配 `CoUninitialize`，遇到 `RPC_E_CHANGED_MODE` 不动引用计数、直接继续用。
- 命中后一律 `is_file()` 校验，返回的路径一定存在。
- 不复用 `halo-players/src/win32.rs` 的 Toolhelp 代码：那是另一个 crate 的私有 helper，且只返回 pid、拿不到映像路径，跨 crate 依赖会让 halo-win 反向依赖 halo-players。

## 3. 提图与解码

```
extract_icon(exe, size)
  ├─ SHDefExtractIconW(exe, index=0, flags=0, phiconlarge, phiconsmall=NULL, nIconSize)
  │     nIconSize 低 16 位 = 大图标边长，高 16 位传 0（不请求小图标）
  │     失败按 size_ladder 依次退：256 → 64 → 48 → 32（只保留比请求值小的挡位）
  ├─ 全部拿不到 → ExtractIconExW(exe, 0, &large, NULL, 1) 兜底（通常 32px）
  └─ hicon_to_rgba(hicon)
        GetIconInfo → hbmColor / hbmMask
        ├─ 有彩色位图：GetObjectW(BITMAP) 取宽高 → GetDC(NULL) + GetDIBits
        │     32bpp / BI_RGB / biHeight 取负（top-down）→ 得到 BGRA → 交换 R/B 得 RGBA
        ├─ 没有彩色位图（纯单色图标）：掩码高度是图标的两倍（上半 AND、下半 XOR），
        │     取 1bpp 位，AND 位 0 = 黑色前景、1 = 透明
        └─ alpha 全 0 时用 hbmMask 的 1bpp 位补透明（mask 位 1 = 透出背景），
              仍全 0 就统一置 255，避免 UI 画出全透明
```

- 宽高按**实际资源**返回，不强制等于请求的 `size`：请求 256 时如果 exe 最大只有 48，就返回 48×48。
- 资源释放覆盖所有返回路径：`IconBitmaps`（两个 HBITMAP 的 `DeleteObject`）、`ScreenDc`（`ReleaseDC`）、`ComGuard`（`CoUninitialize`）都是 Drop guard；HICON 在取图与降级的每个使用点 `DestroyIcon`。
- 尺寸上限 1024px、单张最多 1024×1024×4 字节，异常尺寸直接返回 `None`，不 panic。

## 4. API（halo-app 按此签名调用，已对齐计划 S5）

```rust
pub struct RgbaIcon {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,   // width * height * 4，RGBA8 非预乘
}

/// 播放器键 → exe 文件名；未知键（含 demo / windows）返回 None。
pub fn executable_name(key: &str) -> Option<&'static str>

/// 找已安装播放器 exe：进程 → App Paths（三个根）→ 开始菜单/桌面 .lnk；失败 None。
pub fn find_executable(exe_name: &str) -> Option<std::path::PathBuf>

/// 提图标：size 取不到时退 64/48/32，再不行用 ExtractIconExW；宽高按实际资源。
pub fn extract_icon(exe: &std::path::Path, size: u32) -> Option<RgbaIcon>

/// 映射 + 发现 + 提取（固定请求 256）；demo / windows / 未安装返回 None。
pub fn player_icon(key: &str) -> Option<RgbaIcon>
```

映射表（`executable_name`，大小写不敏感、忽略首尾空格）：

| key | exe |
| --- | --- |
| `qqmusic` | `QQMusic.exe` |
| `netease` | `cloudmusic.exe` |
| `kugou` | `kugou.exe` |
| `soda` | `sodamusic.exe` |
| `kuwo` | `kwmusic.exe` |
| `lxmusic` | `lx-music-desktop.exe` |
| `demo` / `windows` / 其它 | 无（`None`） |

`executable_name` 是为单测和一次性探针额外公开的纯函数，不改变 halo-app 需要的四个入口。

## 5. 实测（本机，2026-11-15）

一次性 `crates/halo-win/examples/icon_probe.rs` 打印，取证后已删除（不留在仓库里）：

| key | exe | 找到的路径 | 发现方式 | 图标 | rgba 字节 | 不透明像素 |
| --- | --- | --- | --- | --- | --- | --- |
| qqmusic | QQMusic.exe | `D:\QQMusic\QQMusic.exe` | 开始菜单 .lnk | **256×256** | 262144 | 49334 |
| netease | cloudmusic.exe | `D:\CloudMusic\cloudmusic.exe` | App Paths（HKLM） | **256×256** | 262144 | 63016 |
| kugou | kugou.exe | `None` | 本机未安装 | — | — | — |
| soda | sodamusic.exe | `None` | 本机未安装 | — | — | — |
| kuwo | kwmusic.exe | `None` | 本机未安装 | — | — | — |
| lxmusic | lx-music-desktop.exe | `None` | 本机未安装 | — | — | — |
| demo / windows | — | `None` | 占位播放器 | — | — | — |

同一 exe 分别请求不同尺寸（exe 资源里确实有这几个挡位）：

| 请求 | QQ 音乐 | 网易云 |
| --- | --- | --- |
| 256 | 256×256 / 262144 B / 49334 px | 256×256 / 262144 B / 63016 px |
| 64 | 64×64 / 16384 B / 3169 px | 64×64 / 16384 B / 3984 px |
| 32 | 32×32 / 4096 B / 822 px | 32×32 / 4096 B / 1008 px |

像素目检：把 RGBA 叠加中灰背景导出 BMP→PNG，QQ 音乐是**黄底绿音符**（透明背景正确）、网易云是**红底白音符**（圆角方形不透明），色序、行序、透明度都对；临时导出例程已删除，图片只留在 `target/icon_probe/`（git 忽略）。

复现命令：

```
cargo test -p halo-win --offline        # lib 26 passed（其中新增 7 条 player_icons）+ tests/enumeration 16 passed + hardware_probe 1 ignored
cargo clippy -p halo-win --all-targets --offline -- -D warnings   # 干净
```

## 6. 默认样式约定（画由 halo-app 负责，本模块不画）

- `player_icon` / `extract_icon` 返回 `None` 是**正常结果**（未安装、受保护进程、资源异常）。调用方不要重试、不要 panic，直接画默认样式。
- 默认样式（S5）：圆角方形 RAISED 底 + 播放器首字母或音符 glyph（主题色），不依赖任何第三方 logo。
- 拿到 `RgbaIcon` 时用 `ColorImage::from_rgba_unmultiplied`（本模块输出**非预乘** alpha），按 `width/height` 等比缩放居中，不要假设它等于请求尺寸。
- 提取有 COM / GDI 调用，必须在**后台线程**调用一次；纹理按播放器 key 缓存在 `ctx.data`，不要每帧重取。
- 建议请求尺寸 64–128（歌词页空态、封面徽标够用）；256 只在需要大图时用，当前 `player_icon` 固定 256。

## 7. 未验证项与已知限制

1. **kugou / soda / kuwo / lxmusic 真机图标未验证**：本机没装这四个播放器，只有 `executable_name` 映射单测与「找不到返回 None」的行为验证。
2. **只目检了已安装的两个播放器**：QQ 音乐与网易云已导出 PNG 人工确认颜色/朝向/透明正确（黄底绿音符、红底白音符）；其余四个未安装，无法目检。halo-app 贴图后仍需看一眼不同尺寸下的缩放效果。
3. **App Paths 只查三个根**，不查 `HKCU\Software\WOW6432Node\...` 与 `HKCU\Software\Classes\...`；`REG_EXPAND_SZ` 的值不展开 `%VAR%`（本机两处实测都是绝对路径，未触发）。
4. **权限**：`OpenProcess` 打不开的受保护进程会跳过进程路径，落到 App Paths / .lnk；管理员运行的应用通常也不影响后两步。
5. **快捷方式扫描范围有限**：只扫 APPDATA/ProgramData 开始菜单与 USERPROFILE/PUBLIC 桌面；OneDrive 重定向桌面、自定义开始菜单目录，以及超过 1024 个 `.lnk` 或深于 8 层的目录不覆盖。
6. **DPI**：返回的是 exe 里的原始挡位（20/24/32/48/64/256 之类），不跟随系统缩放；UI 侧自己缩放。
7. **图标索引固定 0**：只取 exe 的第一个图标资源组（与原版一致）；主图标不在 index 0 的 exe 会拿到别的图标。
8. **纯单色图标路径**只有代码与逻辑校验，本机两个播放器都走 32bpp 彩色路径。

## 8. halo-app 前端接线（本轮补）

- 新增 `crates/halo-app/src/player_icons.rs`：`icon_texture` 按 key 缓存纹理，首次请求起后台线程调用本模块；`paint_icon_at` 负责贴图；`paint_note` 画矢量音符；`player_mark` 画「图标 + 名称」空态。
- `artwork::cover_with_badge`：有封面时在左下角叠 22–40 px 播放器徽标；没有封面/没有曲目时用播放器图标当封面主体，取不到图标时用矢量音符，绝不使用 `♪` 字符（msyh 缺字形，会变问号）。
- 概览无曲目时整张卡居中显示图标 + 「未检测到播放器」；歌词页时间轴空态显示 64 px 图标 + 名称 + 「还没在播放」。
- 实测：网易云（App Paths → D:\CloudMusic\cloudmusic.exe）与 QQ 音乐（开始菜单 .lnk → D:\QQMusic\QQMusic.exe）的 256×256 图标都能在 UI 里正确显示；酷狗未安装时落到默认音符。
- 证据：`docs/ui/icon-demo/`；说明见 F24。




