//! F08：手选 LRC —— Win32 打开对话框 + 「读文件 → 解码 → 解析」。
//!
//! 对话框走 comdlg32 的 `GetOpenFileNameW`（原生「打开」对话框），不引入 rfd
//! 之类的新 crate：`windows` 0.58 已经在依赖里。逻辑拆成三段便于离开窗口单测：
//! [`filter_string`]（纯字符串）、[`document_from_bytes`]（解码 + 解析 + 空文档判定）、
//! [`load_document`]（多一层 `std::fs::read`）。只有 [`open_lrc_dialog`] 碰 Win32。
//!
//! 取消与失败都返回 `None`：不写任何全局状态、不 panic（对话框无副作用）。

use std::path::{Path, PathBuf};

use halo_core::lyrics::lrc::{parse_lrc, LrcDocument};
use halo_core::text::encoding::decode_text;

/// 打开对话框的过滤器串（Win32 要求 `名称\0模式\0` 成对，末尾再多一个 `\0`）。
///
/// 只列 `*.lrc`：手选就是为了同步这一份文件，混进 `*.*` 只会让用户选错。
pub fn filter_string() -> String {
    "歌词文件 (*.lrc)\0*.lrc\0\0".to_string()
}

/// 读文件 → [`decode_text`] → [`parse_lrc`]，空文档（没有时间轴行）按失败处理。
///
/// 错误文案是直接给用户看的中文整句，调用方原样塞进 `widgets::inline_error`。
pub fn load_document(path: &Path) -> Result<LrcDocument, String> {
    let bytes = std::fs::read(path)
        .map_err(|err| format!("读不了这个歌词文件（{err}）。请确认它还在原位置、并且能读取"))?;
    document_from_bytes(&bytes)
}

/// 字节 → 文档；纯文本、空文件、只有元信息的 LRC 都归为「没有时间轴行」。
pub fn document_from_bytes(bytes: &[u8]) -> Result<LrcDocument, String> {
    let document = parse_lrc(&decode_text(bytes));
    if document.lines.is_empty() {
        return Err("这个 LRC 里没有时间轴行，无法同步".to_string());
    }
    Ok(document)
}

/// 歌词页的状态行文案：手选时只显示文件名（完整路径挂在 hover 上），
/// 自动时说明回落顺序。纯函数，界面上和单测里共用同一份判定。
pub fn manual_status(path: Option<&Path>) -> String {
    match path {
        Some(path) => path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string()),
        None => "自动匹配（本地目录 / 播放器内嵌）".to_string(),
    }
}

/// 弹原生「打开」对话框；取消、失败、非 Windows 都返回 `None`。
///
/// 必须在 UI 线程调用：`GetOpenFileNameW` 是阻塞式模态对话框，返回前 egui 不再出帧。
/// `CommDlgExtendedError` 的细节不弹二次提示 —— 取消和失败对调用方是同一件事：
/// 什么都不发生。
#[cfg(windows)]
pub fn open_lrc_dialog() -> Option<PathBuf> {
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };

    /// 文件名缓冲：1024 个 UTF-16 码元足够日常歌词文件；超长时系统按 nMaxFile 失败，
    /// 这里按「取消」处理，不会越界。
    const BUFFER_LEN: usize = 1024;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    let filter = wide(&filter_string());
    let title = wide("选择本地 LRC");
    let extension = wide("lrc");
    let mut buffer = [0u16; BUFFER_LEN];
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        // 不传 owner：eframe 的 HWND 没在这一层暴露，传 NULL 时对话框依旧模态阻塞
        // 本线程，只是不随主窗口做 owner 级层叠。
        hwndOwner: HWND::default(),
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(buffer.as_mut_ptr()),
        nMaxFile: BUFFER_LEN as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        lpstrDefExt: PCWSTR(extension.as_ptr()),
        ..Default::default()
    };

    // FALSE = 取消或失败：两种都当「没选」，不改任何状态。
    let picked = unsafe { GetOpenFileNameW(&mut dialog) }.as_bool();
    if !picked {
        return None;
    }
    let length = buffer.iter().position(|unit| *unit == 0)?;
    if length == 0 {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(&buffer[..length])))
}

