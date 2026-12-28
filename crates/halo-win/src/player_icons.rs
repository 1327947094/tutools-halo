//! 播放器图标：从已安装播放器 exe 提取图标并解码成 RGBA。
//!
//! 对齐原版 src_py/player_icons.py 与计划 S4：图标来自用户机器上已安装播放器的
//! 可执行文件，不打包第三方 logo、不联网。
//!
//! 发现顺序：运行中进程路径 → 注册表 App Paths\<exe>（HKCU / HKLM / WOW6432Node）
//! → 开始菜单与桌面 .lnk（IShellLinkW + IPersistFile）。
//!
//! 所有入口失败都返回 None：图标只是装饰，取不到由 UI 走默认样式，本模块不 panic。

use std::ffi::c_void;
use std::path::{Path, PathBuf};

use windows::core::{Interface, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, BOOL, ERROR_SUCCESS, HWND};
use windows::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, RGBQUAD,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, STGM_READ,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
    KEY_READ, REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::{ExtractIconExW, IShellLinkW, SHDefExtractIconW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

use crate::win_util::{from_wide, pcwstr, to_wide};

/// 播放器键 → 安装后的 exe 文件名（对齐原版 PLAYER_ICON_KEYS）。
const PLAYER_EXECUTABLES: [(&str, &str); 6] = [
    ("qqmusic", "QQMusic.exe"),
    ("netease", "cloudmusic.exe"),
    ("kugou", "kugou.exe"),
    ("soda", "sodamusic.exe"),
    ("kuwo", "kwmusic.exe"),
    ("lxmusic", "lx-music-desktop.exe"),
];

/// player_icon 请求的图标边长。
const PLAYER_ICON_SIZE: u32 = 256;

/// 请求尺寸取不到时依次退的边长（原版取 256，失败退 64/48/32）。
const ICON_FALLBACK_SIZES: [u32; 3] = [64, 48, 32];

/// App Paths 的三个根，顺序即优先级。
const APP_PATHS_ROOTS: [(HKEY, &str); 3] = [
    (
        HKEY_CURRENT_USER,
        r"Software\Microsoft\Windows\CurrentVersion\App Paths",
    ),
    (
        HKEY_LOCAL_MACHINE,
        r"Software\Microsoft\Windows\CurrentVersion\App Paths",
    ),
    (
        HKEY_LOCAL_MACHINE,
        r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\App Paths",
    ),
];

/// 快捷方式扫描上限：开始菜单通常两三百个 .lnk，留足余量，也避免病态目录卡住后台线程。
const MAX_SHORTCUTS: usize = 1024;

/// 快捷方式目录递归深度上限。
const MAX_SHORTCUT_DEPTH: usize = 8;

/// 解码后的图标：rgba 是 width * height * 4 字节的 RGBA8（非预乘 alpha）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaIcon {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// 播放器键 → exe 文件名；未知键（含 demo / windows）返回 None。
///
/// 大小写不敏感、忽略首尾空格，键来自 halo-app 的 PLAYER_OPTIONS。
pub fn executable_name(key: &str) -> Option<&'static str> {
    let key = key.trim();
    PLAYER_EXECUTABLES
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .map(|(_, exe)| *exe)
}

/// 按播放器键取图标：定位 exe → 提取 256 图标（失败逐级降到 64/48/32）。
///
/// demo / windows 是占位播放器，没有 exe，返回 None 交给默认样式。
pub fn player_icon(key: &str) -> Option<RgbaIcon> {
    let exe_name = executable_name(key)?;
    let exe = find_executable(exe_name)?;
    extract_icon(&exe, PLAYER_ICON_SIZE)
}

/// 找一个已安装播放器 exe 的完整路径。
///
/// 顺序：运行中进程 → 注册表 App Paths（HKCU / HKLM / WOW6432Node）→ 开始菜单与桌面 .lnk。
/// 全部失败返回 None；找到的路径一定 is_file()。
pub fn find_executable(exe_name: &str) -> Option<PathBuf> {
    let exe_name = exe_name.trim();
    if exe_name.is_empty() {
        return None;
    }

    if let Some(path) = running_process_path(exe_name) {
        return Some(path);
    }

    for (root, base) in APP_PATHS_ROOTS {
        let subkey = format!("{base}\\{exe_name}");
        if let Some(value) = app_path_value(root, &subkey) {
            let path = PathBuf::from(value);
            if path.is_file() {
                return Some(path);
            }
        }
    }

    shortcut_target(exe_name)
}

