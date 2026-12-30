//! VeyraSub v1. Only poll the literal loopback endpoint supplied by the user.
use crate::base::LiveTimeline;
use crate::{PlaybackStatus, PlayerAdapter, PlayerSnapshot};
use halo_core::lyrics::lrc::{LrcDocument, LyricLine};
use serde_json::Value;
use std::time::{Duration, Instant};

pub fn valid_url(url: &str) -> bool {
    url.strip_prefix("http://127.0.0.1:")
        .and_then(|s| s.strip_suffix("/api/subtitles"))
        .is_some_and(|p| {
            p.bytes().all(|b| b.is_ascii_digit()) && matches!(p.parse::<u16>(), Ok(1..))
        })
}

pub struct Receiver {
    agent: ureq::Agent,
    url: String,
    due: Instant,
    last: PlayerSnapshot,
    timeline: LiveTimeline,
    indices: Vec<u64>,
}

impl Receiver {
    pub fn new(url: &str) -> Self {
        Self {
            agent: ureq::Agent::config_builder()
                .proxy(None)
                .max_redirects(0)
                .timeout_global(Some(Duration::from_millis(450)))
                .build()
                .into(),
            url: url.into(),
            due: Instant::now(),
            last: PlayerSnapshot::default(),
            timeline: LiveTimeline::default(),
            indices: Vec::new(),
        }
    }

    fn fetch(&mut self) -> Result<PlayerSnapshot, &'static str> {
        if !valid_url(&self.url) {
            return Err("请粘贴 VeyraSub 的本机字幕分享地址");
        }
        let mut request = self.agent.get(&self.url);
        if !self.timeline.track_id.is_empty() {
            request = request.query("known_track", &self.timeline.track_id);
        }
        let mut response = request.call().map_err(|e| match e {
            ureq::Error::StatusCode(403) => "访问被拒绝，请重新复制分享地址",
            _ => "连接失败，正在重试。请检查分享开关和端口",
        })?;
        if response.status() != 200 {
            return Err("字幕接口响应异常，正在重试");
        }
        let bytes = response
            .body_mut()
            .with_config()
            .limit(2 * 1024 * 1024)
            .read_to_vec()
            .map_err(|_| "读取字幕失败，正在重试")?;
        self.decode(&bytes)
    }

    fn reset_track(&mut self) {
        self.timeline = LiveTimeline::default();
        self.indices.clear();
    }

    fn decode(&mut self, bytes: &[u8]) -> Result<PlayerSnapshot, &'static str> {
        let invalid = "字幕数据格式错误";
        let data: Value = serde_json::from_slice(bytes).map_err(|_| invalid)?;
        if data["version"] != 1 {
            return Err("不支持的字幕接口版本");
        }
        let mut frame = PlayerSnapshot {
            player_id: "veyrasub".into(),
            status: PlaybackStatus::Stopped,
            ..Default::default()
        };
        if !data["enabled"].as_bool().ok_or(invalid)? {
            self.reset_track();
            frame.error = Some("字幕分享未开启，正在等待".into());
            return Ok(frame);
        }
        let Some(item) = data["items"]
            .as_array()
            .ok_or(invalid)?
            .iter()
            .find(|item| item["resource"] == "music")
        else {
            self.reset_track();
            return Ok(frame);
        };
        frame.track.title = item["title"].as_str().unwrap_or_default().into();
        frame.track.artist = item["artist"].as_str().unwrap_or_default().into();
        let id = item["track_id"].as_str().unwrap_or_default();
        if id.is_empty() || self.timeline.track_id != id {
            self.reset_track();
        }
        // Only acknowledge an ID after caching its full timeline, including instrumental [].
        if let Some(lyrics) = item.get("lyrics") {
            let mut rows = Vec::new();
            for row in lyrics.as_array().ok_or(invalid)? {
                let start_ms = millis(&row["start_seconds"]).ok_or(invalid)?;
                let index = row["index"].as_u64().ok_or(invalid)?;
                rows.push((
                    index,
                    LyricLine {
                        start_ms,
                        text: preferred_text(row).into(),
                        words: Vec::new(),
                    },
                ));
            }
            rows.sort_by_key(|(_, line)| line.start_ms);
            let (indices, lines) = rows.into_iter().unzip();
            self.indices = indices;
            self.timeline.document = LrcDocument::new(lines, vec![], 0).into();
            self.timeline.track_id = id.into();
        }
        self.timeline.current = item["index"]
            .as_u64()
            .and_then(|i| self.indices.iter().position(|&v| v == i));
        self.timeline.line_duration_ms = millis(&item["end_seconds"])
            .zip(millis(&item["start_seconds"]))
            .map(|(end, start)| end - start)
            .filter(|&ms| ms > 0);
        if item["instrumental"] != true && !item.get("index").is_some_and(Value::is_null) {
            frame.lyric_line = preferred_text(item).into();
        }
        frame.status = PlaybackStatus::Playing;
        Ok(frame)
    }
}

fn millis(value: &Value) -> Option<i64> {
    value
        .as_f64()
        .filter(|s| *s >= 0.0)
        .map(|s| (s * 1000.0).round() as i64)
}

