# F12 — 屏幕页场景下发接线（CM_ED03）

- 状态：完成（`cargo test -p halo-app --offline` 65 passed；`cargo clippy -p halo-app --all-targets -- -D warnings` 零告警；`cargo test -p halo-device --offline` 未受影响。真机下发未执行、GUI 未目视，见 §7）
- 影响范围：
  - `crates/halo-app/src/device_worker.rs`：`DeviceCommand::ApplyScene` + 处理分支 + `DeviceSnapshot::last_scene` + 1 条单测
  - `crates/halo-app/src/controller.rs`：`apply_scene` / `scene_apply_eligibility` + 3 个纯函数 + 7 条单测
  - `crates/halo-app/src/ui/pages/screen.rs`：场景卡底部下发条（替换「下发功能在 F12 接入」）+ 行内二次确认
  - 新建本文档
- 对照：`crates/halo-device/src/manager.rs:690`（`apply_scene_resource`）、`crates/halo-device/src/scene.rs`、
  `crates/halo-device/tests/m3_screen_and_text.rs`、`reports/spec_device_assets.md`（§5 场景资源、§MAX_SCENE_DATA_BYTES）
- 不做：真机下发（红线：没有真实场景资源，见 §7）、sha256 校验、payload 头校验、其他页面 / settings / lyrics / main / Cargo.toml

## 1. 数据流

    screen.rs 底部下发条（scene_apply_bar）
      └─ 点「下发到设备」→ 行内二次确认（egui memory: "halo-scene-apply-confirm" = file_name）
         └─ 点「确认写入」
            ├─ controller.apply_scene(category, scene, <资源目录>/<file_name>)
            │    ├─ scene_apply_blocker(connected, product_id, true, Some(scene))
            │    │     └─ 未连接 / 型号 ≠ 41312 / scene == 255 → Err(中文整句)
            │    ├─ read_scene_payload(path, scene)
            │    │     ├─ fs::read 失败 → Err("读取场景资源失败（<path>）：<os 错误>")
            │    │     └─ 1 B ..= 8 MiB 之外 → Err
            │    ├─ log_line("[info] 场景下发：分类 6 · 场景 57 · N 字节 · <path>")
            │    └─ device.send(DeviceCommand::ApplyScene { category, scene, payload })
            │         └─ device_worker 工作线程（全进程唯一持有 DeviceManager 的线程）
            │              └─ manager.apply_scene_resource(model::PIXELBAR_PRO, &payload)
            │                   ├─ ensure_scene_supported()   仅 41312；A106 → UnsupportedModel 且不发帧
            │                   ├─ build_scene_reports(...)   资源型号一致 + payload 合法
            │                   └─ 逐帧 write_frame(Deadline::SCENE)（单包 5 s / 整段 90 s）
            │              ├─ 成功：last_error = None、last_scene = "分类 06 · 场景 57 · N 字节"、log::info
            │              └─ 失败：log::warn + Err(Display 文案) → worker_loop 写 last_error / Toast，不重试
            └─ 成功 / 失败都 controller.set_status(...)，并清确认态 + request_repaint

要点：GUI 线程不碰 `DeviceManager`（风险 R4）；controller 只做守卫与读盘，真正的 HID 写在设备线程。
下发是一次性的命令投递，没有队列、没有重试。

## 2. 守卫表

controller 侧（`scene_apply_blocker` / `read_scene_payload`，`crates/halo-app/src/controller.rs:701` 起）：

| # | 条件 | 返回 | 文案 |
| --- | --- | --- | --- |
| 1 | 设备未连接 | Err | 设备未连接 |
| 2 | `product_id != 41312`（含 None） | Err | 当前设备不是 Halo PixelBar Pro（41312），不能下发场景 |
| 3 | `scene == 255` | Err | 场景号 255 是协议保留值，不能下发 |
| 4 | `fs::read` 失败 | Err | 读取场景资源失败（<path>）：<os 错误> |
| 5 | payload 为空（0 字节） | Err | 场景资源文件是空的（0 字节），不能下发 |
| 6 | payload > 8 MiB | Err | 场景资源 <n> 字节，超过 8 MiB 上限，不能下发 |
| 7 | 以上都不成立 | 投递 `ApplyScene` | — |

