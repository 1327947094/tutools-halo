# F29 · 歌词下发延迟

日期：2026-11-15 21:10
关联：F26（暂停回时钟）、F27（音量/音效延迟）、用户反馈 m04064
状态：代码、现有单测回归、硬件探针完成（只写文字，未改音量）；QQ/网易云实际播放的界面端到端待用户复测。
提交：`c9d930d`（代码），本文随文档提交。

## 1 用户看到的现象

用户原话（m04064）：「歌词同步到音响有延迟，优化一下」。

实际听感是歌词比音乐晚约半拍到一拍，切行时尤其明显。此前每次文字更新要经过：

1. 播放器轮询 100 ms（`PLAYER_TICK_MS`）；
2. 歌词槽轮询 250 ms（`LYRIC_TICK_MS`）；
3. 每一帧写完后固定 `drain_for(120)` 排回显；
4. 一次文字更新 3–4 帧，逐帧排队。

仅第 3、4 项就接近 0.4–0.5 s，再叠加两次轮询，用户听到的延迟接近 1 s。

## 2 根因

### 2.1 逐帧排空回显

`crates/halo-device/src/manager.rs` 原来的 `write_frame`：

```rust
io.write_only(report, deadline)?;
io.drain_for(120);
```

发送原生文字要写「文字包 + 效果 + 对齐」3 帧，歌词 lane 要写「歌词包 + 开关 + 布局」3 帧；
滚动文字可能 4 帧。每帧都等 120 ms，合计 360–480 ms。

### 2.2 读闭包无视请求超时

真正的大头在 `crates/halo-app/src/device_worker.rs`：

```rust
move |_timeout: u32| {
    guard.read_report(READ_TIMEOUT_MS) // 恒为 1200 ms
}
```

`IoHandle::drain_for(120)` 本来传的是 `read_timeout_ms = 50`、`total_ms = 120`，
但闭包把单包超时写死成 1200 ms。IO 线程读到不存在的回显时会一直阻塞到 HID 读超时，
实测每次排空 **620–635 ms**，而不是 120 ms。

探针逐帧插桩（修复前）：

| 阶段 | 实测 |
|---|---|
| 第一批第 1 帧写入 | 1.4 ms |
| 同批第 2、3 帧 | ~1 ms |
| 同批 drain | 630.9 ms |
| 后续批第 1 帧 | 270–290 ms |
| 后续批 drain | 620–635 ms |
| 一次 native 文字更新 | 636.6 ms（首条）/ 908–918 ms（后续） |
| 一次 lyric lane 更新 | 900–918 ms |
| `restore_lyric_display` | 3357 ms |

单看「写」很快，慢在「排空回显」被读超时拖住；后续批第一帧的 270 ms 在修复读超时后
消失，时间上与上一批回显未排净造成的背压吻合（未单独隔离验证）。

## 3 修法

### 3.1 按批写帧，只排空一次

`DeviceManager::write_frames` 连续 `io.write_only`，最后统一 `drain_for(30)`：

- 原生文字：文字包 + 效果 +（静态时）对齐，一次排空；
- 歌词 lane：歌词包 + 开关 + 布局，一次排空；
- `restore_custom_text`：恢复文字的所有包，一次排空。

写失败也执行排空，避免半批回显污染下一次查询。

### 3.2 读闭包使用请求里的单包超时

`device_worker.rs` 与 `main.rs` 的自检读闭包都改为：

```rust
move |timeout: u32| reader.read_report(timeout.max(1))
```

这样 `drain_for(30)` 的读取切片才是真的 30 ms，排空不会再卡到 1200 ms。

### 3.3 歌词槽轮询 250 ms → 50 ms

HID 写已在独立 IO 线程，250 ms 只会让新行多等一拍。50 ms 保持 20 Hz，
同时把「行已经变了但还没发」的窗口压到 50 ms 以内。

### 3.4 为什么是 30 ms 排空

临时探针连续发 5 条原生文字、5 条歌词，再走 `restore_lyric_display` 的多次查询：

- 15 ms 窗口：恢复查询仍正确，单次 24–31 ms；
- 30 ms 窗口：恢复查询仍正确，单次 32–45 ms；
- 120 ms 窗口：恢复查询正确，但单次 52–64 ms。

30 ms 留出 USB 调度余量，又不把延迟重新拉高。探针在提交前已删除，避免临时文件入库。

## 4 修复后实测

同一台 花再 Halo 2026 款 · 37350A，只写文字、不写音量（现场音量 9，未改动）：

| 操作 | 修复前 | 修复后（30 ms 排空） |
|---|---|---|
| native 第 1 条 | 636.6 ms | 38.1 ms |
| native 第 2 条 | 908–918 ms | 47.8 ms |
| native 第 3 条 | 908–918 ms | 40.5 ms |
| lyric lane 第 1 条 | 900–918 ms | 40.6 ms |
| lyric lane 第 2 条 | 900–918 ms | 40.8 ms |
| lyric lane 第 3 条 | 900–918 ms | 37.2 ms |
| `restore_lyric_display` | 3357 ms | 165.4 ms |

写帧本身仍是每帧约 1 ms；30 ms 里大部分是排空回显的固定窗口。

端到端预期：发送 ~40 ms + 歌词槽 50 ms + 播放器轮询 100 ms ≈ **0.15–0.25 s**。
这是按各段上限估算，不是对 UI 播放链路的插桩值。

## 5 验证

- `cargo test -p halo-device -p halo-app --offline`：通过（halo-app 74、halo-device 17/7/19 等）；
- `cargo test --workspace --offline`：**454 passed / 16 ignored**；
- `cargo clippy --workspace --all-targets --offline -- -D warnings`：干净；
- `target/debug/halo.exe --lyric-self-test --data-dir target/qa-f29`：
  已连接 花再 Halo 2026 款 · 37350A，连续下发 3 行并「已还原设备文字」，全部通过；
- `target/release/halo.exe --lyric-self-test --data-dir target/qa-f29-release`：release 7,300,608 bytes，
  同样连续下发 3 行并「已还原设备文字」，全部通过；assets 已复制到 `target/release/assets/`；
- 硬件探针只写文字状态，未写音量、未播放音频；结束后设备回到时钟/原场景。

## 6 未验证与风险

1. **QQ/网易云实际播放的界面端到端未复测**：本环境 QQ 主窗口隐藏、播放器自检报未找到，
   无法在 UI 里点播放/暂停观察灯带切行。需要用户用新 release 播放一首带歌词的歌确认。
2. **物理屏幕内容无法程序化读取**：本文的毫秒数是发送侧与回读查询的实测，
   不是摄像头对屏幕的测量；「屏幕是否按预期显示每一行」仍以人眼为准。
3. **30 ms 是经验窗口**：极端 USB 拥塞下回显可能晚于 30 ms，届时下一次查询可能读到旧回显。
   若用户遇到偶发「查询结果不对」，先把窗口调回 60–120 ms 复核，不要直接怀疑协议层。
4. **音量红线**：现场音量为 9（用户已调离 0），本轮没有写音量；若后续要重跑播放测试，
   仍应先把音量置 0 并保持。

## 7 改动文件

| 文件 | 改动 |
|---|---|
| `crates/halo-device/src/manager.rs` | 新增 `write_frames`；原生文字/歌词/恢复文字改为按批写 + 30 ms 排空 |
| `crates/halo-app/src/device_worker.rs` | 读闭包按请求超时读；`LYRIC_TICK_MS` 250 → 50；相关注释同步 |
| `crates/halo-app/src/main.rs` | 诊断自检的读闭包同样按请求超时读 |
