//! 字体：私有注册（FR_PRIVATE）+ 族名解析 + 系统族名 → 字体文件。
//!
//! egui 要的是「字体字节 + 族名」，而 Win32 的私有注册只影响 GDI/DirectWrite；
//! 两边都需要族名，所以这里直接解析 OpenType 的 name 表（表 4）：
//! nameID=16（排版族名）优先，回退 nameID=1（族名），英文语言优先、中文回退。
//! 不引新依赖，也不用 GDI 的 GetFontResourceInfoW（该 API 对 TTC 不可靠）。

use std::path::{Path, PathBuf};

use windows::core::HSTRING;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Graphics::Gdi::{AddFontResourceExW, FR_PRIVATE};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_SAM_FLAGS,
};

/// 系统字体注册表键（值名 = 族名 + (TrueType)，值 = 字体文件名）。
const FONTS_KEY: &str = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Fonts";

/// 以进程私有方式注册字体；返回是否成功。
pub fn register_private(path: &Path) -> bool {
    let wide = HSTRING::from(path.to_string_lossy().to_string());
    unsafe { AddFontResourceExW(&wide, FR_PRIVATE, None) > 0 }
}

/// 解析字体文件（ttf / otf / ttc）的族名。
pub fn family_name(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    family_name_from_bytes(&bytes)
}

/// 选字体：设置里的自定义文件优先，其次 font_family 匹配到的系统族，
/// 都没有则返回 None（调用方走主题默认字体）。
pub fn resolve(custom_file: &str, font_family: &str) -> Option<FontChoice> {
    let custom = custom_file.trim();
    if !custom.is_empty() {
        let path = PathBuf::from(custom);
        if path.is_file() {
            return Some(FontChoice {
                family: family_name(&path),
                path,
                source: FontSource::CustomFile,
            });
        }
    }
    let family = font_family.trim();
    if !family.is_empty() {
        if let Some(path) = system_font_path(family) {
            return Some(FontChoice {
                path,
                family: Some(family.to_string()),
                source: FontSource::SystemFamily,
            });
        }
    }
    None
}

/// 字体来源：只用于日志与自检断言。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontSource {
    CustomFile,
    SystemFamily,
}

impl FontSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            FontSource::CustomFile => "custom_font_file",
            FontSource::SystemFamily => "window.font_family",
        }
    }
}

/// 选中的字体文件与族名。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontChoice {
    pub path: PathBuf,
    /// 解析失败时为 None（文件仍是合法字节，只是拿不到族名）。
    pub family: Option<String>,
    pub source: FontSource,
}

// ---------------------------------------------------------------------------
// name 表解析
// ---------------------------------------------------------------------------

/// 从字体字节里取族名（单独拆出来便于用内存里的坏数据做单测）。
pub fn family_name_from_bytes(bytes: &[u8]) -> Option<String> {
    let font = first_font_offset(bytes)?;
    let (table_offset, table_length) = find_table(bytes, font, b"name")?;
    let table = bytes.get(table_offset..table_offset + table_length)?;
    parse_name_table(table)
}

/// TTC 取第一套字体；普通 ttf/otf 返回 0。
fn first_font_offset(bytes: &[u8]) -> Option<usize> {
    let header = bytes.get(0..16)?;
    if &header[0..4] == b"ttcf" {
        // ttcf: tag(4) version(4) numFonts(4) offsetTable[numFonts]，首套偏移在第 12 字节。
        let offset = u32::from_be_bytes(header[12..16].try_into().ok()?) as usize;
        // 局部表偏移落不到 sfnt 头里就是坏文件。
        if offset + 12 > bytes.len() {
            return None;
        }
        Some(offset)
    } else {
        Some(0)
    }
}

/// 在 sfnt 目录里找一张表的 (偏移, 长度)。
fn find_table(bytes: &[u8], font: usize, tag: &[u8; 4]) -> Option<(usize, usize)> {
    let num_tables = u16::from_be_bytes([*bytes.get(font + 4)?, *bytes.get(font + 5)?]) as usize;
    for index in 0..num_tables {
        let record = font + 12 + index * 16;
        let entry = bytes.get(record..record + 16)?;
        if &entry[0..4] != tag {
            continue;
        }
        let offset = u32::from_be_bytes(entry[8..12].try_into().ok()?) as usize;
        let length = u32::from_be_bytes(entry[12..16].try_into().ok()?) as usize;
        if offset.checked_add(length)? > bytes.len() {
            return None;
        }
        return Some((offset, length));
    }
    None
}

