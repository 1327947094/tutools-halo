# F16 — 酷我音乐适配器

- 状态：**fixture 单测通过，真机未验证**（本机未安装酷我音乐）
- 影响范围：`crates/halo-players/src/kuwo.rs`（新增，553 行）、`win32.rs`、`support.rs`、`lib.rs`、`registry.rs`
- 对照原版：`src_py/players__kuwo.py`（341 行）、`reports/spec_players.md` §10 / §11、`src_py/controller.py:24-31`

## 1. 方案

1. **只读数据**：打开命名共享内存 `kwplayobject.section`（`FILE_MAP_READ`），
   每次读 1896 字节，**连读两次**。两次的 `76..1612`（artist/title/album）
   或 `1624..1628`（duration）不一致 → 判「酷我正在切换歌曲」，丢弃本次样本。
2. **布局校验**（六项，任一失败即报「共享信息格式不兼容」）：
   `rate` f32@0（有限且 0.1..=8）、`volume` u32@4（≤ 100）、
   `duration` u32@1624 / `position` u32@1892（≤ 86400000；
   duration≠0 时 position ≤ duration+5000）、`native_status`@1888（≤ 5）。
   文本字段 512 字节，必须含 NUL，截到首个 NUL 后按
   `utf-16 BOM → utf-8-sig → gb18030` 解码；空串视为无效。
   标题为空 → `请先在酷我音乐中播放一首歌曲`。
3. **状态**：3=Playing、4=Paused、其它 Stopped；position 在 duration≠0 时
   `min(position, duration)`；轮询 0.2 s（spec §11）。
4. **控制**（唯一非只读的一处，仅在用户点按钮时）：
   - 窗口必须是 `kwmusicmaindlg` 且 PID 属于酷我，且**恰好一个**；
   - `pause` 用 `WM_COPYDATA`（dwData=1150，
     `kuwo://openapi/playcontrol?cmd=pause` 的 UTF-16LE 载荷）；
   - 其它（continue/next/previous）用 `WM_HOTKEY`，命令表
     `(hotkey_id, vk)`：暂停/继续 `(50171,179)`、下一首 `(50173,176)`、
     上一首 `(50174,177)`；
   - 当前不是 Playing 时 `pause` 直接返回 `true`、不发消息（原版语义）。
   所有消息都用 `SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT`、250 ms 超时，不阻塞。

## 2. 改动

| 文件 | 内容 |
|---|---|
| `kuwo.rs` | 新增：`section` 解析（1896 布局 + 双读）、`KuwoPlayer`、窗口定位、热键/COPYDATA 控制 |
| `win32.rs` | 新增：`named_shared_bytes`、`send_hotkey`、`send_copy_data`、`top_level_windows`、`decode_gb18030` |
| `support.rs` | 复用 `decode_text`（utf-16 → utf-8 → gb18030） |
| `registry.rs` | 注册 `kuwo` → `KuwoPlayer` |

## 3. 测试（8 条，1 条真机 `#[ignore]`）

| 测试 | 覆盖 |
|---|---|
| `parses_a_complete_record` | 合成 1896 字节记录，四个字段与两个 u32 全部命中 |
| `status_codes_map_to_three_states` | 3/4/5 等映射 |
| `rejects_layouts_from_unknown_versions` | rate/volume/position/status/title 六类非法输入逐条拒绝并给中文文案 |
| `position_is_clamped_to_duration` | position > duration 时夹到 duration |
| `double_read_mismatch_means_switching_tracks` | 两次读到的文本区不同 → Switching |
| `snapshot_carries_track_and_clock` | snapshot 的 player_id / track.key / position / duration |
| `gb18030_text_fields_are_decoded` `#[cfg(windows)]` | 「某人」的 GB18030 字节 `C4 B3 C8 CB` 解出 |
| `real_machine_reads_current_track` `#[ignore]` | 本机轮询 3 次并打印（**本机未安装，未验证**） |

## 4. 验收证据

```
$ cargo test -p halo-players --offline
test result: ok. 76 passed; 0 failed; 5 ignored; 0 measured; 0 filtered out

$ cargo clippy -p halo-players --all-targets --offline -- -D warnings
Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.85s
（0 warning / 0 error）
```

真机（`-- --ignored --nocapture`）：

```
kuwo round 0: status=Unavailable title="" artist="" position=0ms duration=0ms error=Some("未找到酷我音乐，请先打开酷我音乐并播放歌曲")
kuwo round 1: status=Unavailable title="" artist="" position=0ms duration=0ms error=Some("未找到酷我音乐，请先打开酷我音乐并播放歌曲")
kuwo round 2: status=Unavailable title="" artist="" position=0ms duration=0ms error=Some("未找到酷我音乐，请先打开酷我音乐并播放歌曲")
test kuwo::tests::real_machine_reads_current_track ... ok
```

结论：**fixture 单测通过，真机未验证**（本机未安装酷我音乐，共享内存布局与
`WM_COPYDATA` / `WM_HOTKEY` 控制均未与真机对照）。

## 5. 遗留

1. 真机未验证：1896 字节布局、双读窗口、`kwmusicmaindlg` 窗口数量、
   热键号都可能随版本变化；任一项不满足会返回中文错误，不会崩溃。
2. 原版控制表把 `pause`/`continue` 共用同一组热键号，本实现按原样保留；
   若实测「继续」无效，需要改成 `WM_COPYDATA` 的 `cmd=play`。
3. 未实现原版的 `seek`（原版也没有覆写），`seek()` 返回 false。
4. 文本解码顺序里 utf-16 只在有 BOM 时生效，无 BOM 的 UTF-16 会落到 GB18030
   并产生乱码（原版同样按 `utf-16` BOM 判断）。