fn preferred_text(item: &Value) -> &str {
    item["translation"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| item["source"].as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_default()
}

impl PlayerAdapter for Receiver {
    fn id(&self) -> &'static str {
        "veyrasub"
    }
    fn live_timeline(&self) -> Option<&LiveTimeline> {
        Some(&self.timeline)
    }
    fn poll(&mut self) -> PlayerSnapshot {
        if Instant::now() >= self.due {
            let result = self.fetch();
            self.due =
                Instant::now() + Duration::from_millis(if result.is_ok() { 100 } else { 1000 });
            self.last = result.unwrap_or_else(|e| {
                self.reset_track();
                PlayerSnapshot::unavailable(self.id(), e)
            });
        }
        self.last.clone()
    }
    fn play_pause(&mut self) -> bool {
        false
    }
    fn previous(&mut self) -> bool {
        false
    }
    fn next(&mut self) -> bool {
        false
    }
    fn seek(&mut self, _: u64) -> bool {
        false
    }
    fn close(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_endpoint_only() {
        for bad in [
            "http://localhost:80/api/subtitles",
            "http://127.0.0.1:0/api/subtitles",
            "http://127.0.0.1:80@other/api/subtitles",
            "http://127.0.0.1:80/api/action",
        ] {
            assert!(!valid_url(bad));
        }
    }

    #[test]
    fn music_timeline_survives_deltas_and_resets_on_track_change() {
        let mut client = Receiver::new("");
        let intro = client.decode(r#"{"version":1,"enabled":true,"items":[
            {"resource":"police_unified","source":"ignore"},
            {"resource":"music","title":"Night","track_id":"a","index":null,"lyrics":[
                {"index":7,"start_seconds":1.5,"end_seconds":4.2,"source":"Hi","translation":"Hello"}
            ]} ]}"#.as_bytes()).unwrap();
        assert!(intro.lyric_line.is_empty());
        let doc = client.timeline.document.clone();
        assert_eq!(doc.lines[0].start_ms, 1500);
        assert_eq!(doc.lines[0].text, "Hello");
        let line = client.decode(br#"{"version":1,"enabled":true,"items":[
            {"resource":"music","track_id":"a","index":7,"start_seconds":1.5,"end_seconds":4.2,"source":"Hi","translation":"Hello"}
        ]}"#).unwrap();
        assert_eq!(line.lyric_line, "Hello");
        assert!(std::sync::Arc::ptr_eq(&client.timeline.document, &doc));
        assert_eq!(client.timeline.current, Some(0));
        assert_eq!(client.timeline.line_duration_ms, Some(2700));
        let next = client
            .decode(
                br#"{"version":1,"enabled":true,"items":[
            {"resource":"music","track_id":"b","index":null,"instrumental":true,"lyrics":[]}
        ]}"#,
            )
            .unwrap();
        assert!(next.lyric_line.is_empty());
        assert!(client.timeline.document.lines.is_empty());
        assert_eq!(client.timeline.track_id, "b");
        let radio = client
            .decode(
                br#"{"version":1,"enabled":true,"items":[{"resource":"radio","source":"ignore"}]}"#,
            )
            .unwrap();
        assert!(radio.lyric_line.is_empty());
        assert!(client.timeline.track_id.is_empty());
    }

    #[test]
    fn poll_replaces_snapshot_even_at_same_revision() {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let thread = std::thread::spawn(move || {
            for (i,body) in [
                r#"{"version":1,"enabled":true,"rev":3,"items":[{"resource":"music","track_id":"1234-28","lyrics":[{"index":7,"start_seconds":1.5,"source":"Hi","translation":"你好"}],"title":"Night","artist":"Demo","translation":"你好","source":"Hi"},{"resource":"npc","source":"A\nB","translation":""}]}"#,
                r#"{"version":1,"enabled":false,"rev":3,"items":[]}"#,
                r#"{"version":1,"enabled":true,"rev":3,"items":[{"resource":"radio","source":"OK"}]}"#,
                r#"{"version":1,"enabled":true,"rev":4,"items":[]}"#,
            ].into_iter().enumerate() {
                let (mut conn, _) = listener.accept().unwrap();
                let lines: Vec<_> = BufReader::new(&conn)
                    .lines()
                    .map(Result::unwrap)
                    .take_while(|s| !s.is_empty())
                    .collect();
                assert_eq!(lines[0], if i==1 {"GET /api/subtitles?known_track=1234-28 HTTP/1.1"} else {"GET /api/subtitles HTTP/1.1"});
                assert!(lines
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case(&format!("Host: {addr}"))));
                write!(
                    conn,
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        let mut client = Receiver::new(&format!("http://{addr}/api/subtitles"));
        let view = client.poll();
        assert_eq!(view.lyric_line, "你好");
        assert_eq!(view.track.title, "Night");
        for expected in ["", "", ""] {
            client.due = Instant::now();
            assert_eq!(client.poll().lyric_line, expected);
        }
        thread.join().unwrap();
        client.due = Instant::now();
        assert!(client.poll().error.is_some());
        assert!(client.due > Instant::now());
    }
}
