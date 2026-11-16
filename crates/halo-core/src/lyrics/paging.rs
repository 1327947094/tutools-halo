//! 长歌词行分页（F30）。
//!
//! 真机实测（2026-11-16，`--lyric-probe-step`）：A106 一屏 32 个半列（16 个全角字）。
//! 静态布局超过一屏的文本不是被截断、也不是固件自己滚，而是**整屏黑掉**；
//! 滚动布局由固件自己滚，宽度按原版 `A106_SCROLL_TEXT_MAX_CHARACTERS` 给到 64 半列。
//! 歌词 lane 的缓冲是 255 字节，整行发过去由固件滚，不分页。
//!
//! 所以「长行显示完整」只能由客户端做：把一行切成 ≤ 通道容量的页，按行时长轮播。

/// 一页最多 32 个半列（= 16 个全角字 = 48 字节），静态布局与 lane 兜底用。
pub const PAGE_COLUMNS: usize = 32;

/// 滚动布局一页最多 64 个半列（= 32 个全角字，原版 `A106_SCROLL_TEXT_MAX_CHARACTERS`）。
pub const SCROLL_PAGE_COLUMNS: usize = 64;

/// 单个字符占几个半列（与原版 `_custom_text_bytes` 一致：ASCII 1，其余 2）。
fn char_columns(ch: char) -> usize {
    if ch.is_ascii() {
        1
    } else {
        2
    }
}

/// 把一行歌词按 32 半列切页。
pub fn split_pages(text: &str) -> Vec<String> {
    split_pages_with(text, PAGE_COLUMNS)
}

/// 按指定列宽把一行歌词切成若干页；空文本返回一个空页（用于清屏）。
///
/// 切点尽量落在空格上（英文行不劈单词），但页至少用掉一半宽度才回退，
/// 避免切出一堆三两个字母的页。
pub fn split_pages_with(text: &str, page_columns: usize) -> Vec<String> {
    let page_columns = page_columns.max(2);
    let clean: String = text
        .chars()
        .filter(|ch| !matches!(ch, '\n' | '\t' | '\u{0}'))
        .collect();
    let clean = clean.trim();
    if clean.is_empty() {
        return vec![String::new()];
    }

    let chars: Vec<char> = clean.chars().collect();
    let mut pages = Vec::new();
    let mut start = 0usize;
    while start < chars.len() {
        let mut end = start;
        let mut columns = 0usize;
        while end < chars.len() {
            let width = char_columns(chars[end]);
            if columns + width > page_columns {
                break;
            }
            columns += width;
            end += 1;
        }
        // 防御：单个字符最多 2 列，走不到这里；真走到了也不能原地打转。
        if end == start {
            end = start + 1;
        }
        // 硬切点不在空格上、且页内还有空格时，回退到最后一个空格之后。
        if end < chars.len() && !chars[end].is_whitespace() {
            if let Some(offset) = chars[start..end].iter().rposition(|ch| ch.is_whitespace()) {
                let candidate = start + offset + 1;
                let used: usize = chars[start..candidate]
                    .iter()
                    .map(|ch| char_columns(*ch))
                    .sum();
                if used * 2 >= page_columns {
                    end = candidate;
                }
            }
        }
        let page: String = chars[start..end].iter().collect();
        let page = page.trim();
        if !page.is_empty() {
            pages.push(page.to_string());
        }
        start = end;
    }
    if pages.is_empty() {
        pages.push(String::new());
    }
    pages
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(count: usize) -> String {
        (0..count).map(|_| '字').collect()
    }

    #[test]
    fn short_line_is_a_single_page() {
        assert_eq!(split_pages("短句"), vec!["短句"]);
        assert_eq!(split_pages(&wide(16)), vec![wide(16)], "16 个全角字正好一页");
    }

    #[test]
    fn seventeen_wide_chars_split_into_two_pages() {
        let pages = split_pages(&wide(17));
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0], wide(16));
        assert_eq!(pages[1], wide(1));
    }

    #[test]
    fn ascii_uses_half_columns() {
        let line = "abcdefghijklmnopqrstuvwxyz012345"; // 32 个半列
        assert_eq!(split_pages(line), vec![line], "32 个 ASCII 正好一页");
        let line = "abcdefghijklmnopqrstuvwxyz0123456"; // 33 个半列
        let pages = split_pages(line);
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].chars().count(), 32);
        assert_eq!(pages[1], "6");
    }

    #[test]
    fn mixed_width_line_splits_by_columns() {
        let line = "ab中文中文中文中文中文中文中文"; // 2 + 14*2 = 30 列
        assert_eq!(split_pages(line).len(), 1);
        let line = "abc中文中文中文中文中文中文中文"; // 3 + 14*2 = 31
        assert_eq!(split_pages(line).len(), 1);
        let line = "abcd中文中文中文中文中文中文中文"; // 4 + 14*2 = 32
        assert_eq!(split_pages(line).len(), 1);
        let line = "abcde中文中文中文中文中文中文中文"; // 5 + 14*2 = 33
        assert_eq!(split_pages(line).len(), 2);
    }

    #[test]
    fn english_breaks_on_a_space_when_one_is_near_the_edge() {
        let pages = split_pages("aaaa bbbb cccc dddd eeee ffff gggg");
        assert_eq!(pages[0], "aaaa bbbb cccc dddd eeee ffff");
        assert_eq!(pages[1], "gggg");
    }

    #[test]
    fn word_is_not_split_when_the_only_space_is_far_from_the_edge() {
        // 空格在第 11 列，回退只剩 10 列（不到半屏）—— 宁可硬切。
        let line = "abcdefghij klmnopqrstuvwxyz0123456789"; // 37 列
        let pages = split_pages(line);
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].chars().count(), 32, "硬切在一屏边界，不回到第 11 列");
        assert!(pages[0].contains(' '));
        assert_eq!(pages[1], "56789");
    }

    #[test]
    fn empty_line_yields_one_empty_page() {
        assert_eq!(split_pages(""), vec![""]);
        assert_eq!(split_pages("   "), vec![""]);
    }

    #[test]
    fn newlines_and_tabs_are_stripped() {
        assert_eq!(split_pages("a\nb\tc"), vec!["abc"]);
    }

    #[test]
    fn every_page_fits_the_screen() {
        let line = "I could stay awake just to hear you breathing 中文歌词也要能切 opening";
        for page in split_pages(line) {
            let columns: usize = page.chars().map(char_columns).sum();
            assert!(columns <= PAGE_COLUMNS, "页「{page}」有 {columns} 列，超过一屏");
        }
    }

    #[test]
    fn scroll_pages_take_the_wider_limit() {
        // 20 个全角字 = 40 半列：静态要分两页，滚动一页放得下（固件自己滚）。
        let line = wide(20);
        assert_eq!(split_pages(&line).len(), 2);
        assert_eq!(split_pages_with(&line, SCROLL_PAGE_COLUMNS), vec![line.clone()]);
        // 33 个全角字 = 66 半列，滚动才需要两页。
        let long = wide(33);
        let pages = split_pages_with(&long, SCROLL_PAGE_COLUMNS);
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].chars().count(), 32);
        assert_eq!(pages[1].chars().count(), 1);
    }
}
