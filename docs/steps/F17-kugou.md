# F17 — 酷狗音乐适配器

- 状态：**fixture 单测通过，真机未验证**（本机未安装酷狗音乐）
- 影响范围：`crates/halo-players/src/kugou.rs`（新增，635 行）、`support.rs`、`lib.rs`、`registry.rs`
- 对照原版：`src_py/players__kugou.py`（778 行）、`src_py/players__kugou_timeline.py`、`src_py/players__kugou_uia_guard.py`、`reports/spec_players.md` §7 / §11、`src_py/controller.py:24-31`

## 1. 方案

播放信息走 GSMTC（原版 6 s UIA 抓词 + 0.35 s 媒体刷新，本轮不复制 UIA），
歌词走本地 KRC 文件——这是酷狗相对其它播放器最有价值、也最独立的部分：

1. **KRC 解密**：魔数 `krc1`，16 字节密钥逐字节异或，zlib 解压，UTF-8；
   行格式 `[start,dur]text`，删 `<a,b,c>` 逐字标签，输出 `[mm:ss.mmm]text`。
   非 KRC 文件按普通文本处理（`utf-8-sig → gb18030`）。
2. **歌词定位**：候选目录依次为 `KuGou.ini` 的 `LyricPath=`、
   `%APPDATA%/KuGou8/Lyric`、`/KRC`、`/Temp/KRC`、
   `~/Documents/KuGou/Lyric`。
   缓存文件名格式 `artist - title-<32hex>-<数字 id>-<8hex>.krc`；
   按「歌手归一化相等 + 歌名相等 / 去版本后缀相等 / 首个括号前的标题相等」
   匹配（版本后缀表 29 项，如 现场版/live/伴奏/纯音乐/翻唱/remix/acoustic/demo）。
   同一首歌的歌词按 `(artist, title)` 缓存，换歌才重新扫盘。
3. **当前行**：按 position 取最后一个 `timestamp ≤ position` 的行；
   换歌时清空并置 `lrc_invalidated=true`。
4. **轮询**：0.35 s（spec §11 的媒体节奏）；酷狗进程不在时直接 Unavailable。

## 2. 改动

| 文件 | 内容 |
|---|---|
| `kugou.rs` | 新增：KRC 解密、LRC 解析、缓存文件名匹配、目录扫描、`KugouPlayer` |
| `support.rs` | 复用：`timestamp`、`identity_key`、`normalize_identity`、`split_version_suffix`、`inflate_zlib`、`decode_text` |
| `registry.rs` | 注册 `kugou` → `KugouPlayer` |

## 3. 测试（6 条，1 条真机 `#[ignore]`）

| 测试 | 覆盖 |
|---|---|
| `krc_roundtrip_produces_standard_lrc` | 现场构造 KRC（zlib+XOR+魔数）→ 解密 → 删 <0,500,0> 标签 → 标准 LRC |
| `krc_rejects_wrong_magic_and_falls_back_to_plain_text` | 魔数被破坏时按普通 LRC 采用；坏 KRC 载荷报 InflateFailed |
| `lrc_parses_fractional_and_multi_timestamps` | `[00:01.50]`/一行多标签/`[h:mm:ss.mmm]` 与当前行 |
| `cache_identity_matches_versioned_titles` | 缓存名拆解、版本后缀互相匹配、不同歌手/歌名拒绝 |
| `ini_lyric_path_is_read` | `KuGou.ini` 的 LyricPath 解析（大小写不敏感） |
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
kugou round 0: status=Unavailable title="" artist="" position=0ms lyric="" error=Some("未找到酷狗音乐，请先打开酷狗音乐")
kugou round 1: status=Unavailable title="" artist="" position=0ms lyric="" error=Some("未找到酷狗音乐，请先打开酷狗音乐")
kugou round 2: status=Unavailable title="" artist="" position=0ms lyric="" error=Some("未找到酷狗音乐，请先打开酷狗音乐")
test kugou::tests::real_machine_reads_current_track ... ok
```

结论：**fixture 单测通过，真机未验证**（本机未安装酷狗音乐；KRC 目录、
缓存命名与版本后缀规则只对合成夹具验证过）。

## 5. 遗留

1. 真机未验证：KRC 解密结果、`KuGou.ini` 的 `LyricPath`、缓存文件名格式
   都要用真实酷狗 8/9 的歌词目录复核。
2. 未移植原版的 UIA 抓词、快时间轴（`kugou_timeline`）、UIA 守护
   （`kugou_uia_guard`）与多条控制通道；控制只走 GSMTC。若产品要求
   「酷狗未登录时也能读到曲目」，需要补 UIA。
3. 歌词匹配的版本后缀表是硬编码 29 项；新版本后缀（如「DJ版」的变体）
   会退化成精确匹配。
4. 未做歌词文件过期/刷新：同一首歌换文件后需重启进程才生效。
