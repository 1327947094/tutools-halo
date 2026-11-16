# F31 网易云音乐歌词

## 1. 目标

用户（m02368）：「歌词兼容一下网易云音乐」。

选网易云作为来源时，之前只有曲目信息（进程内存里的歌曲 id + 本地 playingList 元数据），
`lrc_text` 恒为空 —— 设备上没有歌词。要补上歌词。

## 2. 原版依据

`src_py/players__netease.py`：

- `_load_lyrics(song_id)`：`GET https://music.163.com/api/song/lyric?id={id}&lv=-1&kv=-1&tv=-1`，
  取回包里 `lrc.lyric`；请求头带 `Referer: https://music.163.com/` 与一个普通 UA。
- `_get_json` 超时用 `_lyric_timeout`（2 s 量级）。
- `_background_track_refresh` / `_start_track_refresh_if_due`：歌词在后台线程里拉，
  poll 只读缓存；`_next_lyric_refresh[song_id] = now + lyric_refresh_seconds`，
  也就是「同一首歌隔一段时间才重试」。
- `_cached_track_and_lyrics`：换歌先清缓存，旧请求回来也不许写到新歌上。

## 3. 实现

`crates/halo-players/src/netease.rs` 新增 `lyric_api` 模块：

| 项 | 值 / 行为 |
|---|---|
| `ENDPOINT` | `https://music.163.com/api/song/lyric` |
| `TIMEOUT` | 3 s |
| `RETRY_SECONDS` | 1.5 s（接口没就绪时重试间隔） |
| `MAX_ATTEMPTS` | 8（≈ 12 秒，够前奏过去） |
| `parse_response` | 取 `lrc.lyric`，空白 / `nolyric` / 坏 JSON 都返回 `None` |
| `Cache` | 换歌清空、在途去重、空结果按间隔重试、旧请求晚到丢弃 |

`NeteasePlayer::lyrics_for(song_id)`：读缓存；空且该重试时起一个
`NeteaseLyricRefresh` 后台线程（与原版同名），线程里 `lyric_api::fetch` → `cache.finish`。
`poll_native` 的 `lrc_text` 从 `String::new()` 改成 `self.lyrics_for(&song_id)`。

依赖：`ureq` 打开 `rustls` + `gzip` feature（此前为 loopback 关掉了默认 feature）。
`rustls 0.23` / `ring 0.17` / `webpki-roots 1.0` 都在本机 cargo 缓存里，`--offline` 可编译。

## 4. 顺带修掉的一个环境相关红测

`gsmtc::imp::tests::polling_without_a_media_session_is_not_a_panic` 在有真实媒体会话时
会挂：`poll` 的「没有匹配会话」分支返回 `PlayerSnapshot::default()`，`player_id` 是空串。
改成 `PlayerSnapshot::unavailable("windows", "当前没有可用的媒体会话")`。

## 5. 测试

新增 5 条单测（不联网）：

- `lyric_response_takes_the_lrc_field`
- `empty_or_broken_lyric_response_is_none`
- `lyric_cache_resets_on_track_change`
- `lyric_cache_retries_empty_results_until_the_limit`
- `lyric_cache_gives_up_after_max_attempts`

`cargo test --offline -p halo-players`：108 passed / 8 ignored。

## 6. 边界

- 网易云没在播放时仍走 GSMTC 降级，不请求歌词。
- 纯音乐（`nolyric` / 空 `lrc`）最多试 8 次后停手，界面维持「没有歌词」。
- 歌词接口是公开只读接口，不需要登录；带 Referer 只是为了少被限流。
- 换歌的 1.5 s 内设备上会先空一拍（旧歌词已清、新歌词未到），与原版一致。
