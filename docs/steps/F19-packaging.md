# F19 — 发布资源与版本一致

- 状态：完成（halo-services 14 条单测全绿；clippy -D warnings 干净；check-packaging.ps1 / check-installer.ps1 均 exit 0）
- 影响范围：
  - 重写 `crates/halo-services/src/distribution.rs`（45 → 561 行，含测试）
  - 新增 `crates/halo-app/assets/distribution.json`（1 行）
  - 新增 `crates/halo-app/assets/icons/icon.ico`（48595 字节）、`icon-256.png`（16541 字节）
  - 新增 `scripts/check-packaging.ps1`（86 行）
- 对照原版：`reports/spec_infra.md` §2（`src_py/distribution.py` 172-209 行）、§9（资源文件 475-493 行）、§10「分发渠道」行
- 红线：不做联网更新、不做安装上报；Store 渠道只做配置校验，不实现 MSIX

## 1. 发布资源

`crates/halo-app/assets/distribution.json`（与 `scene-preview-index-a160.json` 同目录，后者未改动）：

```json
{"channel":"website","self_update":false,"install_reporting":false,"in_app_uninstall":true,"startup_method":"registry"}
```

| 字段 | 取值 | 本项目 | Python 原版 | 说明 |
|---|---|---|---|---|
| `channel` | `website` / `microsoft-store` | `website` | `website` | 字符串枚举，JSON 里就是字面量 |
| `self_update` | bool | **false** | true | 红线条：不实现联网更新，字段只保留解析兼容 |
| `install_reporting` | bool | **false** | true | 红线条：不上报安装量 |
| `in_app_uninstall` | bool | true | true | 设置页显示应用内卸载入口 |
| `startup_method` | `registry` / `msix-startup-task` | `registry` | `registry` | 对应 halo-win `startup.rs` 的 HKCU Run |

**偏离原版的两处**（必须记账）：

1. `self_update` / `install_reporting` 由 true 改为 false。原版靠 `update.xinshentu.top` 做更新与统计；
   本项目红线禁止联网更新与上报，因此这两个开关恒 false，代码里也没有对应的网络实现。
2. `self_update` / `install_reporting` 的**缺省值**也改为 false（Python 的缺省是 `channel is website`，即 true）。
   只有 `in_app_uninstall` 保留「缺省 = 是否官网渠道」的语义。缺文件/坏文件降级时得到的就是上面这份官网默认值。

## 2. API（`crates/halo-services/src/distribution.rs`）

```rust
pub const CONFIG_FILE_NAME: &str = "distribution.json";

pub enum Channel { Website, MicrosoftStore }
pub enum StartupMethod { Registry, MsixStartupTask }
impl Channel { pub const fn as_str(self) -> &'static str }
impl StartupMethod { pub const fn as_str(self) -> &'static str }

pub struct DistributionFeatures {
    pub channel: Channel,
    pub self_update: bool,
    pub install_reporting: bool,
    pub in_app_uninstall: bool,
    pub startup_method: StartupMethod,
}
impl DistributionFeatures {
    pub const fn website() -> Self;            // 官网默认值
    pub const fn is_store(&self) -> bool;
    pub const fn show_uninstall(&self) -> bool; // 保留的原入口
    pub const fn autostart_supported(&self) -> bool; // 仅 registry 为 true（MSIX 未实现）
}
impl Default for DistributionFeatures { /* = website() */ }

pub fn load_checked(assets_dir: &Path) -> Result<DistributionFeatures, DistributionError>;
pub fn load(assets_dir: &Path) -> DistributionFeatures; // 失败 → eprintln 一行 + website 默认值
```

`assets_dir` 是**资源目录**（打包后为 exe 同级 `assets/`），不是 json 文件本身。

校验规则（与原版 §2.3 对应，错误信息带具体原因而不是笼统一句）：

| 情况 | 结果 |
|---|---|
| 文件不存在 | `load_checked` 返回 `Ok(website 默认值)`（静默降级，与原版一致） |
| 读失败 / 非 UTF-8 | `DistributionError::Read`，`Display` 含路径 |
| 非法 JSON | `InvalidJson` |
| 顶层不是对象 | `NotObject` |
| `channel` 非 `website`/`microsoft-store` | `UnknownChannel(实际值)` |
| `startup_method` 非 `registry`/`msix-startup-task` | `UnknownStartupMethod(实际值)` |
| 开关不是 bool（`0`/`1`/`"true"`） | `NotBool { field, value }` |
| store 且任一开关为 true | `StoreSwitchConflict { field }` |
| store 且 `startup_method != msix-startup-task` | `StoreStartupConflict` |

`load()` 是给 UI 用的入口：出错只打 `[distribution] 发布渠道配置无效，已降级为官网默认值：<具体原因>` 到 stderr，
返回官网默认值，**任何情况下都不 panic**（spec §9 风险 2）。`Display` 全部中文，可直接进日志。

未实现（刻意）：`TUTOOLS_DISTRIBUTION_CONFIG` 环境变量覆盖、`OnceLock` 全局缓存、MSIX StartupTask。
前两者由调用方决定（启动时 load 一次即可），MSIX 属第二阶段。

