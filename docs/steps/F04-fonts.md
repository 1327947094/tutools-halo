# F04 — 字体私有注册与族名

- 状态：完成（`msyh.ttc` 族名解析、系统族注册表命中、GUI 里 `halo-display` 应用均有真机证据）。过程中修掉两个会让「font_family 命中系统族」静默失效的真实 bug。
- 影响范围：
  - 重写 `crates/halo-win/src/fonts.rs`（约 380 行，含 7 个单测）
  - `crates/halo-app/src/ui/mod.rs`：`ensure_fonts` / `apply_display_family`
  - `crates/halo-app/src/main.rs`：`report_fonts`（`--self-test` 第一行打印字体结论）
- 对照：`docs/RUN_PLAN.md` F04 验收口径；原版 `fonts.py` 的 AddFontResourceEx + 族名回退
- 契约：不引新依赖（自写 name 表解析，不用 DirectWrite）；注册失败不 panic，回退主题默认 `msyh.ttc`

## 1. API

```rust
pub fn register_private(path: &Path) -> bool;      // AddFontResourceExW(FR_PRIVATE)
pub fn family_name(path: &Path) -> Option<String>; // 读文件 → family_name_from_bytes
pub fn family_name_from_bytes(bytes: &[u8]) -> Option<String>;
pub fn system_font_path(family: &str) -> Option<PathBuf>; // HKLM ...\Fonts 值名 → 文件名
pub fn resolve(custom_file: &str, font_family: &str) -> Option<FontChoice>;

pub enum FontSource { CustomFile, SystemFamily }   // as_str() = "custom_font_file" / "window.font_family"
pub struct FontChoice { pub path: PathBuf, pub family: Option<String>, pub source: FontSource }
```

解析优先级（`resolve`）：`settings.window.custom_font_file`（文件存在才算）→ `system_font_path(settings.window.font_family)` → `None`（主题默认：`C:\\Windows\\Fonts\\msyh.ttc`，回退 `simhei.ttf`，见 `ui/theme.rs`）。

## 2. name 表解析（不引新依赖）

- 支持 `ttf`/`otf`/`ttc`：TTC 读 `ttcf` 头，**首套 offset 在 header[12..16]**（不是 [8..12]；这正是第一版在 msyh.ttc 上失败的原因）。
- 表目录按 tag 找 `name`（大端 u32 offset/length，越界即 `None`）。
- 记录取舍：`nameID` 16（typographic family）优先，回退 1（family）；英文 `0x0409` 优先，中文 `0x0804` 次之，语言无关 `0` 再次。
- 编码：platform 0/3 用 UTF-16BE，platform 1（Macintosh）按 Latin-1。

单测断言（真机文件缺省时优雅跳过，不假绿）：

- `parses_family_name_of_msyh_ttc`：`C:\\Windows\\Fonts\\msyh.ttc` 的族名含 `Microsoft YaHei`。
- `parses_family_name_of_single_ttf`：`simhei.ttf` 的族名等于 `SimHei`。
- `rejects_garbage_bytes`：空/乱码/目录越界的字节必须返回 `None`（不 panic）。

## 3. 系统族查找：两个真实 bug

`system_font_path` 读 `HKLM\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Fonts`，值名形如
`Microsoft YaHei & Microsoft YaHei UI (TrueType)`，去掉 `(TrueType)`/`(OpenType)` 后缀、按 `&` 拆段、忽略大小写比较，数据是文件名（相对 `%WINDIR%\\Fonts`）。

| Bug | 现象 | 修法 |
|---|---|---|
| `WINDIR` 为空 | 从 MSYS bash / 计划任务启动时 `WINDIR` 常为空串，`system_font_path` 永远 `None`，`font_family=Microsoft YaHei UI` 静默掉到主题默认 | 新增 `windows_directory()`：`WINDIR` → `SystemRoot` → `C:\\Windows`，并用 `fonts_directory_resolves_without_windir` 单测锁住 |
| REG_SZ 末尾 NUL | `RegEnumValueW` 的 `data_len` 含结尾 `\0`，拼出 `C:\\WINDOWS\\Fonts\\msyh.ttc\0`，`is_file()` 为假，查找永远 `None` | `value_data.trim_end_matches('\0').trim()` |

修掉之后同一条命令的真机结果（`--self-test`）：

```text
font_family=Microsoft YaHei  → [通过] 字体：C:\WINDOWS\Fonts\msyh.ttc（族名 "Microsoft YaHei"，私有注册 true）
默认 Microsoft YaHei UI       → [通过] 字体：C:\WINDOWS\Fonts\msyh.ttc（族名 "Microsoft YaHei UI"，私有注册 true）
```

## 4. egui 侧应用

`ui/mod.rs::ensure_fonts`（只跑一次）：

1. `resolve(custom_font_file, font_family)`，`None` 直接返回（主题已装默认字体）。
2. `std::fs::read` + `halo_win::fonts::register_private`（私有注册，不污染系统字体列表）。
3. `theme::install_custom_font(ctx, "custom-font", &bytes)`：沿用既有链路，把字节插进 `Proportional` 首位。
4. `apply_display_family(ctx, &bytes)`：克隆 `ctx.fonts(...)` 的 `FontDefinitions`，插入 `"custom-display"`，把它插到 `FontFamily::Name("halo-display")` 与 `Proportional` 的首位，再 `ctx.set_fonts`。
   - `halo-display` 是 `ui/theme.rs` 里已有的显示族（标题字重用），只把用户族放到首位，后面的中文回退链保持不变。
5. 日志：`字体：来源=... 文件=... 族名=... 私有注册=... halo-display=true`（GUI 启动后 grep 这一行即验收）。

真机 GUI 日志（`.tmp-infra-gui/settings.json` 指定 `custom_font_file=msyh.ttc`）：

```text
[info] 字体：来源=custom_font_file 文件=C:/Windows/Fonts/msyh.ttc 族名="Microsoft YaHei" 私有注册=true halo-display=true
```

`--self-test` 首行（不打 GUI）：

```text
[通过] 字体：C:/Windows/Fonts/msyh.ttc（族名 "Microsoft YaHei"，私有注册 true）
```

## 5. `font_scale_percent`：保留但不应用

- `window.font_scale_percent` 默认 110，**本轮不接 egui zoom**。
- 原因：设置页 1100/1280/1440 三档宽度是按**逻辑尺寸**出图验收的；egui 的 `zoom_factor` 缩放的是像素密度（等价改 DPI），会把「1100 逻辑宽」变成别的可用逻辑宽，三档截图验收会失效。
- 将来接法：在 `ui::HaloApp::new` 里 `ctx.set_zoom_factor(settings.window.font_scale_percent as f32 / 100.0)`（egui 0.29 的缩放入口；接入时按当时的 egui 版本核实具体 API 名），同时把三档验收改成「逻辑尺寸不变、只看像素密度」或重新定档。
- 在接入前，设置页应保持「仅保存不生效」的文案（设置页由别人负责，本轮不改）。

## 6. 未验证 / 风险

- 只验证了 `msyh.ttc` / `simhei.ttf` 的族名解析；压缩字体（CFF/OTF）与变体名（nameID 21/22）未覆盖，坏字体会返回 `None` 并回退主题默认（可接受）。
- 自定义字体的**显示效果**只验证了「`halo-display` 被写入并 `set_fonts` 成功 + 日志 true」，没有像素级比对字形；如需视觉证据，lead 侧可截图对照。
- `theme::install_custom_font` 与 `apply_display_family` 会各 `set_fonts` 一次（启动期两次重建字体图集，只在启动时发生，可接受）；没有做耗时测量。
