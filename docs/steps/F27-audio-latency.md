# F27 — 音量/音效写入延迟

- 状态：**代码、单测、真机写入耗时探针完成**；界面端到端待用户复测
- 提交：`b3db195`
- 影响范围：`crates/halo-app/src/device_worker.rs`、`crates/halo-app/src/main.rs`
- 来源：用户 2026-11-15 实测反馈「设置音量和音效模式延迟过高，需要等几十秒才生效」

## 1 根因

界面上每次拖音量滑块、点音效模式，都会投递一条 `DeviceCommand`，工作线程逐条执行
原来的 **写 + 回读确认**：

1. `set_volume_confirmed` / `set_sound_mode_confirmed` 先写一帧，`write_frame` 里
   还要 `drain_for(120)` 排掉设备回显；
2. 紧接着 `query_audio_state()` 读音量、再读音效，两条 `request_matching` 串行等应答；
3. 设备固件是异步应用音量的，写完立刻回读经常拿到旧值（旧版日志里就有
   「音量设置未生效：请求 1，设备返回 5」），既慢又容易报错。

拖滑块时界面每帧都可能投递新值，命令在无界队列里越积越多，每条又要等一次完整
「写 + 排空 + 两次读」，于是最后看到的效果要几十秒。真机探针（只写当前音效模式，
不改用户音量）：

| 操作 | 实测 |
|---|---|
| `set_sound_mode(Movie)`（当前值） | **633 ms** |
| 随后 `query_audio_state()` | **275 ms** |
| 300 ms 后读回 | volume=9，mode=Movie（未改变） |

单条写就要 0.6 s，16 档滑块逐条排队正好是「十几到几十秒」的量级。

## 2 修法

### 2.1 界面路径改乐观写入

`DevicePool::handle`：

- `SetVolume`：只调 `manager.set_volume(level)`，成功后立即把
  `snapshot.volume` 设为请求值；不再回读；
- `SetSoundMode`：只调 `manager.set_sound_mode(mode)`，成功后立即更新
  `snapshot.sound_mode`；
- 写失败仍然照常报错（`last_error` + Toast），不会假装成功；
- 下一次 `RefreshState` / 重连再用 `query_audio_state` 与设备对齐。

保留 `DeviceCommand::SetVolumeAndConfirm` 仅给 `--self-test` 用：自检要证明设备真的
接受了写入，慢没关系；界面路径绝不走它。

### 2.2 工作线程合并连续音量命令

`worker_loop` 收到 `SetVolume` 后，用 `coalesce_volume` 把队列里连续的
`SetVolume` 全部取出，只保留最后一个值再执行。遇到第一条非音量命令就停下，
放进 `pending: VecDeque`，下一轮先执行它，保证不越序、不丢命令。

这样拖 16 档只写最终值，中间值直接丢弃；单次写入仍是 0.6 s 左右，但不会再乘上
命令条数。

### 2.3 为什么不在 UI 层防抖

UI 防抖只能减少投递次数，遇到「快速拖到底再拖回」仍可能留下中间命令；工作线程的
latest-wins 是最终防线，和歌词槽的设计一致。两层都不需要新增线程或定时器。

## 3 测试

| 测试 | 覆盖 |
|---|---|
| `device_worker::tests::coalesce_volume_keeps_only_the_last_value` | 连续 4/5/6/16 只保留 16 |
| `device_worker::tests::coalesce_volume_stops_at_first_non_volume_command` | 非音量命令不丢、不越序；其后的音量留到下一轮 |

门禁（2026-11-15 18:54）：

- `cargo test --workspace --offline`：**453 passed / 16 ignored / 0 failed**；
- `cargo clippy --workspace --all-targets --offline -- -D warnings`：干净。

真机探针只写当前音效模式，没有改音量；探针文件跑完已删除，未入库。

## 4 界面验证状态

**未做界面端到端复测**。需要用户用新 release 验：

1. 拖音量滑块：数字应在约 1 s 内跟手，松手后不再继续跳；
2. 连续快速从 0 拖到 16：设备最终停在 16，中间值不补发；
3. 点音效模式：约 1 s 内切换，页面选中态与设备一致；
4. 断开重连后读一次状态，确认与写入值一致。

现场音量是 9（用户已调离 0），探针没有把它改回 0；夜间设备测试前请仍按红线置 0。

## 5 遗留

- 单条写入 ~0.6 s 是设备/驱动侧的 HID 往返成本，本次没有改 `drain_for(120)` 与
  查询超时；如果用户觉得单击音效仍慢，下一步可把音效也做成「写后延迟一次刷新」，
  而不是同步确认。
- `SetVolumeAndConfirm` 只在自检使用；若后续加硬件验收，可复用它。
- 断线时的音量命令仍会报「设备未连接」，不会静默成功。