/// 运行中进程的可执行文件路径（Toolhelp 快照 + QueryFullProcessImageNameW）。
fn running_process_path(exe_name: &str) -> Option<PathBuf> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.ok()?;
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = None;
    let mut next = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
    while next {
        if from_wide(&entry.szExeFile).eq_ignore_ascii_case(exe_name) {
            if let Some(path) = process_image_path(entry.th32ProcessID) {
                found = Some(path);
                break;
            }
        }
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        next = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
    }
    let _ = unsafe { CloseHandle(snapshot) };

    found.filter(|path| path.is_file())
}

/// 单个 pid 的映像路径；权限不足（受保护进程）时返回 None。
fn process_image_path(pid: u32) -> Option<PathBuf> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, BOOL(0), pid) }.ok()?;
    let mut buffer = [0u16; 1024];
    let mut units = buffer.len() as u32;
    let queried = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut units,
        )
    };
    let _ = unsafe { CloseHandle(process) };
    queried.ok()?;

    let text = from_wide(&buffer[..units as usize]);
    if text.is_empty() {
        None
    } else {
        Some(PathBuf::from(text))
    }
}

/// 读 App Paths\<exe> 的默认值（exe 全路径）。
fn app_path_value(root: HKEY, subkey: &str) -> Option<String> {
    let wide = to_wide(subkey);
    let mut key = HKEY::default();
    let opened = unsafe { RegOpenKeyExW(root, pcwstr(&wide), 0, KEY_READ, &mut key) };
    if opened != ERROR_SUCCESS {
        return None;
    }
    let value = read_default_string(key);
    let _ = unsafe { RegCloseKey(key) };
    value
}