UI 的 `scene_apply_eligibility(has_file, scene)` 用同一套纯函数，只是把「文件在不在」换成
`SceneLibrary::has_file` 的结果，顺序即按钮禁用原因的优先级：
未连接 → 型号不符 → 尚未选择 → 保留号 → 缺本地文件。

设备侧第二道闸（不改 halo-device，直接引用）：`ensure_scene_supported`（只有 41312）、
`ensure_resource_model`（资源型号必须等于设备型号）、`build_wallpaper_reports`（payload 帧构造）。
`m3_screen_and_text.rs:93` 断言 A106 被拒且**一帧都不写**，`:111` 断言 Pro 走 CM_ED03 壁纸帧序列。

## 3. UI 交互（`screen.rs` 场景卡底部）

> **F32 变更（2026-11-17 16:30）**：卡底那条下发条已经删掉，「下发到设备」搬到卡顶说明行、
> 和「读取本机 TempoHub 预览」「清除预览缓存」同一排；二次确认变成按钮就地变红「确认写入」+
> 旁边一颗「取消」，不再另起一行。网格也只列有本地资源文件的场景。下面第 1～5 条描述的是
> F12 当时的样子，保留作历史记录。

原「已选择 189 个中的第 k 个 · 下发功能在 F12 接入」整段替换为下发条：

1. 信息行：`分类 06 · 场景 57`（mono 12.5）+ 文件名（去扩展名、最多 12 字符，hover 看完整 `file_name`）
   + 状态字「本地资源已就位」（绿）/「缺本地文件」（红）；没选中时一行 muted「尚未选择场景」。
2. 右侧按钮：`primary`「下发到设备」。可下发时可点；不可下发时 **disabled（不是隐藏）**，
   下面一行 muted「不能下发：<原因>」——用户能看到这条路存在、但走不通。
3. 点击后不立即写设备，先进入行内二次确认：
   `确认把这份场景写入设备！` + `[确认写入]`（danger）+ `[取消]`（ghost）。
4. 确认才调 `controller.apply_scene`：成功 `set_status("已下发场景 06/57：<名>")`，
   失败 `set_status(<Err 文案>)`；两种情况都清确认态并 `request_repaint`。
5. 确认态只存在 egui memory（`halo-scene-apply-confirm`，值 = 待确认的 `file_name`，空串 = 无）。
   换选别的卡片时旧值不再匹配当前 `file_name`，确认行自动消失；切页即丢、不写 settings、
   不给 controller 加字段。

新增 memory 键：

| 键 | 内容 | 生命周期 |
| --- | --- | --- |
| `halo-scene-apply-confirm` | 待确认的 `file_name`（空串 = 没有确认态） | 本页会话；换选 / 确认 / 取消都会改它 |

## 4. 为什么没有「槽位」检查

协议层没有槽位概念，本步也不发明：

- `reports/spec_device_assets.md` 全文没有 slot / 槽位 / 插槽；场景资源以
  `scene-resources/<pid>/<sha256 前缀>/<category>/<scene>-<resource_id>.bin` 的**文件**形态存在，
  下发是「整数份 .bin 字节 → CM_ED03 分包」，设备不保管多份场景，也就没有「已存 N/共 8 格」。
- `crates/halo-device/src/scene.rs` 同样只有资源型号、保留号、长度三条规则。

于是用三条等价约束代替槽位检查：

1. `scene == 255` 保留位（有效 0..=254，`scene.rs:47` 同一条规则）；
2. payload 1 B ..= 8 MiB（`MAX_SCENE_DATA_BYTES = 8388608`，`scene.rs:43`）；
3. 型号守卫（controller 一次 + `halo-device` 一次）。

「设备已存几份」这类状态协议不返回，写进 UI 就是编的，所以不做。

