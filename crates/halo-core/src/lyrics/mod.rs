//! 歌词：LRC 解析、播放时钟、本地匹配。

pub mod lrc;
pub mod paging;
pub mod pipeline;
pub mod provider;
pub mod timeline;

pub use lrc::{parse_lrc, read_lrc, LrcDocument, LyricLine, LyricWord};
pub use paging::{split_pages, split_pages_with, PAGE_COLUMNS, SCROLL_PAGE_COLUMNS};
pub use pipeline::{
    directory_loader, effective_layout, DocumentLoader, LineKey, LyricPipeline, PipelineOutput,
    PlaybackInput,
};
pub use provider::{find, load, normalize_name};
pub use timeline::{LyricSynchronizer, PlaybackClock, TimelineState};