/// 读注册表键的默认字符串值；非 REG_SZ / REG_EXPAND_SZ 一律不认。
fn read_default_string(key: HKEY) -> Option<String> {
    let mut kind = REG_VALUE_TYPE(0);
    let mut buffer = vec![0u16; 512];
    let mut bytes = (buffer.len() * 2) as u32;
    let status = unsafe {
        RegQueryValueExW(
            key,
            PCWSTR::null(),
            None,
            Some(&mut kind),
            Some(buffer.as_mut_ptr().cast::<u8>()),
            Some(&mut bytes),
        )
    };
    if status != ERROR_SUCCESS || (kind != REG_SZ && kind != REG_EXPAND_SZ) {
        return None;
    }

    let units = bytes as usize / 2;
    if units == 0 || units > buffer.len() {
        return None;
    }
    let text = from_wide(&buffer[..units]);
    // App Paths 的值有时带引号。
    let trimmed = text.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// 开始菜单（用户 + 公共）与桌面（用户 + 公共）四个根目录。
fn shortcut_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(appdata) = std::env::var("APPDATA") {
        roots.push(Path::new(&appdata).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Ok(program_data) = std::env::var("ProgramData") {
        roots.push(Path::new(&program_data).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        roots.push(Path::new(&profile).join("Desktop"));
    }
    if let Ok(public) = std::env::var("PUBLIC") {
        roots.push(Path::new(&public).join("Desktop"));
    }
    roots
}

/// 递归收集 .lnk（深度与数量都设上限）。
fn collect_shortcuts(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_SHORTCUT_DEPTH || out.len() >= MAX_SHORTCUTS {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= MAX_SHORTCUTS {
            return;
        }
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            collect_shortcuts(&path, depth + 1, out);
        } else if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
        {
            out.push(path);
        }
    }
}

/// 在所有快捷方式里找目标文件名等于 exe_name 的那一个。
///
/// QQ 音乐本机不在 App Paths，只有开始菜单的 QQ音乐.lnk，所以这条路径不能省。
fn shortcut_target(exe_name: &str) -> Option<PathBuf> {
    let mut shortcuts = Vec::new();
    for root in shortcut_roots() {
        collect_shortcuts(&root, 0, &mut shortcuts);
    }
    if shortcuts.is_empty() {
        return None;
    }

    let _com = ComGuard::initialize();
    for shortcut in shortcuts {
        let Some(target) = resolve_shortcut(&shortcut) else {
            continue;
        };
        let name_matches = target
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case(exe_name));
        if name_matches && target.is_file() {
            return Some(target);
        }
    }
    None
}

/// 解析一个 .lnk 的目标路径（IShellLinkW + IPersistFile）。
fn resolve_shortcut(shortcut: &Path) -> Option<PathBuf> {
    let wide = to_wide(&shortcut.to_string_lossy());
    unsafe {
        let link: IShellLinkW = CoCreateInstance(
            &ShellLink,
            None::<&windows::core::IUnknown>,
            CLSCTX_INPROC_SERVER,
        )
        .ok()?;
        let persist: IPersistFile = link.cast().ok()?;
        persist.Load(pcwstr(&wide), STGM_READ).ok()?;

        let mut buffer = [0u16; 1024];
        link.GetPath(&mut buffer, std::ptr::null_mut(), 0).ok()?;
        let target = from_wide(&buffer);
        let target = target.trim();
        if target.is_empty() {
            None
        } else {
            Some(PathBuf::from(target))
        }
    }
}

/// 提取 exe 的图标；size 取不到时逐级降低（256 → 64 → 48 → 32），最后用
/// ExtractIconExW 兜底。返回的宽高按实际资源，不强制等于 size。
pub fn extract_icon(exe: &Path, size: u32) -> Option<RgbaIcon> {
    if !exe.is_file() {
        return None;
    }
    let wide = to_wide(&exe.to_string_lossy());
    let _com = ComGuard::initialize();

    for candidate in size_ladder(size) {
        if let Some(icon) = extract_icon_at(&wide, candidate) {
            return Some(icon);
        }
    }

    // 资源组里没有可解析的图标组时，老接口通常还能拿到 32px 的那一个。
    let mut large = HICON::default();
    let count = unsafe { ExtractIconExW(pcwstr(&wide), 0, Some(&mut large), None, 1) };
    if count == 0 || large.0.is_null() {
        return None;
    }
    let icon = hicon_to_rgba(large);
    let _ = unsafe { DestroyIcon(large) };
    icon
}

/// 请求尺寸序列：[size, 64, 48, 32]（只保留比 size 小的兜底项）。
fn size_ladder(size: u32) -> Vec<u32> {
    let requested = size.max(16);
    let mut sizes = vec![requested];
    for fallback in ICON_FALLBACK_SIZES {
        if fallback < requested {
            sizes.push(fallback);
        }
    }
    sizes
}

/// 按指定边长取 HICON，调用方负责 DestroyIcon。
fn load_hicon(exe: &[u16], size: u32) -> Option<HICON> {
    let mut large = HICON::default();
    // nIconSize 低 16 位 = 大图标边长；高 16 位留 0，不要小图标。
    let _ = unsafe { SHDefExtractIconW(pcwstr(exe), 0, 0, Some(&mut large), None, size & 0xFFFF) };
    if large.0.is_null() {
        None
    } else {
        Some(large)
    }
}

/// 取一个尺寸并解码；单个尺寸失败只返回 None，不影响上层继续降级。
fn extract_icon_at(exe: &[u16], size: u32) -> Option<RgbaIcon> {
    let hicon = load_hicon(exe, size)?;
    let icon = hicon_to_rgba(hicon);
    let _ = unsafe { DestroyIcon(hicon) };
    icon
}

/// HICON → RGBA8。
///
/// GetIconInfo 交出的两个位图由 IconBitmaps 统一释放，所有提前返回都不会漏。
fn hicon_to_rgba(hicon: HICON) -> Option<RgbaIcon> {
    let mut info = ICONINFO::default();
    unsafe { GetIconInfo(hicon, &mut info).ok()? };
    let _guard = IconBitmaps(info);

    let color = info.hbmColor;
    let mask = info.hbmMask;
    let has_color = !color.0.is_null();
    let has_mask = !mask.0.is_null();

    let (width, height) = if has_color {
        bitmap_size(color)?
    } else if has_mask {
        // 纯单色图标：掩码位图高度是图标的两倍（上半 AND、下半 XOR）。
        let (width, doubled) = bitmap_size(mask)?;
        (width, doubled / 2)
    } else {
        return None;
    };
    if width <= 0 || height <= 0 || width > 1024 || height > 1024 {
        return None;
    }

    let mut rgba = if has_color {
        let bgra = dib_bits(color, width, height, 32)?;
        bgra_to_rgba(&bgra)
    } else {
        monochrome_rgba(mask, width, height)?
    };

    // 32bpp 资源经常把 alpha 全写成 0（依赖 AND mask 表示透明），这时用掩码补。
    if !has_visible_alpha(&rgba) && has_mask {
        if let Some(bits) = dib_bits(mask, width, height, 1) {
            apply_mask_alpha(&mut rgba, &bits, width);
        }
    }
    // 掩码也读不到时至少给不透明，别让 UI 画出全透明的一块。
    if !has_visible_alpha(&rgba) {
        for pixel in rgba.chunks_exact_mut(4) {
            pixel[3] = 255;
        }
    }

    Some(RgbaIcon {
        width: width as u32,
        height: height as u32,
        rgba,
    })
}

/// 位图宽高（GetObjectW 读 BITMAP）。
fn bitmap_size(hbm: HBITMAP) -> Option<(i32, i32)> {
    let mut bitmap = BITMAP::default();
    let read = unsafe {
        GetObjectW(
            HGDIOBJ(hbm.0),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bitmap as *mut BITMAP as *mut c_void),
        )
    };
    if read == 0 {
        None
    } else {
        Some((bitmap.bmWidth, bitmap.bmHeight))
    }
}

