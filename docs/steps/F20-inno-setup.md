# F20 — Inno Setup 安装脚本

- 状态：脚本与静态校验完成；**本机没有 iscc，未实际编译**（不装软件、不改系统）
- 影响范围：新增 `installer/tutools-halo.iss`（74 行）、`scripts/check-installer.ps1`（166 行）
- 依据：任务书 F20 + `reports/spec_infra.md` §9（资源文件）
- 红线：脚本里没有 `update.xinshentu.top`、没有 `service-config`、没有任何联网更新/上报字段

## 1. 脚本结构

| 段 | 内容 | 要点 |
|---|---|---|
| 头部 `#define` | `AppName` / `AppVersion` / `AppExeName` | 版本号必须与 Cargo.toml 一致（check-packaging.ps1 把关） |
| `[Setup]` | 应用标识、目录、压缩、图标、架构 | 见 §2 |
| `[Tasks]` | `desktopicon`（桌面快捷方式）、`autostart`（开机自启） | 两个都默认不勾 |
| `[Files]` | halo.exe + 2 个 assets json + 2 个图标 | 相对路径以 `.iss` 所在目录为基准，`..` 即仓库根 |
| `[Icons]` | 开始菜单程序项 + 卸载项 + 可选桌面图标 | 桌面项绑 `desktopicon` task |
| `[Registry]` | HKCU Run 自启项 | 绑 `autostart` task，`uninsdeletevalue` |
| `[Run]` | postinstall 启动 `halo.exe` | `nowait postinstall skipifsilent` |
| `[UninstallDelete]` | 只删 `{app}\assets` | 程序文件，不含用户数据 |
| `[Code]` | 卸载后询问是否删除 `%LOCALAPPDATA%\Tutools-Halo` | 默认 No |

## 2. 字段清单

| 字段 | 值 | 说明 |
|---|---|---|
| `AppId` | `{{8E2F5A31-9C4B-4A7D-8F25-3B1E6C0D4A72}` | 固定 GUID，升级/覆盖安装靠它，不能改 |
| `AppName` | `Tutools-Halo` | |
| `AppVersion` | `0.1.0` | 与 `Cargo.toml` / distribution.json 同源 |
| `AppPublisher` | `Tutools-Halo` | 无公司主体，用产品名占位 |
| `DefaultDirName` | `{autopf}\Tutools-Halo` | 默认管理员安装 → `C:\Program Files\Tutools-Halo` |
| `DefaultGroupName` | `Tutools-Halo` | 开始菜单组 |
| `DisableProgramGroupPage` | `yes` | 单组应用，跳过选组页 |
| `OutputDir` | `output` | 产物落在 `installer/output/` |
| `OutputBaseFilename` | `Tutools-Halo-{#AppVersion}-setup` | → `Tutools-Halo-0.1.0-setup.exe` |
| `Compression` | `lzma2` | |
| `SolidCompression` | `yes` | |
| `WizardStyle` | `modern` | |
| `ArchitecturesInstallIn64BitMode` | `x64compatible` | **需要 Inno Setup 6.3+** |
| `MinVersion` | `10.0` | Windows 10 起 |
| `SetupIconFile` | `..\crates\halo-app\assets\icons\icon.ico` | 安装器自身图标（F19 产物） |
| `UninstallDisplayIcon` | `{app}\halo.exe` | 「应用和功能」里显示的图标 |
| `UninstallDisplayName` | `Tutools-Halo` | |

`[Files]` 五条 Source（全部 `ignoreversion`）：

```
..\target\release\halo.exe                                  → {app}
..\crates\halo-app\assets\scene-preview-index-a160.json     → {app}\assets
..\crates\halo-app\assets\distribution.json                → {app}\assets
..\crates\halo-app\assets\icons\icon.ico                  → {app}\assets\icons
..\crates\halo-app\assets\icons\icon-256.png              → {app}\assets\icons
```

安装后布局：`{app}\halo.exe`、`{app}\assets\distribution.json`、`{app}\assets\scene-preview-index-a160.json`、
`{app}\assets\icons\*`。halo-app 接线时按「exe 同级 `assets/`」找资源。

## 3. 卸载保留用户数据（红线策略）

- `[UninstallDelete]` 只写 `Type: filesandordirs; Name: "{app}\assets"` —— 程序文件，随时可删。
- 用户数据 `%LOCALAPPDATA%\Tutools-Halo`（`HALO_LYRICS_DATA_DIR` 可覆盖）**绝不静默删除**：
  `[Code]\CurUninstallStepChanged(usPostUninstall)` 里先 `DirExists`，再
  `MsgBox(..., mbConfirmation, MB_YESNO or MB_DEFBUTTON2)`，默认按钮是 No；只有用户点 Yes 才 `DelTree`。
- 目录不存在时直接跳过，卸载过程不会因为缺少目录而报错。
- 因此「卸载 → 重装」默认保留设置；想清干净的用户在弹窗里点 Yes 即可。

## 4. 开机自启与 F02 的关系

`[Tasks] Name: "autostart"`（默认不勾）→ `[Registry]` 写：