/// name 表：format(2) + count(2) + stringOffset(2)，随后是 12 字节一条的记录。
fn parse_name_table(table: &[u8]) -> Option<String> {
    let count = u16::from_be_bytes([*table.get(2)?, *table.get(3)?]) as usize;
    let strings = u16::from_be_bytes([*table.get(4)?, *table.get(5)?]) as usize;
    let mut best: Option<(u8, String)> = None;
    for index in 0..count {
        let record = 6 + index * 12;
        let entry = match table.get(record..record + 12) {
            Some(entry) => entry,
            None => break,
        };
        let platform = u16::from_be_bytes([entry[0], entry[1]]);
        let language = u16::from_be_bytes([entry[4], entry[5]]);
        let name_id = u16::from_be_bytes([entry[6], entry[7]]);
        let name_rank = match name_id {
            16 => 0u8,
            1 => 1u8,
            _ => continue,
        };
        let length = u16::from_be_bytes([entry[8], entry[9]]) as usize;
        let offset = u16::from_be_bytes([entry[10], entry[11]]) as usize;
        let start = strings.checked_add(offset)?;
        let raw = match table.get(start..start + length) {
            Some(raw) => raw,
            None => continue,
        };
        let text = match platform {
            // Unicode BMP / Windows：UTF-16BE。
            0 | 3 => String::from_utf16_lossy(
                &raw.chunks_exact(2)
                    .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                    .collect::<Vec<_>>(),
            ),
            // Macintosh：Latin-1。
            1 => raw.iter().map(|byte| *byte as char).collect(),
            _ => continue,
        };
        let text = text.trim().to_string();
        if text.is_empty() {
            continue;
        }
        // 0x0409 = en-US，0x0804 = zh-CN，0 = 语言无关。
        let language_rank = match language {
            0x0409 => 0u8,
            0x0804 => 1,
            0 => 2,
            _ => 3,
        };
        let rank = name_rank * 4 + language_rank;
        if best
            .as_ref()
            .map(|(current, _)| rank < *current)
            .unwrap_or(true)
        {
            best = Some((rank, text));
        }
    }
    best.map(|(_, text)| text)
}

// ---------------------------------------------------------------------------
// 系统族名 → 文件
// ---------------------------------------------------------------------------

/// 按族名找系统字体文件（读 HKLM 的 Fonts 映射，不扫目录、不解析全部字体）。
pub fn system_font_path(family: &str) -> Option<PathBuf> {
    let wanted = family.trim();
    if wanted.is_empty() {
        return None;
    }
    let fonts_dir = fonts_directory()?;
    let key = open_fonts_key(KEY_READ)?;
    let mut index = 0u32;
    loop {
        let mut name = [0u16; 512];
        let mut name_len = name.len() as u32;
        let mut data = [0u16; 512];
        let mut data_len = (data.len() * 2) as u32;
        let status = unsafe {
            RegEnumValueW(
                key,
                index,
                windows::core::PWSTR(name.as_mut_ptr()),
                &mut name_len,
                None,
                None,
                Some(data.as_mut_ptr() as *mut u8),
                Some(&mut data_len),
            )
        };
        if status != ERROR_SUCCESS {
            break;
        }
        let value_name = String::from_utf16_lossy(&name[..name_len as usize]);
        let value_data = String::from_utf16_lossy(&data[..(data_len as usize / 2)]);
        if family_matches(&value_name, wanted) {
            // REG_SZ 的 data_len 含结尾 NUL，不去掉会拼出 "msyh.ttc\0" 这种不存在的路径。
            let file = value_data.trim_end_matches('\0').trim();
            if !file.is_empty() {
                let path = if file.contains('\\') || file.contains(':') {
                    PathBuf::from(file)
                } else {
                    fonts_dir.join(file)
                };
                if path.is_file() {
                    unsafe {
                        let _ = RegCloseKey(key);
                    }
                    return Some(path);
                }
            }
        }
        index += 1;
    }
    unsafe {
        let _ = RegCloseKey(key);
    }
    None
}

/// 注册表值名形如 Microsoft YaHei & Microsoft YaHei UI (TrueType)：
/// 去掉后缀按 & 拆开，逐段忽略大小写比较。
fn family_matches(value_name: &str, wanted: &str) -> bool {
    let trimmed = value_name.trim_end();
    let base = trimmed
        .strip_suffix("(TrueType)")
        .or_else(|| trimmed.strip_suffix("(OpenType)"))
        .unwrap_or(trimmed)
        .trim();
    base.split('&')
        .any(|part| part.trim().eq_ignore_ascii_case(wanted))
}

