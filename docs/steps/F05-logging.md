# F05 — 日志贯通（facade → 文件 + UI 环）

- 状态：完成（`--self-test` 一行不落：启动 / 自动连接 / 已连接 / 音量设置 / 断开 全在 `<data_dir>/logs/halo.log`；file+ring+facade 单测全绿）。
- 影响范围：
  - `crates/halo-services/src/logging.rs`：新增 `HaloLogger` + `install` / `installed`（滚动文件与 2000 行环沿用既有 `RollingFile` / `LogRing`，未改语义）
  - `crates/halo-app/src/main.rs`：在创建 controller/线程**之前**安装 facade；失败回退手写 append
  - `crates/halo-app/src/controller.rs`：`log_line` 保留（语义化日志仍走它，最终都进同一个文件与环）
- 对照：`docs/RUN_PLAN.md` F05 验收口径；原版 `logging.py` 的滚动 + UI 日志页
- 契约：日志文件固定 `<data_dir>/logs/halo.log`，2 MB × 3 轮转；多实例并发 append 不得写坏

## 1. 结构

```rust
// halo-services/src/logging.rs（既有，未改）
pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_BACKUPS: usize = 3;
pub const UI_RING_LINES: usize = 2000;
pub struct LogRing { /* push / snapshot / clear */ }
pub struct RollingFile { /* new(path, ring) / append(&str) / list_files(dir) */ }

// 本轮新增
pub struct HaloLogger { file: RollingFile, level: LevelFilter }
impl HaloLogger {
    pub fn new(path: PathBuf, ring: Arc<LogRing>, level: LevelFilter) -> Self;
    pub fn write(&self, level: log::Level, args: std::fmt::Arguments<'_>) -> std::io::Result<()>;
}
impl log::Log for HaloLogger { /* enabled 比 level；log 忽略写失败 */ }

pub fn install(path: PathBuf, ring: Arc<LogRing>, level: LevelFilter) -> bool; // 进程内只成功一次
pub fn installed() -> bool;
```

- 行格式沿用既有的 `[info] ... / [warn] ... / [error] ...`（不带时间戳），所以 UI 日志页、`grep` 验收、controller 手写的行三者格式一致；不为了时间戳引日期库。
- `RollingFile::append` 每次重新 `OpenOptions::create(true).append(true).open`，没有长期持有的句柄 —— 两个实例同时写也只会整行交错，不会互相截断。
- 轮转：当前文件超 2 MB 时 `halo.log → halo.log.1 → halo.log.2 → halo.log.3`（最多 3 份备份）。
- `main` 里安装顺序：解析 CLI → 建 `LogRing` → 解析 `data_dir` → `install(log_path, ring, Info)` → **然后才**打第一行「启动」；这样 `--diagnose`/`--self-test`/GUI 的首行都不会丢。
- 安装失败（已经装过/被别的 logger 占用）时回退 `rolling.append("[info] Tutools-Halo 启动")`，仍然落盘。

## 2. 本轮补的日志点

`--self-test` 路径（`run_self_test`）：

| 行 | 内容 |
|---|---|
| 启动 | `[info] Tutools-Halo 0.1.0 启动`（main 打） |
| 自动连接 | `[info] 自动连接：扫描到 N 台候选，连接 <label>`；无设备时「自动连接：5 s 内没扫到候选（跳过）」 |
| 已连接 | `[info] 已连接：<detail>` |
| 音量设置 | `[info] 音量设置：{original} -> {target}（回读一致，随后回滚原值）`；失败也记一行 |
| 断开 | `[info] 断开：自检结束，设备已回到未连接（退出只断开，不 toggle）` |

GUI 侧：托盘（F03）的「关闭到托盘」「启动最小化」「退出：eframe 窗口已关闭」、字体（F04）的「字体：来源=...」都走同一 facade。

## 3. 证据

```bash
rm -rf .tmp-infra
./target/debug/halo.exe --self-test --data-dir "$PWD/.tmp-infra"
grep -E '启动|自动连接|已连接|音量设置|断开' .tmp-infra/logs/halo.log
```

```text
[info] Tutools-Halo 0.1.0 启动
[info] 自动连接：扫描到 1 台候选，连接 花再 Halo 2026 款 · 37350A
[info] 已连接：已连接 花再 Halo 2026 款 · 37350A
[info] 音量设置：0 -> 7（回读一致，随后回滚原值）
[info] 断开：自检结束，设备已回到未连接（退出只断开，不 toggle）
```

同一文件完整内容（含字体行，证明不是只补了五行）：

```text
[info] Tutools-Halo 0.1.0 启动
[info] 字体：未配置可用的自定义字体，使用主题默认
[info] 自动连接：扫描到 1 台候选，连接 花再 Halo 2026 款 · 37350A
[info] 已连接：已连接 花再 Halo 2026 款 · 37350A
[info] 音量设置：0 -> 7（回读一致，随后回滚原值）
[info] 断开：自检结束，设备已回到未连接（退出只断开，不 toggle）
```

单测（`cargo test -p halo-services --offline`，16 条全绿）里新增：

- `facade_writes_the_same_line_to_file_and_ring`：同一行同时进文件与环，文本逐字相等。
- `facade_filters_below_the_configured_level`：`Level::Debug` 行在 `Info` 级别下既不进文件也不进环。

## 4. 环境说明（不是产品缺陷）

- `logger_tests` 的临时目录放在工作区的 `target/test-logs/`，**不用 `std::env::temp_dir()`**：本机会话沙箱只允许被测进程写工作区，写 `%TEMP%` 会拿到 `PermissionDenied (code 5)`，测试会假红。
- 生产路径 `<data_dir>/logs/halo.log`（默认 `%LOCALAPPDATA%\\Tutools-Halo\\logs\\halo.log`）由安装后的正常桌面进程写，不受上述沙箱限制；本轮用工作区 `--data-dir` 取证是因为取证进程本身在沙箱里。
- 多实例 append 的安全性结论是设计层面的（每次重新打开句柄 + 单行写入），本轮没有做两实例洪峰压测。

## 5. 未接 / 风险

- UI 日志页仍由既有 `pages/logs.rs` 负责（本轮分工不改页面）；`LogRing` 的 2000 行容量与 `snapshot()` 没变，页面只是多了一批通过 facade 进来的行。
- 没有做日志脱敏（设备序列号会出现在「已连接」行里，例如 `2D99:A160:serial:...`）；与原版行为一致，若 lead 认为敏感需另开一项。
- 文件滚动只有单测级别覆盖（2 MB 阈值），没有真机跑满轮转做证据。