```
HKCU\Software\Microsoft\Windows\CurrentVersion\Run
  值名: Tutools-Halo
  值:   "<安装目录>\halo.exe" --autostart
  标记: uninsdeletevalue
```

与 `crates/halo-win/src/startup.rs`（F02）**完全同一个键名与值名**（`RUN_KEY` / `APP_VALUE = "Tutools-Halo"`，
值内容同样带 `--autostart`）。两边都写同一个值，不会出现第二条；应用内开关关闭时删的也是这条。

## 5. 静态校验（`scripts/check-installer.ps1`）

```
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/check-installer.ps1
source skip: ..\target\release\halo.exe (not built)
source ok: ..\crates\halo-app\assets\scene-preview-index-a160.json
source ok: ..\crates\halo-app\assets\distribution.json
source ok: ..\crates\halo-app\assets\icons\icon.ico
source ok: ..\crates\halo-app\assets\icons\icon-256.png
red line clear: update.xinshentu.top
red line clear: service-config
red line clear: api/v1/
red line clear: self_update
red line clear: install_reporting
warning: release exe not built yet: ..\target\release\halo.exe (pass -RequireExe to make this fatal)
installer check ok
```

检查项：

1. `[Setup]` 必填：AppName / AppVersion / DefaultDirName / DefaultGroupName / OutputBaseFilename /
   SetupIconFile / UninstallDisplayIcon，以及 Compression=lzma2、SolidCompression=yes、WizardStyle=modern、
   ArchitecturesInstallIn64BitMode=x64compatible。
2. `[Files]` 必须含 exe + 两个 assets json + icon.ico，DestDir 必须含 `{app}\assets` 与 `{app}\assets\icons`。
3. 逐条 `Source:` 检查磁盘上真实存在（相对 `installer/` 解析，与 Inno 一致）。
   `..\target\release\halo.exe` 缺失时默认只 warning（当前工作区 halo-app 未完整编译），
   加 `-RequireExe` 即变成失败 —— 正式出包时必须带这个开关。
4. 红线字符串：`update.xinshentu.top` / `service-config` / `api/v1/` / `self_update` / `install_reporting`。
5. `[Code]` 必须存在、必须 `ExpandConstant('{localappdata}\Tutools-Halo')` 且用 `MB_DEFBUTTON2`；
   `[UninstallDelete]` 段内不得出现 `localappdata`。

负例验证（把 AppVersion 改 9.9.9 并塞一行 `update.xinshentu.top`）：脚本 exit 1 并逐条报
`Source does not exist` / `forbidden string in installer script: update.xinshentu.top`。

## 6. 手工验收步骤（需装有 Inno Setup 6.3+ 的机器）

1. `cargo build --release -p halo-app`（本工作区当前编译不过，等设置页重写完成）→ 产出 `target\release\halo.exe`。
2. `powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/check-installer.ps1 -RequireExe` → `installer check ok`。
3. `"C:\Program Files (x86)\Inno Setup 6\ISCC.exe" installer\tutools-halo.iss`
   → 期望 `installer\output\Tutools-Halo-0.1.0-setup.exe`，编译日志 0 errors。
4. 双击安装：默认目录应为 `C:\Program Files\Tutools-Halo`，安装器图标为橙环 H。
5. 检查安装目录：`halo.exe`、`assets\distribution.json`、`assets\scene-preview-index-a160.json`、
   `assets\icons\icon.ico`、`assets\icons\icon-256.png`。
6. 开始菜单有 Tutools-Halo 与 Uninstall；「应用和功能」图标正确（UninstallDisplayIcon）。
7. 勾选 autostart 安装 → `reg query HKCU\Software\Microsoft\Windows\CurrentVersion\Run /v Tutools-Halo`
   只有一条，值形如 `"C:\Program Files\Tutools-Halo\halo.exe" --autostart`；卸载后应被删除。
8. 卸载 → 弹窗询问是否删除 `%LOCALAPPDATA%\Tutools-Halo`，默认 No；直接回车/关闭后该目录仍在。
   再装一次，设置应还在。
9. 红线复验：`findstr /i "xinshentu service-config" installer\tutools-halo.iss` 无输出。

## 7. 遗留

- **未实际编译**：本机无 iscc（夜间无人值守、禁止装软件），只交付脚本 + 静态校验。
- **无中文语言包**：Inno Setup 6 发行包不带 `ChineseSimplified.isl`，脚本未 `[Languages]`，
  向导 UI 为英文（自定义描述也是英文）。要中文需另装官方翻译文件后加 `[Languages]`。
- **未签名**：没有代码签名证书，SmartScreen 会告警；安装包命名已带版本号，便于后续接签名。
- `OutputDir=output` 会在 `installer/output/` 产生产物；`.gitignore` 不归本代理改，需要时由调度代理补一行
  `installer/output/`。
- 没有 `[UninstallRun]`：应用无后台常驻进程，卸载时不需要先停服务/进程。
- `AppId` 里的 GUID 是本次新生成的静态值，一经发布不可改（改了会被当成另一个产品）。
