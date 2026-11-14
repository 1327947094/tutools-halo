# F18 — 汽水音乐适配器

- 状态：**fixture 单测通过，真机未验证**（本机未安装汽水音乐）
- 影响范围：`crates/halo-players/src/soda.rs`（新增，946 行）、`support.rs`、`lib.rs`、`registry.rs`
- 对照原版：`src_py/players__soda.py`、`src_py/players__soda_cache.py`、`reports/spec_players.md` §9 / §11、`src_py/controller.py:24-31`

## 1. 方案

1. **播放快照**：`SodaMusic.exe` / `sodamusic.exe` 存在时读 GSMTC；
   否则 Unavailable（不启动进程）。0.75 s 轮询（spec §11）。
   播放中若 GSMTC 的 position 两次采样没变，用
   `position + (now - 上次观测) * rate` 外推（原版 `_live_timeline_position_ms` 的思路）。
2. **歌词缓存（只到解码层）**：`%APPDATA%/SodaMusic/LunaCacheV2/entries.db`
   是 LMDB。实现两段：
   - **LMDB 元数据**：`page_size` u32le@48（1024..=65536 且 2 的幂），
     校验 0/1 两页的 page_no@0、flags u16@18=8、magic u32@24=`0xBEEFC0DE`、
     version u32@28=2、page_size@48；取 transaction u64@152 最大的一页，
     读 entries@128 / root@136 / last_page@144；
     `metadata_digest = sha256(data[:192] ++ data[ps:ps+192])`。
   - **msgpackr 解码**：完整标签表（含 map/array/str/bin/ext/f32/f64/整数）、
     扩展记录定义（ext 114）与引用、两字节记录号、`two_byte_records` 集合、
     `remaining_values=100000`、`depth≤64`、map 键必须唯一字符串、
     `ext 0 长度 1 → None`、其它 ext 透传；尾部多余字节报错。
   - **歌词记录提取**：只认 `info.mediaDetail.{playable,response}`；
     `track.id == info.trackId == playable.id`（playable 内嵌 track 也要一致），
     取 `track.name/artists` 与 `lyric.content`。
3. **歌词候选**：`[start,len]` 增强行（删 `<a,b>` 标签）优先；
   否则标准 LRC；两者都要求至少两行。

**注意**：歌词缓存还没有接进播放快照（见 §5），`lrc_text` 目前恒为空。

## 2. 改动

| 文件 | 内容 |
|---|---|
| `soda.rs` | 新增：`lmdb` 元数据解析、`msgpack` 解码器、`lyric_record`、`extrapolate`、`enhanced_to_lrc`、`SodaPlayer` |
| `Cargo.toml` | 依赖 `sha2`（digest，Cargo.lock 已有） |
| `registry.rs` | 注册 `soda` → `SodaPlayer` |

## 3. 测试（9 条，1 条真机 `#[ignore]`）

| 测试 | 覆盖 |
|---|---|
| `lmdb_meta_picks_the_newest_transaction` | 合成两页，选 transaction 大的，字段与 digest 长度 |
| `lmdb_meta_rejects_bad_pages` | 两页 magic 都坏 → no valid LMDB metadata；page_size 非法；过短 |
| `msgpack_decodes_nested_maps_and_arrays` | `{a:1,b:[1,2,3]}` |
| `msgpack_supports_record_extensions` | fixext2 + kind 114 定义 `[a,b]` 后读两条值 |
| `msgpack_reports_errors` | 截断、重复字段、尾部多余字节 |
| `lyric_record_requires_consistent_ids` | 三处 id 一致才算命中；trackId 改成 43 后拒绝 |
| `timeline_extrapolation_only_advances_while_playing` | 播放/暂停/rate=0/负位置 |
| `enhanced_lyrics_win_over_plain_text` | 增强行优先、单行不合格、纯文本兜底 |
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
soda round 0: status=Unavailable title="" artist="" position=0ms error=Some("未找到汽水音乐，请先打开汽水音乐")
soda round 1: status=Unavailable title="" artist="" position=0ms error=Some("未找到汽水音乐，请先打开汽水音乐")
soda round 2: status=Unavailable title="" artist="" position=0ms error=Some("未找到汽水音乐，请先打开汽水音乐")
test soda::tests::real_machine_reads_current_track ... ok
```

结论：**fixture 单测通过，真机未验证**（本机未安装汽水音乐；
entries.db 的真实页布局与 msgpackr 记录未对照）。

## 5. 遗留

1. **歌词缓存未接入播放快照**：LMDB 的 B 树遍历（root/leaf 页、node 偏移、
   overflow 页）没有实现，`lrc_text` 恒为空。已实现并可测的是
   元数据校验、msgpackr 解码与记录提取；接 B 树遍历需要再补一个里程碑。
2. 未验证汽水的 GSMTC 会话归属：原版按 `source_app_user_model_id` 等于
   `汽水音乐` 过滤，本项目没有读该字段，汽水在跑但没开播时会借用别的会话。
3. `identity_key` 目前是「去空白 + 小写」，未做 NFKC；全角/兼容字符可能匹配不上。
4. 真机未验证：进程名（大小写两种都试了）、LMDB 页大小、歌词记录字段路径。
