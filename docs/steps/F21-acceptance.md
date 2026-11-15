# F21 全量验收

> 时间：2026-11-15 07:35–07:52；代码 HEAD 529702a + 工作区未提交改动（只读自检开关）。
> 环境：Windows，125% DPI；设备「花再 Halo 2026 款 · 37350A」在线，固件 1.0.1，音量保持 0。
> 结论：**门禁全绿、7 页三档无裁切、真机只读自检通过、打包静态校验通过；未做任何设备写命令。**

## 1 门禁

命令与末行（工程根 `D:/workProject/my_Halo/new app/tutools-halo`）：

```
cargo test --workspace --offline
    test result: ok. 423 passed; 0 failed; 8 ignored（23 个 test target，含 doc-tests）

cargo clippy --workspace --all-targets --offline -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 2.49s
```

逐 crate 通过数（来自 `target/f21-tests.log`）：

| crate / target | passed | ignored |
|---|---|---|
| halo-app unit | 70 | 0 |
| halo-core unit | 49 | 0 |
| halo-core config_and_scene | 10 | 0 |
| halo-core lyrics_and_clock | 8 | 0 |
| halo-core protocol_golden | 14 | 0 |
| halo-core protocol_m1_full | 34 | 0 |
| halo-device unit | 41 | 0 |
| halo-device hardware_acceptance | 0 | 7 |
| halo-device lyric_chain | 7 | 0 |
| halo-device m2_connection | 11 | 0 |
| halo-device m3_screen_and_text | 17 | 0 |
| halo-device m6_lighting | 7 | 0 |
| halo-device replay_and_channels | 19 | 0 |
| halo-players unit | 85 | 6 |
| halo-services unit | 16 | 0 |
| halo-win unit | 19 | 0 |
| halo-win enumeration | 16 | 0 |
| halo-win hardware_probe | 0 | 1 |

ignored 全部是真机用例（需要人在桌面会话按提示操作，或本环境受限的跨进程读取），不是跳过失败。

## 2 七页 smoke（release 构建）

```
cargo build --workspace --release --offline
    Finished `release` profile [optimized] target(s) in 1m 14s
```

截图（`scripts/capture-pages.ps1`，PER_MONITOR_AWARE_V2，逻辑 1100/1280/1440 → 物理 1375/1600/1800）：

```
HALO_CAPTURE_EXE=target/release/halo.exe \
HALO_CAPTURE_OUTDIR=docs/f21-smoke \
HALO_CAPTURE_DATADIR="C:/Users/raozehui/AppData/Local/Tutools-Halo" \
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/capture-pages.ps1
```

产物 21 张：`docs/f21-smoke/{overview,audio,lyrics,screen,lighting,settings,logs}-{1100,1280,1440}.png`，
尺寸逐张实测 1375×875 / 1600×1025 / 1800×1125，脚本输出 `EXIT=0`。

- 概览：设备在线胶囊、花再 Halo 2026 款 · 37350A、固件 1.0.1、音量 0、QQ「女鞋 (Live) — 黄子弘凡 / 音乐缘计划3 第2期」在播（已暂停）、三枚窗口按钮可见。
- 音频：音量 0，绿色提示「静音（0）—— 夜间与设备测试期间保持此值」；音效「音乐」选中。
- 歌词：12 行演示时间轴（真实来源 QQ 无内嵌 LRC）；右卡显示设置完整可见。
- 屏幕/灯光/设置/日志：分类网格、6 效果、四组设置行、日志中英混排均正常；卡片右边缘在窗口内（U4 已修列宽溢出）。
- 首次用工作区内空数据目录跑 smoke 时是「设备离线 + 内置演示」，已用真实数据目录重拍；两套图都保留了过程，正式证据是后者。
- 2026-11-15 13:28：U4 三条遗留补修后重新构建 release，并重拍 overview/audio/logs 三页（日志错误行已红色）；其余四页沿用 07:5x 的 release 截图。

## 3 真机只读自检（音量保持 0）

新增 `--self-test-readonly`：扫描 → 连接 → 读状态 → 断开，跳过音量写读回（红线要求测试期间音量 0，
而写读回必须临时改到 7 才能证明一致）。实测：

```
$ target/release/halo.exe --self-test-readonly --data-dir target/f21-data
Tutools-Halo 0.1.0 自检
[通过] 字体：C:\WINDOWS\Fonts\msyh.ttc（族名 "Microsoft YaHei UI"，私有注册 true）
[通过] 扫描到 1 台候选
        花再 Halo 2026 款 · 37350A | pid=41312
[通过] 已连接：已连接 花再 Halo 2026 款 · 37350A
[通过] 固件版本 1.0.1
[通过] 音量 0 / 音效 Some(Music)
[通过] 灯光 array=32 效果=4 组数=7
[跳过] 音量写入（只读自检，音量保持当前值）
[完成] 断开连接，设备未收到写命令

只读自检全部通过
EXIT=0
```

## 4 播放器只读自检（QQ 音乐）

```
$ target/release/halo.exe --player-self-test --player qqmusic --data-dir target/f21-data
…
曲目：女鞋 (Live) — 黄子弘凡 (qqmusic)
[完成] 12 s 内共推进 0 行歌词
PQQ=0
```

`0 行歌词` 是 QQ 不提供内嵌歌词，不是读取失败；曲名/歌手/时间来自 GSMTC-AUMID（F15 证据）。

## 5 打包与安装器静态校验

```
$ scripts/check-packaging.ps1
packaging ok 0.1.0
PKG=0

$ scripts/check-installer.ps1 -RequireExe
source ok: ..\target\release\halo.exe
source ok: ..\crates\halo-app\assets\scene-preview-index-a160.json
source ok: ..\crates\halo-app\assets\distribution.json
source ok: ..\crates\halo-app\assets\icons\icon.ico
source ok: ..\crates\halo-app\assets\icons\icon-256.png
red line clear: update.xinshentu.top
red line clear: service-config
red line clear: api/v1/
red line clear: self_update
red line clear: install_reporting
installer check ok
ISS=0
```

## 6 红线扫描

```
grep -rn 'update.xinshentu.top|service-config'（排除 target/.git）
```
命中只在 docs/ 与 scripts/check-installer.ps1 的「检查清单/说明」文本里；代码与资产无。

## 7 未验证 / 环境限制

1. **安装器未真正编译**：本机无 Inno Setup（iscc），只能静态校验；编译与安装需桌面会话（B-ENV-4 建议项）。
2. **托盘/开机自启**在桌面会话的交互未复测；HKCU 写入在本执行沙箱被拒（B-ENV-2）。
3. **真实数据目录写设置**在本执行沙箱被拒（日志有「保存设置失败…os error 5」），`--data-dir` 写工作区内目录正常（B-ENV-3）。
4. **网易云原生内存读取**、QQ UIA 真机布局受跨进程限制（B-ENV-1）；酷狗/酷我/汽水只有 fixture。
5. **场景下发**未打真机（无真实资源包 + 红线）；只有守卫与单测。
6. 硬件类 ignored 用例（监听下发字节）需人在设备旁确认，未由本环境代跑。

## 8 结论

- 验收项：门禁全绿 ✔；七页三档 smoke ✔；真机只读自检 ✔（音量 0，未写设备）；打包/安装器静态校验 ✔；红线扫描 ✔。
- 不做项保持不做：无联网更新/上报/赞赏/关于/反馈；未实现 CM_17/三档亮度；未写入壁纸；未改 §1.4 行为契约。