## 5. 单测（新增 8 条）

`controller.rs`（7 条，全部走纯函数，不需要造 `HaloController`）：

| 测试 | 覆盖 |
| --- | --- |
| `scene_apply_rejects_a_disconnected_device` | 未连接 → 「设备未连接」 |
| `scene_apply_rejects_a106` | 41222 → 型号文案；未连接优先于型号 |
| `scene_apply_rejects_the_reserved_scene_id` | 255 在 blocker 与 `validate_scene_payload` 两处都被拦 |
| `scene_apply_rejects_a_missing_file_or_selection` | 缺本地文件 / 未选择 |
| `scene_payload_must_be_between_one_byte_and_eight_mib` | 0 B 与 8 MiB+1 拒绝；1 B 与恰好 8 MiB 放行 |
| `a_valid_scene_passes_eligibility` | 合法场景（0 / 254，Pro 已连接）→ Ok |
| `reading_a_missing_scene_file_reports_chinese_text` | `fs::read` 失败的中文整句（只读，不写盘） |

`device_worker.rs`（1 条）：

| 测试 | 覆盖 |
| --- | --- |
| `scene_applied_text_keeps_category_scene_and_bytes` | 成功快照文案 = 分类/场景补零到两位 + 字节数 |

不重复测 CM_ED03 帧：帧顺序、A106 拒发已在 `crates/halo-device/tests/m3_screen_and_text.rs`
（`a106_scene_is_rejected_without_sending_any_frame`、`pro_scene_uses_wallpaper_protocol`）覆盖。
`DeviceCommand::ApplyScene` 的处理分支需要真实 `DeviceManager`，没有硬件单测（见 §7）。

## 6. 证据

2026-11-15，离线，工作树只含本步改动：

    $ cargo test -p halo-app --offline
    test result: ok. 65 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.95s
    # 改动前基线 57 passed，本步新增 8 条

    $ cargo clippy -p halo-app --all-targets --offline -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.80s
    # 无 warning，退出码 0

    $ cargo test -p halo-device --offline
    test result: ok. 41 passed; 0 failed; ...   （lib）
    test result: ok. 7 passed; ...              （m2_connection）
    test result: ok. 11 passed; ...             （m3_screen_and_text）
    test result: ok. 17 passed; ...             （replay_and_channels）
    test result: ok. 7 passed; ...              （其他集成测试）
    test result: ok. 19 passed; ...             （其他集成测试）
    # hardware_acceptance 7 ignored（无真机策略），doc-tests 0；0 failed

## 7. 未验证 / 后续

- **真机下发未执行**（红线）：本机没有真实场景资源包，也没有可写的真机；本步只做编译、单测与静态路径
  （controller → 命令队列 → worker 分支 → `apply_scene_resource`）。`ApplyScene` 的处理分支因此没有被单测直接覆盖。
- **GUI 未目视**：下发条在 1100 / 1280 / 1440 三档没有截图。信息行是「分类/场景 + 12 字符文件名 + 状态字」
  ≈ 260 px，右侧按钮 ≈ 110 px，卡片内容宽 740 / 980 / 1140，按算术不溢出，但 disabled 态与确认行的实际观感未确认。
- **资源内容未校验**：没有把本地文件 sha256 与索引的 `sha256` / `resource_sha256` 比对；
  `halo-device` 的 `SavedScene` 从 `payload[0]` / `payload[1]` 取分类与场景，本步也没有校验这两个字节是否等于索引里的
  `(category, scene)`。资源包到手后应在下发前补这两条。
- **下发过程没有反馈**：`Deadline::SCENE` 是 90 s 级，确认写入之后 UI 只有状态栏「已下发…」（命令已投递，
  不代表帧已写完），没有进度、没有取消。真正失败会经 worker 的 `last_error` / toast 回来。
- **重复下发不去重**：同一份场景确认一次发一次；这是「只有用户明确动作才写设备」的取舍，没有缓存命中判断。