## 3. 测试（14 条，`cargo test -p halo-services --offline`）

| 用例 | 覆盖点 |
|---|---|
| `missing_file_degrades_to_website_defaults` | 缺文件降级（两个入口都验） |
| `valid_website_config_loads` | 合法官网配置 |
| `valid_store_config_loads` | 合法 Store 配置 |
| `unknown_channel_reports_the_value` | 非法 channel，错误里带原值 |
| `non_string_channel_is_rejected` | channel 是数字 |
| `unknown_startup_method_is_rejected` | 非法 startup_method |
| `non_bool_switch_is_rejected` | `1` / `"true"` / `0` 三种非 bool |
| `store_cannot_enable_website_switches` | store + 三个开关各自冲突 |
| `store_requires_msix_startup` | store + 缺省 registry |
| `store_defaults_turn_switches_off` | store 缺省开关取 false |
| `unknown_fields_are_ignored` | 未知字段忽略（向前兼容） |
| `invalid_json_is_reported_with_the_path` | 坏 JSON，信息含文件名 |
| `non_object_json_is_rejected` | 顶层数组 |
| `load_never_panics_on_any_error` | `load()` 在坏配置上回落默认值 |

测试用临时目录建在 `target/distribution-test-tmp/`（`CARGO_MANIFEST_DIR/../../target`）而不是 `%TEMP%`：
本机受限环境下 `%TEMP%` 写入被拒（`PermissionDenied`），`target/` 是构建产物目录，用例结束即删。

## 4. 图标

生成方式：bundled Python（`load_workspace_dependencies` 给出的解释器，含 Pillow），脚本经 stdin 内联执行，
**没有落盘任何生成脚本、没有装包、没有给 Cargo 加 image/ico 依赖**。

视觉（Night Console）：`#07090D` 圆角方块（半径 22%，四角透明）+ `#F2A33C` 细环（环宽 ≈ 6.8% 边长，
16px 帧钳到 1.7px）+ 环内极简 H（32px 起）或光点（16px）。无渐变、无阴影、无紫色。
绘制在 8× 超采样画布上再 LANCZOS 缩到目标尺寸，小尺寸不糊。

| 产物 | 帧/尺寸 | 字节 |
|---|---|---|
| `assets/icons/icon.ico` | 16 / 32 / 48 / 64（32bpp BMP 帧）+ 256（PNG 帧） | 48595 |
| `assets/icons/icon-256.png` | 256×256 | 16541 |

ICO 是手写容器（ICONDIR + ICONDIRENTRY + BMP/PNG 负载），没有用 Pillow 的 `save(format="ICO")`，
因为后者只能从一张图缩放出所有尺寸，无法给 16px 单独换画法。自检结果：回读 `ico.sizes()` =
`[(16,16),(32,32),(48,48),(64,64),(256,256)]`；16px 帧放大 8× 目视为「环 + 中心光点」，非全黑、非糊块。

## 5. 版本一致性

唯一来源仍是 workspace `Cargo.toml` 的 `0.1.0` → `halo-core::APP_VERSION`（未改）。三处必须一致：

1. `Cargo.toml` `[workspace.package] version`
2. `installer/tutools-halo.iss` `#define AppVersion`
3. `crates/halo-app/assets/distribution.json` 存在且 `channel=website`

检查：

```
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/check-packaging.ps1
packaging ok 0.1.0
```

负例（把 iss 的 AppVersion 改成 9.9.9）：
`packaging check failed: Cargo.toml version '0.1.0' does not match installer AppVersion '9.9.9'`，exit 1。

脚本按 `[workspace.package]` 段落定位版本（不会误读 `[workspace.dependencies]` 里的 `version = "1"`），
输出 ASCII，PS 5.1 与 7.x 都能跑。

## 6. 遗留 / 接线点（交给后续）

- **窗口图标、托盘图标尚未接进 halo-app**：`icon.ico` 已在 assets 里，但 `crates/halo-app/src/**` 目前
  没有任何 `assets` 引用（grep 确认），需要 F03（窗口）/ F06（托盘）自己 embed 或运行时读取。
- **assets 打包位置 = exe 同级 `assets/`**（安装器 `DestDir: "{app}\assets"`）。halo-app 目前尚未定义
  「资源根目录」函数，接线时按 `std::env::current_exe()?.parent()/assets` 解析即可；开发态可直接用
  `CARGO_MANIFEST_DIR/assets`。
- `distribution::load` **目前没有调用方**（halo-app 设置页未接）。接线后设置页的「卸载」入口读
  `show_uninstall()`，自启开关先判 `autostart_supported()`。
- Store 渠道只到「校验通过 + 返回不支持」为止：`autostart_supported()` 对 `msix-startup-task` 返回 false，
  没有 MSIX 打包、没有 StartupTask、没有 AUMID 分支。
- 未做 `TUTOOLS_DISTRIBUTION_CONFIG` 环境变量覆盖（原版有），如测试需要可后加一个参数入口。