/// 非 Windows 目标没有共同文件对话框：直接当作「没选」。
#[cfg(not(windows))]
pub fn open_lrc_dialog() -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 建一个只属于本测试的临时目录，放在 target/ 下（本机 %TEMP% 拒绝访问，
    /// 与 F06 设置页测试同一套做法）。
    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock is after the unix epoch")
            .as_nanos();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("f08-manual-lrc-test-tmp")
            .join(format!("{}-{nanos}-{tag}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn manual_status_shows_file_name_or_auto() {
        // 手选：状态行只显示文件名（完整路径留给 hover）。
        assert_eq!(
            manual_status(Some(Path::new("D:/Music/Lyrics/晴天.lrc"))),
            "晴天.lrc"
        );
        // 自动：说明回落顺序。
        assert_eq!(manual_status(None), "自动匹配（本地目录 / 播放器内嵌）");
        // 没有文件名（盘符根目录）时退化成完整路径，不 panic。
        assert_eq!(manual_status(Some(Path::new("D:/"))), "D:/");
    }

    #[test]
    fn filter_string_offers_lrc_only() {
        let filter = filter_string();
        assert!(filter.contains("*.lrc"), "actual: {filter:?}");
        // Win32 过滤器：描述\0模式\0，最后一对结束后再加一个 \0。
        assert_eq!(filter, "歌词文件 (*.lrc)\0*.lrc\0\0");
    }

    #[test]
    fn valid_lrc_decodes_to_timed_lines() {
        let text = "[ti:晴天]
[00:01.00]第一行
[00:12.50]第二行
[00:30.00]第三行
";
        // 要求覆盖的正是这条链路：decode_text → parse_lrc。
        let decoded = decode_text(text.as_bytes());
        let document = parse_lrc(&decoded);
        assert_eq!(document.lines.len(), 3);
        assert_eq!(document.lines[0].start_ms, 1000);
        assert_eq!(document.lines[1].start_ms, 12_500);
        assert_eq!(document.lines[2].text, "第三行");
    }

    #[test]
    fn gb18030_lrc_is_decoded_before_parsing() {
        // "[00:01.00]" + GBK 的「你好」，整段不是合法 UTF-8。
        let mut bytes = b"[00:01.00]".to_vec();
        bytes.extend_from_slice(&[0xC4, 0xE3, 0xBA, 0xC3]);
        bytes.push(b'\n');
        let document = document_from_bytes(&bytes).expect("gb18030 lrc should parse");
        assert_eq!(document.lines.len(), 1);
        assert_eq!(document.lines[0].text, "你好");
    }

    #[test]
    fn plain_text_file_is_rejected_with_reason() {
        let dir = temp_dir("plain");
        let path = dir.join("not-a-lrc.lrc");
        std::fs::write(
            &path,
            "这不是歌词
只是随便几行文字
",
        )
        .expect("write bad lrc");
        let error = load_document(&path).expect_err("plain text must not parse");
        assert!(error.contains("没有时间轴行"), "actual: {error}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_or_metadata_only_document_is_rejected() {
        assert!(document_from_bytes(b"").is_err());
        let metadata_only = "[ti:只有标题]
[ar:没有时间轴]
";
        let error = document_from_bytes(metadata_only.as_bytes())
            .expect_err("metadata-only lrc must not parse");
        assert!(error.contains("没有时间轴行"), "actual: {error}");
    }

    #[test]
    fn missing_file_is_rejected_with_reason() {
        let dir = temp_dir("missing");
        let error = load_document(&dir.join("nope.lrc")).expect_err("missing file must fail");
        assert!(error.contains("读不了这个歌词文件"), "actual: {error}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_document_reads_a_real_file() {
        let dir = temp_dir("good");
        let path = dir.join("晴天.lrc");
        std::fs::write(
            &path,
            "[00:02.00]故事的小黄花
[00:05.00]从出生那年就飘着
",
        )
        .expect("write lrc");
        let document = load_document(&path).expect("valid lrc file");
        assert_eq!(document.lines.len(), 2);
        assert_eq!(document.lines[0].start_ms, 2000);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