/// 用 GetDIBits 取位图原始像素：bit_count 为 32（BGRA）或 1（单色掩码）。
///
/// biHeight 传负值，得到 top-down 行序，和 RGBA 逐行对应。
fn dib_bits(hbm: HBITMAP, width: i32, height: i32, bit_count: u16) -> Option<Vec<u8>> {
    let stride = dib_stride(width, bit_count);
    let mut pixels = vec![0u8; stride * height as usize];
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: bit_count,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        bmiColors: [RGBQUAD::default()],
    };

    let screen = ScreenDc::acquire()?;
    let lines = unsafe {
        GetDIBits(
            screen.0,
            hbm,
            0,
            height as u32,
            Some(pixels.as_mut_ptr() as *mut c_void),
            &mut info,
            DIB_RGB_COLORS,
        )
    };
    if lines == 0 {
        None
    } else {
        Some(pixels)
    }
}

/// DIB 每行字节数（4 字节对齐）。
fn dib_stride(width: i32, bit_count: u16) -> usize {
    let bits = width as usize * bit_count as usize;
    bits.div_ceil(32) * 4
}

/// 纯单色图标：AND 位为 0 画黑色前景，为 1 透明。
fn monochrome_rgba(mask: HBITMAP, width: i32, height: i32) -> Option<Vec<u8>> {
    let bits = dib_bits(mask, width, height * 2, 1)?;
    let stride = dib_stride(width, 1);
    let mut rgba = vec![0u8; width as usize * height as usize * 4];
    for (index, pixel) in rgba.chunks_exact_mut(4).enumerate() {
        let x = index % width as usize;
        let y = index / width as usize;
        pixel[3] = if mask_bit(&bits, stride, x, y) {
            0
        } else {
            255
        };
    }
    Some(rgba)
}

/// 用 AND mask 给彩色像素补透明：mask 位 1 = 透出背景。
fn apply_mask_alpha(rgba: &mut [u8], bits: &[u8], width: i32) {
    let stride = dib_stride(width, 1);
    for (index, pixel) in rgba.chunks_exact_mut(4).enumerate() {
        let x = index % width as usize;
        let y = index / width as usize;
        pixel[3] = if mask_bit(bits, stride, x, y) { 0 } else { 255 };
    }
}

/// 1bpp 位图取第 (x, y) 位（最高位在左）。
fn mask_bit(bits: &[u8], stride: usize, x: usize, y: usize) -> bool {
    let index = y * stride + x / 8;
    bits.get(index)
        .is_some_and(|byte| (byte >> (7 - (x % 8))) & 1 == 1)
}

/// BGRA → RGBA（GetDIBits 给的 32bpp 是 BGRA）。
fn bgra_to_rgba(bgra: &[u8]) -> Vec<u8> {
    let mut rgba = bgra.to_vec();
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    rgba
}

/// 是否至少有 1 个不透明像素。
fn has_visible_alpha(rgba: &[u8]) -> bool {
    rgba.chunks_exact(4).any(|pixel| pixel[3] != 0)
}

/// GetIconInfo 的两个位图必须 DeleteObject；用 Drop 覆盖所有返回路径。
struct IconBitmaps(ICONINFO);