/// Windows 目录：WINDIR → SystemRoot → C:\\Windows。
///
/// 只认 WINDIR 是不够的：从 MSYS bash / 计划任务这类环境启动时 WINDIR 常为空，
/// 系统字体查找会静默失效（本机实测 font_family 命中不到 msyh.ttc 就是这个原因）。
fn windows_directory() -> PathBuf {
    for key in ["WINDIR", "SystemRoot"] {
        if let Some(value) = std::env::var_os(key) {
            if !value.to_string_lossy().trim().is_empty() {
                return PathBuf::from(value);
            }
        }
    }
    PathBuf::from("C:\\Windows")
}

fn fonts_directory() -> Option<PathBuf> {
    let dir = windows_directory().join("Fonts");
    dir.is_dir().then_some(dir)
}

fn open_fonts_key(access: REG_SAM_FLAGS) -> Option<HKEY> {
    let path = HSTRING::from(FONTS_KEY);
    let mut key = HKEY::default();
    let status = unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, &path, 0, access, &mut key) };
    (status == ERROR_SUCCESS).then_some(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_family_name_of_msyh_ttc() {
        let path = Path::new("C:\\Windows\\Fonts\\msyh.ttc");
        if !path.exists() {
            eprintln!("跳过：本机没有 msyh.ttc，族名解析没有真机样本可断言");
            return;
        }
        let family = family_name(path).expect("msyh.ttc 必须能解析出族名（name 表 4）");
        assert!(
            family.contains("Microsoft YaHei"),
            "msyh.ttc 族名应含 Microsoft YaHei，实得 {family:?}"
        );
    }

    #[test]
    fn parses_family_name_of_single_ttf() {
        let path = Path::new("C:\\Windows\\Fonts\\simhei.ttf");
        if !path.exists() {
            eprintln!("跳过：本机没有 simhei.ttf");
            return;
        }
        let family = family_name(path).expect("simhei.ttf 必须能解析出族名");
        assert_eq!(family, "SimHei", "simhei.ttf 的族名应为 SimHei");
    }

    #[test]
    fn rejects_garbage_bytes() {
        assert!(family_name_from_bytes(b"").is_none());
        assert!(family_name_from_bytes(b"not a font at all").is_none());
        // 头部像 sfnt，但目录越界：必须返回 None 而不是 panic。
        let mut broken = vec![0u8; 12];
        broken[4] = 0xff;
        broken[5] = 0xff;
        assert!(family_name_from_bytes(&broken).is_none());
    }

    #[test]
    fn fonts_directory_resolves_without_windir() {
        // WINDIR 在 bash/计划任务里可能为空；此时应回退 SystemRoot/C:\\Windows。
        let dir = fonts_directory().expect("Windows 字体目录必须能找到");
        assert!(
            dir.is_dir(),
            "字体目录应该是真实存在的目录：{}",
            dir.display()
        );
    }

    #[test]
    fn family_matches_registry_value_names() {
        assert!(family_matches(
            "Microsoft YaHei (TrueType)",
            "Microsoft YaHei"
        ));
        assert!(family_matches(
            "Microsoft YaHei & Microsoft YaHei UI (TrueType)",
            "microsoft yahei"
        ));
        assert!(family_matches(
            "微软雅黑 & Microsoft YaHei UI (OpenType)",
            "Microsoft YaHei UI"
        ));
        assert!(!family_matches("SimSun (TrueType)", "Microsoft YaHei"));
    }

    #[test]
    fn system_font_lookup_finds_yahei_when_present() {
        match system_font_path("Microsoft YaHei") {
            Some(path) => {
                assert!(
                    path.is_file(),
                    "注册表映射到的字体文件必须存在：{}",
                    path.display()
                );
                assert!(
                    family_name(&path).is_some(),
                    "注册表里的字体文件必须能解析出族名：{}",
                    path.display()
                );
            }
            None => eprintln!("跳过：本机 Fonts 注册表里没有 Microsoft YaHei"),
        }
    }

    #[test]
    fn resolve_falls_back_to_none_without_a_usable_font() {
        assert!(resolve("", "").is_none());
        assert!(resolve("D:\\definitely\\missing\\font.ttf", "").is_none());
    }
}