impl Drop for IconBitmaps {
    fn drop(&mut self) {
        for hbm in [self.0.hbmMask, self.0.hbmColor] {
            if !hbm.0.is_null() {
                let _ = unsafe { DeleteObject(HGDIOBJ(hbm.0)) };
            }
        }
    }
}

/// GetDIBits 用的参考 DC，用完必须 ReleaseDC。
struct ScreenDc(HDC);

impl ScreenDc {
    fn acquire() -> Option<Self> {
        let dc = unsafe { GetDC(HWND(std::ptr::null_mut())) };
        if dc.0.is_null() {
            None
        } else {
            Some(Self(dc))
        }
    }
}

impl Drop for ScreenDc {
    fn drop(&mut self) {
        let _ = unsafe { ReleaseDC(HWND(std::ptr::null_mut()), self.0) };
    }
}

/// CoInitializeEx 的配对清理：只在本线程确实初始化成功时 CoUninitialize。
struct ComGuard {
    uninitialize: bool,
}

impl ComGuard {
    fn initialize() -> Self {
        let result = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        // S_OK / S_FALSE 需要配对释放；RPC_E_CHANGED_MODE 说明本线程已被其它模式初始化，不能动引用计数。
        Self {
            uninitialize: result.is_ok(),
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.uninitialize {
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn executable_name_maps_six_players() {
        assert_eq!(executable_name("qqmusic"), Some("QQMusic.exe"));
        assert_eq!(executable_name("netease"), Some("cloudmusic.exe"));
        assert_eq!(executable_name("kugou"), Some("kugou.exe"));
        assert_eq!(executable_name("soda"), Some("sodamusic.exe"));
        assert_eq!(executable_name("kuwo"), Some("kwmusic.exe"));
        assert_eq!(executable_name("lxmusic"), Some("lx-music-desktop.exe"));
    }

    #[test]
    fn executable_name_rejects_unknown_and_placeholders() {
        assert_eq!(executable_name("demo"), None);
        assert_eq!(executable_name("windows"), None);
        assert_eq!(executable_name("spotify"), None);
        assert_eq!(executable_name(""), None);
        assert_eq!(executable_name("   "), None);
    }

    #[test]
    fn executable_name_ignores_case_and_spaces() {
        assert_eq!(executable_name(" Netease "), Some("cloudmusic.exe"));
        assert_eq!(executable_name("QQMusic"), Some("QQMusic.exe"));
    }

    #[test]
    fn size_ladder_falls_back_below_requested_size() {
        assert_eq!(size_ladder(256), vec![256, 64, 48, 32]);
        assert_eq!(size_ladder(64), vec![64, 48, 32]);
        assert_eq!(size_ladder(48), vec![48, 32]);
        assert_eq!(size_ladder(32), vec![32]);
    }

    /// 存在性守卫：本机装了网易云才断言，CI / 别的机器直接跳过。
    #[test]
    fn find_executable_locates_installed_cloudmusic() {
        let installed = Path::new(r"D:\CloudMusic\cloudmusic.exe");
        if !installed.is_file() {
            eprintln!("跳过：{} 不存在", installed.display());
            return;
        }
        let found = find_executable("cloudmusic.exe").expect("网易云已安装，应能定位到路径");
        assert!(found.is_file(), "找到的路径不存在：{}", found.display());
    }

    #[test]
    fn find_executable_returns_none_for_unknown_exe() {
        assert!(find_executable("tutools-halo-not-installed-player.exe").is_none());
    }

    /// 存在性守卫：QQ 音乐不在 App Paths，只能走 .lnk，正好验证整条发现链。
    #[test]
    fn extract_icon_from_installed_qqmusic() {
        let exe = Path::new(r"D:\QQMusic\QQMusic.exe");
        if !exe.is_file() {
            eprintln!("跳过：{} 不存在", exe.display());
            return;
        }
        let icon = extract_icon(exe, 256).expect("QQ 音乐已安装，应能提取图标");
        assert!(
            icon.width >= 16 && icon.height >= 16,
            "尺寸过小：{}x{}",
            icon.width,
            icon.height
        );
        assert_eq!(
            icon.rgba.len(),
            (icon.width * icon.height * 4) as usize,
            "RGBA 长度不匹配"
        );
        assert!(
            icon.rgba.chunks_exact(4).any(|pixel| pixel[3] != 0),
            "alpha 全 0"
        );
    }
}
