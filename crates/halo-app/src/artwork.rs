//! F07 封面管线：URL 四拒 → WinHTTP 抓取 → 解码/EXIF 方向 → 640 缩略图 → LRU 缓存 → egui 纹理。
//!
//! 设计约束（见 `docs/steps/F07-artwork.md`）：
//! - 不引 TLS crate：https 的握手交给系统 WinHTTP 栈（本机 ring/rustls 的 C 构建被环境拦）。
//! - 解码只用 `image` 的 jpeg/png 两个特性；webp 未开，按「没取到封面」处理。
//! - EXIF 只读 Orientation(0x0112)：手写 APP1/TIFF 解析，不再引 crate。
//! - 抓取、解码、缩放都在后台线程；GUI 每帧只读 `ArtworkState` 快照，绝不阻塞 tick。
//! - 封面失败**不写** `PlayerView::error`：取不到封面不影响播放状态。

use std::sync::Arc;

use crossbeam_channel::{unbounded, Receiver, Sender};
use eframe::egui;

/// 请求用的 UA（与项目版本对齐，便于对方日志里区分）。
pub const USER_AGENT: &str = "Tutools-Halo/0.1";
/// URL 字节上限。
pub const MAX_URL_BYTES: usize = 2048;
/// 单图字节上限（响应体超过即拒收，不做不完整解码）。
pub const MAX_IMAGE_BYTES: usize = 6 * 1024 * 1024;
/// 解码像素上限：压缩字节小不等于像素少（纯色巨图可压到几 KB），
/// 必须在解码器层面限宽高与分配，否则一张恶意图就能吃掉几百 MB。
/// 封面最终缩到 640，4096 已远超正常封面尺寸。场景预览共用这组数值。
pub const MAX_DECODE_WIDTH: u32 = 4096;
pub const MAX_DECODE_HEIGHT: u32 = 4096;
/// 解码分配上限（image::Limits::max_alloc）。
pub const MAX_DECODE_ALLOC_BYTES: u64 = 64 * 1024 * 1024;
/// 连接超时（毫秒）。
pub const CONNECT_TIMEOUT_MS: i32 = 3_000;
/// 接收超时（毫秒）。
pub const RECEIVE_TIMEOUT_MS: i32 = 6_000;
/// 一次抓取的总时限（含全部重定向跳）：单步超时防单次卡死，
/// 总时限防慢滴数据（每 <6 s 吐一点）把后台线程无限拖住。
pub const FETCH_TOTAL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
/// 手动跟随重定向的最大跳数，超过即报错（防重定向环）。
pub const MAX_REDIRECTS: usize = 5;
/// 缩略图最长边。
pub const THUMBNAIL_LONG_EDGE: u32 = 640;
/// LRU 条目上限。
pub const CACHE_CAPACITY: usize = 16;
/// LRU 字节上限。
pub const CACHE_MAX_BYTES: usize = 12 * 1024 * 1024;
/// GUI 侧纹理缓存张数（每张最长边 640，RGBA8 约 1.6 MB）。
pub const TEXTURE_CACHE_LIMIT: usize = 8;

// ---------------------------------------------------------------------------
// URL 四拒
// ---------------------------------------------------------------------------

/// 拒收原因：四类都不发请求。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UrlReject {
    /// 不是 http/https。
    Scheme,
    /// host 为空 / IP 字面量 / loopback / 内网短名。
    Host,
    /// 超过 2048 字节。
    Length,
    /// 带 userinfo（`user:pass@`）。
    UserInfo,
}

impl UrlReject {
    /// 直接进日志与 `ArtworkState::Failed` 的文案。
    pub fn message(self) -> &'static str {
        // 封面与场景下载共用这套校验，文案保持中性，方便日志里定位是哪条通道。
        match self {
            Self::Scheme => "地址必须是 http/https",
            Self::Host => "地址的主机不合法（空 / IP 字面量 / 本机或内网）",
            Self::Length => "地址过长（上限 2048 字节）",
            Self::UserInfo => "地址不得携带用户名或密码",
        }
    }
}

/// 通过四拒之后的 HTTP 地址（不含 fragment）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpUrl {
    pub secure: bool,
    pub host: String,
    /// 0 表示用 scheme 的默认端口。
    pub port: u16,
    /// 以 `/` 开头的路径，含查询串。
    pub path: String,
}

impl HttpUrl {
    pub fn port_or_default(&self) -> u16 {
        if self.port != 0 {
            self.port
        } else if self.secure {
            443
        } else {
            80
        }
    }
}

/// URL 四拒的唯一实现点：非 http(s)、host 不合法、过长、带 userinfo。
pub fn validate_url(raw: &str) -> Result<HttpUrl, UrlReject> {
    let raw = raw.trim();
    if raw.len() > MAX_URL_BYTES {
        return Err(UrlReject::Length);
    }
    let (scheme, rest) = raw.split_once("://").ok_or(UrlReject::Scheme)?;
    let secure = match scheme.to_ascii_lowercase().as_str() {
        "http" => false,
        "https" => true,
        _ => return Err(UrlReject::Scheme),
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.contains('@') {
        return Err(UrlReject::UserInfo);
    }
    let (host, port) = split_host_port(authority)?;
    if host.is_empty() || !is_public_hostname(host) {
        return Err(UrlReject::Host);
    }
    let mut path = &rest[authority_end..];
    if let Some(hash) = path.find('#') {
        path = &path[..hash];
    }
    let path = if path.is_empty() {
        "/".to_string()
    } else if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    Ok(HttpUrl {
        secure,
        host: host.trim_end_matches('.').to_ascii_lowercase(),
        port,
        path,
    })
}

/// 抓取通道分级：同一套 SSRF 校验，场景比封面严。
///
/// 封面 URL 来自播放器（洛雪 picUrl / 网易云 / GSMTC），场景 `resource_url`
/// 来自可替换的本地索引——两者都不可信，但场景是二进制下发设备，
/// 且官方索引全是 https 默认端口，所以场景通道只许 https:443；
/// 封面允许 http 与常见 CDN 备用端口，但任意端口（如 2375）一律拒。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchPolicy {
    Cover,
    Scene,
}

/// 按通道校验 scheme 与端口（`validate_url` 的语法四拒之外的一层）。
/// 第一跳与每一跳重定向都要过这一关。
fn check_policy(url: &HttpUrl, policy: FetchPolicy) -> Result<(), String> {
    let port = url.port_or_default();
    match policy {
        FetchPolicy::Scene => {
            if !url.secure {
                return Err(format!(
                    "场景资源地址必须是 https（拒绝 http）：{}",
                    url.host
                ));
            }
            if port != 443 {
                return Err(format!(
                    "场景资源地址端口不允许：{}:{port}（只许 443）",
                    url.host
                ));
            }
        }
        FetchPolicy::Cover => {
            if ![80, 443, 8080, 8443].contains(&port) {
                return Err(format!(
                    "封面地址端口不允许：{}:{port}（只许 80/443/8080/8443）",
                    url.host
                ));
            }
        }
    }
    Ok(())
}

/// 语法四拒 + 通道分级，一步到位。
pub fn validate_url_for(raw: &str, policy: FetchPolicy) -> Result<HttpUrl, String> {
    let url = validate_url(raw).map_err(|reject| reject.message().to_string())?;
    check_policy(&url, policy)?;
    Ok(url)
}

/// 还能不能再跟一跳：`hops_done` 是已经跟过的跳数。
#[cfg_attr(not(windows), allow(dead_code))]
fn ensure_redirect_allowed(hops_done: usize) -> Result<(), String> {
    if hops_done >= MAX_REDIRECTS {
        return Err(format!(
            "重定向次数超过上限（{MAX_REDIRECTS} 跳），疑似重定向环"
        ));
    }
    Ok(())
}

/// 把一跳重定向的 Location 解析成下一跳 URL 并完整复验。
///
/// WinHTTP 自动跟随已关闭（NEVER），每一跳都回到这里：
/// 绝对 URL / scheme-relative（`//host`）/ 根路径 / 相对路径（含 `../`）/
/// query-only 都先拼成绝对 URL，再过 `validate_url` 四拒、
/// https→http 降级检查与通道分级，任一不过即整条抓取失败。
#[cfg_attr(not(windows), allow(dead_code))]
fn resolve_redirect(
    current: &HttpUrl,
    location: &str,
    policy: FetchPolicy,
) -> Result<HttpUrl, String> {
    let location = location.trim();
    if location.is_empty() {
        return Err("重定向 Location 为空".to_string());
    }
    if location
        .chars()
        .any(|ch| ch.is_control() || ch == ' ' || ch == '\\')
    {
        return Err(format!("重定向 Location 不合法：{location}"));
    }
    // fragment 不进请求；只有 fragment 的 Location 等于跳回自己，直接拒。
    let location = location.split('#').next().unwrap_or_default();
    if location.is_empty() {
        return Err("重定向 Location 只有 fragment".to_string());
    }

    let scheme = if current.secure { "https" } else { "http" };
    let origin = if current.port == 0 {
        format!("{scheme}://{}", current.host)
    } else {
        format!("{scheme}://{}:{}", current.host, current.port)
    };

    let raw = if has_scheme_prefix(location) {
        // 绝对 URL（含 javascript: 之类无 // 的伪 scheme，交给 validate_url 拒）。
        location.to_string()
    } else if let Some(rest) = location.strip_prefix("//") {
        format!("{scheme}://{rest}")
    } else if location.starts_with('/') {
        format!("{origin}{location}")
    } else if location.starts_with('?') {
        // query-only：路径不变，只换查询串。
        let base_path = current.path.split('?').next().unwrap_or("/");
        format!("{origin}{base_path}{location}")
    } else {
        // 相对路径：以当前路径的目录为基准合并，再消解 ./ 与 ../。
        let (rel_path, query) = match location.split_once('?') {
            Some((path, query)) => (path, Some(query)),
            None => (location, None),
        };
        let base_path = current.path.split('?').next().unwrap_or("/");
        let base_dir = match base_path.rfind('/') {
            Some(index) => &base_path[..=index],
            None => "/",
        };
        let merged = normalize_path(&format!("{base_dir}{rel_path}"));
        match query {
            Some(query) => format!("{origin}{merged}?{query}"),
            None => format!("{origin}{merged}"),
        }
    };

    let next = validate_url(&raw).map_err(|reject| {
        format!(
            "重定向目标被拒：{}（Location: {location}）",
            reject.message()
        )
    })?;
    if current.secure && !next.secure {
        return Err(format!(
            "拒绝 https→http 降级重定向：{} → {}",
            current.host, next.host
        ));
    }
    check_policy(&next, policy)
        .map_err(|error| format!("重定向目标被拒：{error}（Location: {location}）"))?;
    Ok(next)
}

/// Location 是否带 scheme 前缀（`https://…` 或 `javascript:…`）。
/// 只看第一个 `/`、`?` 之前的冒号，避免把相对路径段里的冒号误判。
#[cfg_attr(not(windows), allow(dead_code))]
fn has_scheme_prefix(location: &str) -> bool {
    let head_end = location.find(['/', '?']).unwrap_or(location.len());
    let head = &location[..head_end];
    match head.split_once(':') {
        Some((scheme, _)) => {
            !scheme.is_empty()
                && scheme
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.'))
                && scheme
                    .chars()
                    .next()
                    .is_some_and(|ch| ch.is_ascii_alphabetic())
        }
        None => false,
    }
}

/// 消解路径里的 `.` / `..` 段（`..` 越过根目录时停在根）。
#[cfg_attr(not(windows), allow(dead_code))]
fn normalize_path(path: &str) -> String {
    let trailing_slash = path.ends_with('/') || path.ends_with("/.") || path.ends_with("/..");
    let mut segments: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            other => segments.push(other),
        }
    }
    let mut normalized = format!("/{}", segments.join("/"));
    if trailing_slash && !normalized.ends_with('/') {
        normalized.push('/');
    }
    normalized
}

fn split_host_port(authority: &str) -> Result<(&str, u16), UrlReject> {
    // IPv6 字面量（`[::1]`）一律拒：只接受域名。
    if authority.starts_with('[') {
        return Err(UrlReject::Host);
    }
    match authority.rsplit_once(':') {
        Some((host, port)) => {
            let port = port.parse::<u16>().map_err(|_| UrlReject::Host)?;
            Ok((host, port))
        }
        None => Ok((authority, 0)),
    }
}

/// 只接受「看起来是公网域名」的 host：拒 IP 字面量、localhost/.local、单标签短名、纯数字串。
fn is_public_hostname(host: &str) -> bool {
    let host = host.trim_end_matches('.');
    if host.is_empty() {
        return false;
    }
    if host.parse::<std::net::IpAddr>().is_ok() {
        return false;
    }
    let lowered = host.to_ascii_lowercase();
    if lowered == "localhost" || lowered.ends_with(".localhost") || lowered.ends_with(".local") {
        return false;
    }
    // 单标签主机名 = 内网短名（http://nas/cover.jpg）。
    if !host.contains('.') {
        return false;
    }
    // `127.1` 之类的非标准写法解析不成 IpAddr，这里兜底。
    if host.chars().all(|ch| ch.is_ascii_digit() || ch == '.') {
        return false;
    }
    // 域名只允许字母数字、连字符、点。
    host.chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '.')
}

// ---------------------------------------------------------------------------
// 解码：Content-Type / 魔数 / EXIF 方向 / 缩略图
// ---------------------------------------------------------------------------

/// 解码后的封面：RGBA8 + 尺寸。`Arc` 让 GUI 与 LRU 共享同一份像素。
#[derive(Clone)]
pub struct CoverImage {
    pub width: u32,
    pub height: u32,
    /// 长度恒为 `width * height * 4`。
    pub rgba: Vec<u8>,
}

impl CoverImage {
    pub fn byte_size(&self) -> usize {
        self.rgba.len()
    }
}

impl std::fmt::Debug for CoverImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CoverImage")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish()
    }
}

/// Content-Type 是否为图片；空串按非图片处理（抓取入口一律拒收，解码侧的魔数兜底只服务已放行的数据）。
pub fn is_image_content_type(content_type: &str) -> bool {
    let value = content_type.split(';').next().unwrap_or("").trim();
    !value.is_empty() && value.to_ascii_lowercase().starts_with("image/")
}

fn preferred_format(content_type: &str) -> Option<image::ImageFormat> {
    let value = content_type.split(';').next().unwrap_or("").trim();
    match value.to_ascii_lowercase().as_str() {
        "image/jpeg" | "image/jpg" | "image/pjpeg" => Some(image::ImageFormat::Jpeg),
        "image/png" => Some(image::ImageFormat::Png),
        _ => None,
    }
}

fn sniff_format(bytes: &[u8]) -> Option<image::ImageFormat> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(image::ImageFormat::Jpeg)
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(image::ImageFormat::Png)
    } else {
        None
    }
}

fn is_webp(bytes: &[u8]) -> bool {
    bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP"
}

/// 封面/预览共用的解码上限（image 0.25 的 `Limits` 是 non_exhaustive，只能改字段）。
pub fn decode_limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DECODE_WIDTH);
    limits.max_image_height = Some(MAX_DECODE_HEIGHT);
    limits.max_alloc = Some(MAX_DECODE_ALLOC_BYTES);
    limits
}

/// 封面与场景预览共用的有界解码器。
pub(crate) fn decode_limited<R: std::io::BufRead + std::io::Seek>(
    mut reader: image::ImageReader<R>,
) -> Option<image::DynamicImage> {
    reader.limits(decode_limits());
    reader.decode().ok()
}

/// 带像素/分配上限解码一份内存图片。
fn decode_with_limits(bytes: &[u8], format: image::ImageFormat) -> Option<image::DynamicImage> {
    decode_limited(image::ImageReader::with_format(
        std::io::Cursor::new(bytes),
        format,
    ))
}

/// 解码 → 转正 → 缩放。Content-Type 优先，失败再用魔数兜底（CDN 常把类型写错）。
pub fn decode_cover(bytes: &[u8], content_type: &str) -> Result<Arc<CoverImage>, String> {
    if bytes.is_empty() {
        return Err("封面数据为空".to_string());
    }
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(format!("封面超过 {MAX_IMAGE_BYTES} 字节上限"));
    }
    let candidates = [preferred_format(content_type), sniff_format(bytes)];
    let Some((image, format)) = candidates.into_iter().flatten().find_map(|candidate| {
        decode_with_limits(bytes, candidate).map(|decoded| (decoded, candidate))
    }) else {
        return Err(if is_webp(bytes) {
            "webp 封面未启用解码（只开了 jpeg/png 特性）".to_string()
        } else {
            format!(
                "无法解码封面（只支持 jpeg/png，尺寸上限 {MAX_DECODE_WIDTH}×{MAX_DECODE_HEIGHT}）"
            )
        });
    };

    let rgba = image.into_rgba8();
    let (mut width, mut height) = rgba.dimensions();
    let mut pixels = rgba.into_raw();
    if format == image::ImageFormat::Jpeg {
        let orientation = exif_orientation(bytes);
        if orientation > 1 {
            let (rotated, rotated_w, rotated_h) =
                apply_orientation(&pixels, width, height, orientation);
            pixels = rotated;
            width = rotated_w;
            height = rotated_h;
        }
    }
    let (target_w, target_h) = thumbnail_size(width, height, THUMBNAIL_LONG_EDGE);
    if (target_w, target_h) != (width, height) {
        let Some(buffer) = image::RgbaImage::from_raw(width, height, pixels) else {
            return Err("封面像素缓冲与尺寸不一致".to_string());
        };
        let scaled = image::imageops::resize(
            &buffer,
            target_w,
            target_h,
            image::imageops::FilterType::Triangle,
        );
        pixels = scaled.into_raw();
        width = target_w;
        height = target_h;
    }
    Ok(Arc::new(CoverImage {
        width,
        height,
        rgba: pixels,
    }))
}

/// 最长边缩到 `max_edge`，保持比例；本身不超过就不放大。
pub fn thumbnail_size(width: u32, height: u32, max_edge: u32) -> (u32, u32) {
    let width = width.max(1);
    let height = height.max(1);
    let longest = width.max(height);
    if max_edge == 0 || longest <= max_edge {
        return (width, height);
    }
    let scale = f64::from(max_edge) / f64::from(longest);
    let scaled_w = ((f64::from(width) * scale).round() as u32).clamp(1, max_edge);
    let scaled_h = ((f64::from(height) * scale).round() as u32).clamp(1, max_edge);
    (scaled_w, scaled_h)
}

/// 从 JPEG 的 APP1 段读 EXIF Orientation(0x0112)；没有或越界一律按 1（正常方向）。
pub fn exif_orientation(jpeg: &[u8]) -> u16 {
    if jpeg.len() < 4 || jpeg[0] != 0xFF || jpeg[1] != 0xD8 {
        return 1;
    }
    let mut index = 2usize;
    while index + 4 <= jpeg.len() {
        if jpeg[index] != 0xFF {
            return 1;
        }
        let marker = jpeg[index + 1];
        if marker == 0xFF {
            // 填充字节，继续找真正的 marker。
            index += 1;
            continue;
        }
        match marker {
            0xD8 | 0x01 | 0xD0..=0xD7 => {
                index += 2;
                continue;
            }
            // 扫描开始 / 图像结束：EXIF 只可能在它们之前。
            0xD9 | 0xDA => return 1,
            _ => {}
        }
        let length = usize::from(u16::from_be_bytes([jpeg[index + 2], jpeg[index + 3]]));
        if length < 2 || index + 2 + length > jpeg.len() {
            return 1;
        }
        let payload = &jpeg[index + 4..index + 2 + length];
        if marker == 0xE1 && payload.len() >= 6 && &payload[..6] == b"Exif\0\0" {
            if let Some(orientation) = tiff_orientation(&payload[6..]) {
                if (1..=8).contains(&orientation) {
                    return orientation;
                }
            }
        }
        index += 2 + length;
    }
    1
}

fn tiff_orientation(tiff: &[u8]) -> Option<u16> {
    let little = if tiff.starts_with(b"II") {
        true
    } else if tiff.starts_with(b"MM") {
        false
    } else {
        return None;
    };
    if read_u16(tiff, 2, little)? != 42 {
        return None;
    }
    let ifd = read_u32(tiff, 4, little)? as usize;
    let count = usize::from(read_u16(tiff, ifd, little)?);
    for entry in 0..count {
        let base = ifd + 2 + entry * 12;
        if read_u16(tiff, base, little)? != 0x0112 {
            continue;
        }
        let kind = read_u16(tiff, base + 2, little)?;
        let items = read_u32(tiff, base + 4, little)?;
        if kind != 3 || items != 1 {
            return None;
        }
        return read_u16(tiff, base + 8, little);
    }
    None
}

fn read_u16(buf: &[u8], offset: usize, little: bool) -> Option<u16> {
    let bytes: [u8; 2] = buf.get(offset..offset + 2)?.try_into().ok()?;
    Some(if little {
        u16::from_le_bytes(bytes)
    } else {
        u16::from_be_bytes(bytes)
    })
}

fn read_u32(buf: &[u8], offset: usize, little: bool) -> Option<u32> {
    let bytes: [u8; 4] = buf.get(offset..offset + 4)?.try_into().ok()?;
    Some(if little {
        u32::from_le_bytes(bytes)
    } else {
        u32::from_be_bytes(bytes)
    })
}

/// 按 EXIF Orientation（2–8）把 RGBA 像素转正；5–8 会交换宽高。
pub fn apply_orientation(
    rgba: &[u8],
    width: u32,
    height: u32,
    orientation: u16,
) -> (Vec<u8>, u32, u32) {
    if !(2..=8).contains(&orientation) || width == 0 || height == 0 {
        return (rgba.to_vec(), width, height);
    }
    let (dst_w, dst_h) = if orientation >= 5 {
        (height, width)
    } else {
        (width, height)
    };
    let mut out = vec![0u8; rgba.len()];
    for y in 0..height {
        for x in 0..width {
            let (dst_x, dst_y) = match orientation {
                2 => (width - 1 - x, y),
                3 => (width - 1 - x, height - 1 - y),
                4 => (x, height - 1 - y),
                5 => (y, x),
                6 => (height - 1 - y, x),
                7 => (height - 1 - y, width - 1 - x),
                _ => (y, width - 1 - x),
            };
            let source = ((y * width + x) * 4) as usize;
            let target = ((dst_y * dst_w + dst_x) * 4) as usize;
            out[target..target + 4].copy_from_slice(&rgba[source..source + 4]);
        }
    }
    (out, dst_w, dst_h)
}

// ---------------------------------------------------------------------------
// LRU 缓存
// ---------------------------------------------------------------------------

/// 缓存的累计计数（日志与测试都读它；条目数与字节数由 `describe` 现场取）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
    pub inserts: u64,
    /// 单图超过字节预算、没有进缓存。
    pub skipped: u64,
}

#[derive(Debug)]
struct CacheEntry {
    url: String,
    cover: Arc<CoverImage>,
    bytes: usize,
}

/// 16 项 / 12 MB 双上限的 LRU；`entries[0]` 是最近使用的一项。
#[derive(Debug)]
pub struct ArtworkCache {
    capacity: usize,
    max_bytes: usize,
    entries: Vec<CacheEntry>,
    bytes: usize,
    stats: CacheStats,
}

impl Default for ArtworkCache {
    fn default() -> Self {
        Self::new()
    }
}

impl ArtworkCache {
    pub fn new() -> Self {
        Self::with_limits(CACHE_CAPACITY, CACHE_MAX_BYTES)
    }

    /// 测试用小额度缓存；生产走 `new`。
    pub fn with_limits(capacity: usize, max_bytes: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            max_bytes,
            entries: Vec::new(),
            bytes: 0,
            stats: CacheStats::default(),
        }
    }

    /// 命中即把它挪到队首（最近使用），未命中记一次 miss。
    pub fn get(&mut self, url: &str) -> Option<Arc<CoverImage>> {
        let index = self.entries.iter().position(|entry| entry.url == url)?;
        let entry = self.entries.remove(index);
        let cover = Arc::clone(&entry.cover);
        self.entries.insert(0, entry);
        self.stats.hits += 1;
        Some(cover)
    }

    /// 同一 URL 重复插入只保留一份；超额度时从队尾淘汰。
    pub fn insert(&mut self, url: &str, cover: Arc<CoverImage>) {
        let bytes = cover.byte_size();
        self.stats.inserts += 1;
        if bytes > self.max_bytes {
            self.stats.skipped += 1;
            return;
        }
        if let Some(index) = self.entries.iter().position(|entry| entry.url == url) {
            let previous = self.entries.remove(index);
            self.bytes = self.bytes.saturating_sub(previous.bytes);
        }
        self.entries.insert(
            0,
            CacheEntry {
                url: url.to_string(),
                cover,
                bytes,
            },
        );
        self.bytes += bytes;
        while self.entries.len() > self.capacity || self.bytes > self.max_bytes {
            let Some(evicted) = self.entries.pop() else {
                break;
            };
            self.bytes = self.bytes.saturating_sub(evicted.bytes);
            self.stats.evictions += 1;
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// 留着给调用方/测试判断空缓存（生产日志走 `describe`）。
    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn stats(&self) -> CacheStats {
        self.stats
    }

    /// 一行日志：条目 / 字节 / 命中 / 淘汰。
    pub fn describe(&self) -> String {
        let stats = self.stats();
        format!(
            "封面缓存 {} 项 / {} 字节（写入 {} · 命中 {} · 未命中 {} · 淘汰 {} · 跳过 {}）",
            self.len(),
            self.bytes(),
            stats.inserts,
            stats.hits,
            stats.misses,
            stats.evictions,
            stats.skipped
        )
    }
}

// ---------------------------------------------------------------------------
// 抓取（WinHTTP；本机无 TLS crate）
// ---------------------------------------------------------------------------

/// 抓取 + 解码一次完整封面；失败返回中文原因（只进封面状态，不污染播放错误）。
pub fn fetch_cover(url: &str) -> Result<Arc<CoverImage>, String> {
    let parsed = validate_url_for(url, FetchPolicy::Cover)?;
    let (content_type, body) = fetch_bytes(&parsed)?;
    if !is_image_content_type(&content_type) {
        return Err(format!("Content-Type 不是图片：{content_type}"));
    }
    decode_cover(&body, &content_type)
}

#[cfg(windows)]
fn fetch_bytes(url: &HttpUrl) -> Result<(String, Vec<u8>), String> {
    winhttp::get(url, MAX_IMAGE_BYTES, FetchPolicy::Cover)
}

#[cfg(not(windows))]
fn fetch_bytes(_url: &HttpUrl) -> Result<(String, Vec<u8>), String> {
    Err("封面抓取只支持 Windows（WinHTTP）".to_string())
}

/// 抓一个 https 地址的原始字节（场景资源下载用，上限由调用方给）。
///
/// 与封面共用一条 WinHTTP 通道，但走更严的场景分级：只许 https:443，
/// 每一跳重定向都复验（见 `FetchPolicy::Scene`）。
#[cfg(windows)]
pub fn fetch_bytes_capped(url: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    let parsed = validate_url_for(url, FetchPolicy::Scene)?;
    let (_, body) = winhttp::get(&parsed, max_bytes, FetchPolicy::Scene)?;
    Ok(body)
}

#[cfg(not(windows))]
pub fn fetch_bytes_capped(url: &str, _max_bytes: usize) -> Result<Vec<u8>, String> {
    // 非 Windows 也先过校验：策略错误与平台不支持要能分开报。
    validate_url_for(url, FetchPolicy::Scene)?;
    Err("场景资源下载只支持 Windows（WinHTTP）".to_string())
}

#[cfg(windows)]
mod winhttp {
    //! 只用 WinHTTP 的系统栈：不引 TLS crate，也不碰 ring/rustls 的 C 构建。
    //!
    //! 重定向**手动跟随**：策略设 NEVER，每一跳的 Location 都回到
    //! `resolve_redirect` 复验（四拒 + 降级 + 通道分级）后才发下一跳，
    //! WinHTTP 自己不会把请求带去任何没验过的地方。
    use std::ffi::c_void;
    use std::time::Instant;

    use windows::core::PCWSTR;
    use windows::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
        WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
        WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS,
        WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
        WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_CONTENT_TYPE, WINHTTP_QUERY_FLAG_NUMBER,
        WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE,
    };

    use super::{
        ensure_redirect_allowed, resolve_redirect, FetchPolicy, HttpUrl, CONNECT_TIMEOUT_MS,
        FETCH_TOTAL_TIMEOUT, RECEIVE_TIMEOUT_MS, USER_AGENT,
    };

    /// WinHTTP 句柄在失败路径上也必须关；用 RAII 包一层。
    struct Handle(*mut c_void);

    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    enum Outcome {
        /// 2xx：Content-Type + 响应体。
        Response(String, Vec<u8>),
        /// 3xx：Location 头原文，交给上层复验后决定下一跳。
        Redirect(String),
    }

    pub(super) fn get(
        url: &HttpUrl,
        max_bytes: usize,
        policy: FetchPolicy,
    ) -> Result<(String, Vec<u8>), String> {
        let agent = wide(USER_AGENT);
        let session = unsafe {
            WinHttpOpen(
                PCWSTR(agent.as_ptr()),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            )
        };
        let session = Handle(non_null(session, "WinHttpOpen")?);

        // 总时限覆盖全部跳：慢滴/长重定向链都封顶在 FETCH_TOTAL_TIMEOUT。
        let deadline = Instant::now() + FETCH_TOTAL_TIMEOUT;
        let mut current = url.clone();
        let mut hops_done = 0usize;
        loop {
            check_deadline(deadline)?;
            match get_once(&session, &current, max_bytes, deadline)? {
                Outcome::Response(content_type, body) => return Ok((content_type, body)),
                Outcome::Redirect(location) => {
                    ensure_redirect_allowed(hops_done)?;
                    current = resolve_redirect(&current, &location, policy)?;
                    hops_done += 1;
                }
            }
        }
    }

    /// 发一跳请求：2xx 读完响应体，3xx 只取 Location 不读体。
    fn get_once(
        session: &Handle,
        url: &HttpUrl,
        max_bytes: usize,
        deadline: Instant,
    ) -> Result<Outcome, String> {
        set_timeouts(session, deadline)?;

        let host = wide(&url.host);
        let connection =
            unsafe { WinHttpConnect(session.0, PCWSTR(host.as_ptr()), url.port_or_default(), 0) };
        let connection = Handle(non_null(connection, "WinHttpConnect")?);

        let verb = wide("GET");
        let path = wide(&url.path);
        let flags = if url.secure {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let request = unsafe {
            WinHttpOpenRequest(
                connection.0,
                PCWSTR(verb.as_ptr()),
                PCWSTR(path.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                flags,
            )
        };
        let request = Handle(non_null(request, "WinHttpOpenRequest")?);

        // 关掉自动跟随：重定向目标必须先过 resolve_redirect 复验。
        let policy = WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_le_bytes();
        unsafe {
            WinHttpSetOption(
                Some(request.0 as *const c_void),
                WINHTTP_OPTION_REDIRECT_POLICY,
                Some(&policy),
            )
        }
        .map_err(|error| format!("WinHttpSetOption 失败：{error}"))?;

        unsafe { WinHttpSendRequest(request.0, None, None, 0, 0, 0) }
            .map_err(|error| format!("WinHttpSendRequest 失败：{error}"))?;
        unsafe { WinHttpReceiveResponse(request.0, std::ptr::null_mut()) }
            .map_err(|error| format!("WinHttpReceiveResponse 失败：{error}"))?;
        check_deadline(deadline)?;

        let status = query_number(request.0, WINHTTP_QUERY_STATUS_CODE).unwrap_or(0);
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let location = query_text(request.0, WINHTTP_QUERY_LOCATION)
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| format!("HTTP {status} 重定向缺少 Location 头"))?;
            return Ok(Outcome::Redirect(location));
        }
        if !(200..300).contains(&status) {
            return Err(format!("HTTP 状态码 {status}"));
        }
        if let Some(length) = query_number(request.0, WINHTTP_QUERY_CONTENT_LENGTH) {
            if length as usize > max_bytes {
                return Err(format!("响应超过 {max_bytes} 字节上限"));
            }
        }
        let content_type = query_text(request.0, WINHTTP_QUERY_CONTENT_TYPE).unwrap_or_default();

        let mut body = Vec::new();
        loop {
            check_deadline(deadline)?;
            let mut available = 0u32;
            unsafe { WinHttpQueryDataAvailable(request.0, &mut available) }
                .map_err(|error| format!("WinHttpQueryDataAvailable 失败：{error}"))?;
            if available == 0 {
                break;
            }
            let chunk = available.min(64 * 1024);
            let mut buffer = vec![0u8; chunk as usize];
            let mut read = 0u32;
            unsafe { WinHttpReadData(request.0, buffer.as_mut_ptr().cast(), chunk, &mut read) }
                .map_err(|error| format!("WinHttpReadData 失败：{error}"))?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&buffer[..read as usize]);
            if body.len() > max_bytes {
                return Err(format!("响应超过 {max_bytes} 字节上限"));
            }
        }
        Ok(Outcome::Response(content_type, body))
    }

    fn check_deadline(deadline: Instant) -> Result<(), String> {
        if Instant::now() >= deadline {
            return Err(format!(
                "下载总超时（{} 秒上限，含重定向）",
                FETCH_TOTAL_TIMEOUT.as_secs()
            ));
        }
        Ok(())
    }

    /// 单步超时保留，但每跳按总时限剩余量收紧，避免最后一跳再拖满 6 s。
    fn set_timeouts(session: &Handle, deadline: Instant) -> Result<(), String> {
        let remaining_ms = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .clamp(1, i32::MAX as u128) as i32;
        unsafe {
            WinHttpSetTimeouts(
                session.0,
                CONNECT_TIMEOUT_MS.min(remaining_ms),
                CONNECT_TIMEOUT_MS.min(remaining_ms),
                CONNECT_TIMEOUT_MS.min(remaining_ms),
                RECEIVE_TIMEOUT_MS.min(remaining_ms),
            )
        }
        .map_err(|error| format!("WinHttpSetTimeouts 失败：{error}"))
    }

    fn non_null(handle: *mut c_void, label: &str) -> Result<*mut c_void, String> {
        if handle.is_null() {
            Err(format!("{label} 失败"))
        } else {
            Ok(handle)
        }
    }

    fn query_number(request: *mut c_void, header: u32) -> Option<u32> {
        let mut value = 0u32;
        let mut length = std::mem::size_of::<u32>() as u32;
        unsafe {
            WinHttpQueryHeaders(
                request,
                header | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut value as *mut u32 as *mut c_void),
                &mut length,
                std::ptr::null_mut(),
            )
        }
        .ok()
        .map(|()| value)
    }

    fn query_text(request: *mut c_void, header: u32) -> Option<String> {
        // 先探长度再分配：Location 可能是几百字节的签名 URL，
        // 固定小缓冲会截断甚至整头取不到。
        let mut length = 0u32;
        let _ = unsafe {
            WinHttpQueryHeaders(
                request,
                header,
                PCWSTR::null(),
                None,
                &mut length,
                std::ptr::null_mut(),
            )
        };
        if length == 0 {
            return None;
        }
        let mut buffer = vec![0u16; (length as usize).div_ceil(2) + 1];
        let mut buffer_bytes = (buffer.len() * 2) as u32;
        unsafe {
            WinHttpQueryHeaders(
                request,
                header,
                PCWSTR::null(),
                Some(buffer.as_mut_ptr().cast()),
                &mut buffer_bytes,
                std::ptr::null_mut(),
            )
        }
        .ok()?;
        let chars = (buffer_bytes as usize / 2).min(buffer.len());
        let text = String::from_utf16_lossy(&buffer[..chars]);
        Some(text.trim_end_matches('\0').to_string())
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }
}

// ---------------------------------------------------------------------------
// 播放器线程侧的异步加载器
// ---------------------------------------------------------------------------

/// GUI 每帧读的封面状态。`Ready` 里是 `Arc`，克隆很便宜。
#[derive(Debug, Clone, Default)]
pub enum ArtworkState {
    /// 没有封面地址。
    #[default]
    None,
    /// 已发起后台抓取，结果还没回来。
    Loading,
    Ready(Arc<CoverImage>),
    /// 抓取/解码失败的原因（只用于界面提示，不进播放错误）。
    Failed(String),
}

impl ArtworkState {
    pub fn cover(&self) -> Option<&Arc<CoverImage>> {
        match self {
            Self::Ready(cover) => Some(cover),
            _ => None,
        }
    }
}

struct FetchOutcome {
    generation: u64,
    url: String,
    result: Result<Arc<CoverImage>, String>,
}

/// 播放器工作线程持有的加载器：URL 变化时开一条后台线程，结果用 generation 过滤。
pub struct ArtworkLoader {
    cache: ArtworkCache,
    sender: Sender<FetchOutcome>,
    receiver: Receiver<FetchOutcome>,
    generation: u64,
    url: String,
    state: ArtworkState,
}

impl Default for ArtworkLoader {
    fn default() -> Self {
        Self::new()
    }
}

impl ArtworkLoader {
    pub fn new() -> Self {
        let (sender, receiver) = unbounded();
        Self {
            cache: ArtworkCache::new(),
            sender,
            receiver,
            generation: 0,
            url: String::new(),
            state: ArtworkState::None,
        }
    }

    /// 每个 tick 调一次：URL 变了才动作；命中缓存立即 Ready，否则开线程（立刻返回）。
    pub fn sync(&mut self, url: &str) {
        self.start(url, None, None);
    }

    /// 播放器直接给了封面字节（GSMTC 缩略图）：键变了才解码一次，仍然在后台线程做。
    pub fn sync_bytes(&mut self, key: &str, bytes: Arc<[u8]>) {
        self.start(key, Some(bytes), None);
    }

    pub fn sync_file(&mut self, path: &str) {
        if path.is_empty() {
            self.sync("");
        } else {
            self.start(&format!("local:{path}"), None, Some(path));
        }
    }

    fn start(&mut self, key: &str, bytes: Option<Arc<[u8]>>, file: Option<&str>) {
        if self.url == key {
            return;
        }
        self.url = key.to_string();
        self.generation = self.generation.wrapping_add(1);
        if key.is_empty() {
            self.state = ArtworkState::None;
            return;
        }
        if let Some(cover) = self.cache.get(key) {
            self.state = ArtworkState::Ready(cover);
            return;
        }
        if bytes.is_none() && file.is_none() {
            if let Err(message) = validate_url_for(key, FetchPolicy::Cover) {
                self.state = ArtworkState::Failed(message);
                return;
            }
        }
        self.state = ArtworkState::Loading;
        let generation = self.generation;
        let target = key.to_string();
        let file = file.map(str::to_owned);
        let sender = self.sender.clone();
        let spawned = std::thread::Builder::new()
            .name("halo-artwork".to_string())
            .spawn(move || {
                let result = match (bytes, file) {
                    (Some(bytes), _) => decode_cover(&bytes, ""),
                    (_, Some(path)) => load_local_cover(&path),
                    _ => fetch_cover(&target),
                };
                // 播放器线程退出后没人收，直接丢。
                let _ = sender.send(FetchOutcome {
                    generation,
                    url: target,
                    result,
                });
            });
        if spawned.is_err() {
            self.state = ArtworkState::Failed("封面线程启动失败".to_string());
        }
    }

    /// 非阻塞收结果；过期 generation 直接丢弃（同一 URL 不会被重复下载）。
    pub fn poll(&mut self) {
        while let Ok(outcome) = self.receiver.try_recv() {
            if outcome.generation != self.generation || outcome.url != self.url {
                continue;
            }
            let url = outcome.url;
            match outcome.result {
                Ok(cover) => {
                    log::info!("封面就绪 {url}");
                    log::debug!("封面尺寸 {}x{}", cover.width, cover.height);
                    self.cache.insert(&url, Arc::clone(&cover));
                    self.state = ArtworkState::Ready(cover);
                    log::debug!("{}", self.cache.describe());
                }
                Err(message) => {
                    log::info!("封面未取到 {url}：{message}");
                    self.state = ArtworkState::Failed(message);
                }
            }
        }
    }

    pub fn state(&self) -> &ArtworkState {
        &self.state
    }

    /// 当前封面的标识：有 URL 时是 URL，播放器直接给字节时是曲目键。
    /// GUI 用它做纹理缓存键，所以「有封面但没 URL」也必须非空。
    pub fn key(&self) -> &str {
        &self.url
    }
}

// ---------------------------------------------------------------------------
// GUI：纹理缓存 + 封面/占位
// ---------------------------------------------------------------------------

fn texture_key(url: &str) -> egui::Id {
    egui::Id::new(("halo-artwork-texture", url))
}

fn texture_order_key() -> egui::Id {
    egui::Id::new("halo-artwork-texture-order")
}

/// 按 URL 缓存 `TextureHandle`：同一封面只上传一次，换曲时不重复建纹理。
fn texture_for(ctx: &egui::Context, url: &str, cover: &CoverImage) -> egui::TextureHandle {
    let key = texture_key(url);
    if let Some(handle) = ctx.data_mut(|data| data.get_temp::<egui::TextureHandle>(key)) {
        return handle;
    }
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [cover.width as usize, cover.height as usize],
        &cover.rgba,
    );
    let handle = ctx.load_texture(
        format!("halo-artwork:{url}"),
        image,
        egui::TextureOptions::LINEAR,
    );
    let stored = handle.clone();
    ctx.data_mut(|data| {
        data.insert_temp(key, stored);
        let mut order = data
            .get_temp::<Vec<String>>(texture_order_key())
            .unwrap_or_default();
        order.retain(|entry| entry != url);
        order.push(url.to_string());
        while order.len() > TEXTURE_CACHE_LIMIT {
            let oldest = order.remove(0);
            data.remove::<egui::TextureHandle>(texture_key(&oldest));
        }
        data.insert_temp(texture_order_key(), order);
    });
    handle
}

/// 在当前位置画 `size` 见方的封面：有图就贴（圆角 10），否则画 ♪ 占位。
pub fn cover(ui: &mut egui::Ui, size: f32, artwork_url: &str, state: &ArtworkState) {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let rounding = egui::Rounding::same(crate::ui::theme::CONTROL_RADIUS);
    if let Some(cover) = state.cover() {
        if !artwork_url.is_empty() {
            let texture = texture_for(ui.ctx(), artwork_url, cover);
            let image = egui::Image::from_texture(egui::load::SizedTexture::from_handle(&texture))
                .fit_to_exact_size(rect.size())
                .rounding(rounding);
            image.paint_at(ui, rect);
            ui.painter()
                .rect_stroke(rect, rounding, crate::ui::theme::hairline());
            return;
        }
    }
    placeholder(ui, rect, rounding);
    // 失败原因只做悬停提示：封面问题不影响播放状态。
    if let ArtworkState::Failed(message) = state {
        response.on_hover_text(message.as_str());
    }
}

/// 带播放器徽标的封面：有图时在左下角叠一个播放器图标，没图时用播放器图标当默认封面。
///
/// 图标来自用户机器上已安装的播放器（halo-win::player_icons），取不到就画默认音符。
pub fn cover_with_badge(
    ui: &mut egui::Ui,
    size: f32,
    artwork_url: &str,
    state: &ArtworkState,
    player_key: &str,
    player_label: &str,
) {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let rounding = egui::Rounding::same(crate::ui::theme::CONTROL_RADIUS);
    if let Some(cover) = state.cover() {
        if !artwork_url.is_empty() {
            let texture = texture_for(ui.ctx(), artwork_url, cover);
            let image = egui::Image::from_texture(egui::load::SizedTexture::from_handle(&texture))
                .fit_to_exact_size(rect.size())
                .rounding(rounding);
            image.paint_at(ui, rect);
            ui.painter()
                .rect_stroke(rect, rounding, crate::ui::theme::hairline());
            draw_player_badge(ui, rect, player_key);
            if let ArtworkState::Failed(message) = state {
                response.on_hover_text(message.as_str());
            }
            return;
        }
    }

    let painter = ui.painter();
    painter.rect_filled(rect, rounding, crate::ui::theme::colors::RAISED);
    painter.rect_stroke(rect, rounding, crate::ui::theme::hairline());
    let icon_side = (size * 0.40).clamp(28.0, 96.0);
    let icon_rect = egui::Rect::from_center_size(
        rect.center() + egui::vec2(0.0, if size >= 96.0 { -8.0 } else { 0.0 }),
        egui::vec2(icon_side, icon_side),
    );
    if !crate::player_icons::paint_icon_at(ui, player_key, icon_rect) {
        crate::player_icons::paint_note(
            painter,
            icon_rect.center(),
            size * 0.30,
            crate::ui::theme::colors::MUTED,
        );
    }
    if size >= 96.0 && !player_label.is_empty() {
        painter.text(
            egui::pos2(rect.center().x, icon_rect.bottom() + 8.0),
            egui::Align2::CENTER_TOP,
            player_label,
            crate::ui::theme::body(13.0),
            crate::ui::theme::colors::SOFT,
        );
    }
    if let ArtworkState::Failed(message) = state {
        response.on_hover_text(message.as_str());
    }
}

/// 封面左下角的播放器徽标（22-40 px，圆角深底 + 图标）。
fn draw_player_badge(ui: &egui::Ui, cover: egui::Rect, player_key: &str) {
    let side = (cover.width() * 0.22).clamp(22.0, 40.0);
    let rect = egui::Rect::from_min_size(
        egui::pos2(cover.left() + 6.0, cover.bottom() - side - 6.0),
        egui::vec2(side, side),
    );
    let rounding = egui::Rounding::same(8.0);
    ui.painter().rect_filled(
        rect,
        rounding,
        crate::ui::theme::colors::with_alpha(crate::ui::theme::colors::INK, 232),
    );
    ui.painter()
        .rect_stroke(rect, rounding, crate::ui::theme::hairline());
    let inset = rect.shrink(4.0);
    if !crate::player_icons::paint_icon_at(ui, player_key, inset) {
        crate::player_icons::paint_note(
            ui.painter(),
            rect.center(),
            side * 0.52,
            crate::ui::theme::colors::SOFT,
        );
    }
}

fn placeholder(ui: &egui::Ui, rect: egui::Rect, rounding: egui::Rounding) {
    let painter = ui.painter();
    painter.rect_filled(rect, rounding, crate::ui::theme::colors::RAISED);
    painter.rect_stroke(rect, rounding, crate::ui::theme::hairline());
    // 大卡（132px）带一行空态文案；56px 的小封面只留音符，避免文字挤成一团。
    let size = rect.height();
    let glyph_offset = if size >= 96.0 { -8.0 } else { 0.0 };
    crate::player_icons::paint_note(
        painter,
        rect.center() + egui::vec2(0.0, glyph_offset),
        (size * 0.34).clamp(18.0, 52.0),
        crate::ui::theme::colors::MUTED,
    );
    if size >= 96.0 {
        painter.text(
            rect.center() + egui::vec2(0.0, 22.0),
            egui::Align2::CENTER_CENTER,
            "暂无封面",
            crate::ui::theme::body(12.0),
            crate::ui::theme::colors::MUTED,
        );
    }
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn cover_of(width: u32, height: u32) -> Arc<CoverImage> {
        Arc::new(CoverImage {
            width,
            height,
            rgba: vec![0u8; (width * height * 4) as usize],
        })
    }

    // ---- URL 四拒 ----

    #[test]
    fn rejects_non_http_scheme() {
        assert_eq!(
            validate_url("ftp://example.com/a.jpg"),
            Err(UrlReject::Scheme)
        );
        assert_eq!(validate_url("file:///c:/a.jpg"), Err(UrlReject::Scheme));
        assert_eq!(validate_url("example.com/a.jpg"), Err(UrlReject::Scheme));
        assert_eq!(
            validate_url("javascript://example.com/a.png"),
            Err(UrlReject::Scheme)
        );
    }

    #[test]
    fn rejects_ip_and_local_hosts() {
        for url in [
            "http://127.0.0.1/a.jpg",
            "https://192.168.1.10:8443/a.jpg",
            "http://10.0.0.5/a.jpg",
            "http://[::1]/a.jpg",
            "http://localhost/a.jpg",
            "http://nas/cover.jpg",
            "http://127.1/a.jpg",
            "http:///a.jpg",
        ] {
            assert_eq!(validate_url(url), Err(UrlReject::Host), "{url}");
        }
    }

    #[test]
    fn rejects_overlong_url() {
        let url = format!("https://example.com/{}", "a".repeat(MAX_URL_BYTES));
        assert!(url.len() > MAX_URL_BYTES);
        assert_eq!(validate_url(&url), Err(UrlReject::Length));
    }

    #[test]
    fn rejects_userinfo() {
        assert_eq!(
            validate_url("https://user:pass@example.com/a.jpg"),
            Err(UrlReject::UserInfo)
        );
        assert_eq!(
            validate_url("https://token@example.com/a.jpg"),
            Err(UrlReject::UserInfo)
        );
    }

    #[test]
    fn accepts_plain_http_urls() {
        let parsed = validate_url("https://p1.music.126.net/abc/cover.jpg?param=200y200").unwrap();
        assert!(parsed.secure);
        assert_eq!(parsed.host, "p1.music.126.net");
        assert_eq!(parsed.port_or_default(), 443);
        assert_eq!(parsed.path, "/abc/cover.jpg?param=200y200");

        let parsed = validate_url("http://img.example.com:8080/c.png#frag").unwrap();
        assert!(!parsed.secure);
        assert_eq!(parsed.port_or_default(), 8080);
        assert_eq!(parsed.path, "/c.png");

        // 没有路径时补 "/"，fragment 不进入请求。
        let parsed = validate_url("https://example.com").unwrap();
        assert_eq!(parsed.path, "/");
    }

    // ---- 通道分级 ----

    #[test]
    fn cover_policy_allows_common_ports_only() {
        for url in [
            "http://img.example.com/a.jpg",
            "https://img.example.com/a.jpg",
            "http://img.example.com:8080/a.jpg",
            "https://img.example.com:8443/a.jpg",
        ] {
            assert!(validate_url_for(url, FetchPolicy::Cover).is_ok(), "{url}");
        }
        let error =
            validate_url_for("https://img.example.com:2375/a.jpg", FetchPolicy::Cover).unwrap_err();
        assert!(error.contains("端口不允许"), "{error}");
    }

    #[test]
    fn scene_policy_requires_https_443() {
        assert!(validate_url_for("https://oss.example.com/scene.bin", FetchPolicy::Scene).is_ok());
        assert!(
            validate_url_for("https://oss.example.com:443/scene.bin", FetchPolicy::Scene).is_ok()
        );
        let error =
            validate_url_for("http://oss.example.com/scene.bin", FetchPolicy::Scene).unwrap_err();
        assert!(error.contains("必须是 https"), "{error}");
        let error = validate_url_for("https://oss.example.com:8443/scene.bin", FetchPolicy::Scene)
            .unwrap_err();
        assert!(error.contains("端口不允许"), "{error}");
    }

    // ---- 重定向逐跳复验 ----

    fn redirect_base() -> HttpUrl {
        validate_url("https://cdn.example.com/a/b/cover.jpg?x=1").unwrap()
    }

    #[test]
    fn redirect_resolves_relative_locations() {
        let base = redirect_base();
        let cases = [
            ("other.jpg", "/a/b/other.jpg"),
            ("./same.jpg", "/a/b/same.jpg"),
            ("../up.jpg", "/a/up.jpg"),
            ("../../root.jpg", "/root.jpg"),
            ("sub/", "/a/b/sub/"),
            ("/abs.jpg?y=2", "/abs.jpg?y=2"),
            ("?page=2", "/a/b/cover.jpg?page=2"),
            ("other.jpg?z=3#frag", "/a/b/other.jpg?z=3"),
        ];
        for (location, expected_path) in cases {
            let next = resolve_redirect(&base, location, FetchPolicy::Cover).unwrap();
            assert!(next.secure, "{location}");
            assert_eq!(next.host, "cdn.example.com", "{location}");
            assert_eq!(next.path, expected_path, "{location}");
        }
    }

    #[test]
    fn redirect_resolves_absolute_and_scheme_relative() {
        let base = redirect_base();
        let next =
            resolve_redirect(&base, "https://other.example.com/x.jpg", FetchPolicy::Cover).unwrap();
        assert_eq!(next.host, "other.example.com");
        assert_eq!(next.path, "/x.jpg");

        // scheme-relative 继承当前 scheme（https 不降级）。
        let next =
            resolve_redirect(&base, "//other.example.com/x.jpg", FetchPolicy::Cover).unwrap();
        assert!(next.secure);
        assert_eq!(next.host, "other.example.com");
    }

    #[test]
    fn redirect_rejects_downgrade_and_bad_targets() {
        let base = redirect_base();
        let error = resolve_redirect(&base, "http://cdn.example.com/a.jpg", FetchPolicy::Cover)
            .unwrap_err();
        assert!(error.contains("降级"), "{error}");

        for location in [
            "https://127.0.0.1:2375/v1.24/containers/json",
            "//localhost/admin",
            "https://cdn.example.com:2375/a.jpg",
            "javascript:alert(1)",
            "file:///c:/a.jpg",
            "",
            "#only-fragment",
        ] {
            let error = resolve_redirect(&base, location, FetchPolicy::Cover).unwrap_err();
            assert!(
                error.contains("被拒") || error.contains("Location"),
                "{location}: {error}"
            );
        }
    }

    #[test]
    fn redirect_scene_policy_applies_to_every_hop() {
        let base = validate_url("https://oss.example.com/scene.bin").unwrap();
        assert!(resolve_redirect(
            &base,
            "https://oss2.example.com/scene.bin",
            FetchPolicy::Scene
        )
        .is_ok());
        let error = resolve_redirect(
            &base,
            "https://oss2.example.com:8443/scene.bin",
            FetchPolicy::Scene,
        )
        .unwrap_err();
        assert!(error.contains("端口不允许"), "{error}");
    }

    #[test]
    fn redirect_hop_limit_is_enforced() {
        assert!(ensure_redirect_allowed(0).is_ok());
        assert!(ensure_redirect_allowed(MAX_REDIRECTS - 1).is_ok());
        let error = ensure_redirect_allowed(MAX_REDIRECTS).unwrap_err();
        assert!(error.contains("超过上限"), "{error}");
    }

    // ---- LRU ----

    #[test]
    fn lru_evicts_oldest_entry() {
        let mut cache = ArtworkCache::with_limits(3, CACHE_MAX_BYTES);
        cache.insert("a", cover_of(2, 2));
        cache.insert("b", cover_of(2, 2));
        cache.insert("c", cover_of(2, 2));
        cache.insert("d", cover_of(2, 2));
        assert_eq!(cache.len(), 3);
        assert!(cache.get("a").is_none(), "最旧的 a 应被淘汰");
        assert!(cache.get("d").is_some());
        assert_eq!(cache.stats().evictions, 1);
    }

    #[test]
    fn lru_keeps_recently_used_entry() {
        let mut cache = ArtworkCache::with_limits(3, CACHE_MAX_BYTES);
        cache.insert("a", cover_of(2, 2));
        cache.insert("b", cover_of(2, 2));
        cache.insert("c", cover_of(2, 2));
        assert!(cache.get("a").is_some(), "命中后 a 变成最近使用");
        cache.insert("d", cover_of(2, 2));
        assert!(cache.get("a").is_some(), "a 被 get 过，不该淘汰");
        assert!(cache.get("b").is_none(), "b 变成最旧，应淘汰");
        assert_eq!(cache.len(), 3);
    }

    #[test]
    fn lru_respects_byte_budget() {
        let one_mib = (512 * 512 * 4) as usize;
        let mut cache = ArtworkCache::with_limits(16, 2 * one_mib);
        for url in ["a", "b", "c"] {
            cache.insert(url, cover_of(512, 512));
        }
        assert_eq!(cache.bytes(), 2 * one_mib);
        assert_eq!(cache.len(), 2);
        assert!(cache.get("a").is_none(), "字节超额时也从最旧的淘汰");
        assert!(cache.get("c").is_some());
    }

    #[test]
    fn lru_deduplicates_same_url() {
        let mut cache = ArtworkCache::with_limits(16, CACHE_MAX_BYTES);
        cache.insert("a", cover_of(4, 4));
        cache.insert("a", cover_of(4, 4));
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.bytes(), 4 * 4 * 4);
        assert_eq!(cache.stats().inserts, 2);
        assert_eq!(cache.stats().evictions, 0);
    }

    // ---- EXIF ----

    fn exif_jpeg(orientation: u16) -> Vec<u8> {
        // TIFF（小端）：头 8 字节 + IFD0（1 项 12 字节）+ 下一个 IFD 偏移。
        let mut tiff = Vec::new();
        tiff.extend_from_slice(b"II");
        tiff.extend_from_slice(&42u16.to_le_bytes());
        tiff.extend_from_slice(&8u32.to_le_bytes());
        tiff.extend_from_slice(&1u16.to_le_bytes());
        tiff.extend_from_slice(&0x0112u16.to_le_bytes());
        tiff.extend_from_slice(&3u16.to_le_bytes());
        tiff.extend_from_slice(&1u32.to_le_bytes());
        tiff.extend_from_slice(&orientation.to_le_bytes());
        tiff.extend_from_slice(&[0, 0]);
        tiff.extend_from_slice(&0u32.to_le_bytes());

        let mut payload = Vec::new();
        payload.extend_from_slice(b"Exif\0\0");
        payload.extend_from_slice(&tiff);

        let mut jpeg = Vec::new();
        jpeg.extend_from_slice(&[0xFF, 0xD8]);
        jpeg.extend_from_slice(&[0xFF, 0xE1]);
        jpeg.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
        jpeg.extend_from_slice(&payload);
        jpeg.extend_from_slice(&[0xFF, 0xD9]);
        jpeg
    }

    #[test]
    fn exif_orientation_reads_app1() {
        assert_eq!(exif_orientation(&exif_jpeg(6)), 6);
        assert_eq!(exif_orientation(&exif_jpeg(3)), 3);
        assert_eq!(exif_orientation(&exif_jpeg(8)), 8);
    }

    #[test]
    fn exif_orientation_defaults_without_app1() {
        assert_eq!(exif_orientation(&[0xFF, 0xD8, 0xFF, 0xD9]), 1);
        assert_eq!(exif_orientation(&[]), 1);
        assert_eq!(exif_orientation(&[0x00, 0x01, 0x02, 0x03]), 1);
        // 截断的 APP1 不得 panic。
        let mut broken = exif_jpeg(6);
        broken.truncate(broken.len() - 8);
        let _ = exif_orientation(&broken);
    }

    // ---- 方向 / 缩放 ----

    #[test]
    fn orientation_rotates_pixels() {
        // A B   →   C A   （orientation 6 = 顺时针 90°）
        // C D       D B
        let pixels: [[u8; 4]; 4] = [
            [255, 0, 0, 255],
            [0, 255, 0, 255],
            [0, 0, 255, 255],
            [255, 255, 255, 255],
        ];
        let source: Vec<u8> = pixels.iter().flatten().copied().collect();
        let (rotated, width, height) = apply_orientation(&source, 2, 2, 6);
        assert_eq!((width, height), (2, 2));
        let expected: Vec<u8> = [pixels[2], pixels[0], pixels[3], pixels[1]]
            .iter()
            .flatten()
            .copied()
            .collect();
        assert_eq!(rotated, expected);

        // orientation 3 是 180°。
        let (flipped, width, height) = apply_orientation(&source, 2, 2, 3);
        assert_eq!((width, height), (2, 2));
        let expected: Vec<u8> = [pixels[3], pixels[2], pixels[1], pixels[0]]
            .iter()
            .flatten()
            .copied()
            .collect();
        assert_eq!(flipped, expected);

        // orientation 1 原样返回。
        let (same, width, height) = apply_orientation(&source, 2, 2, 1);
        assert_eq!((width, height), (2, 2));
        assert_eq!(same, source);
    }

    #[test]
    fn thumbnail_keeps_aspect_ratio() {
        assert_eq!(thumbnail_size(1280, 800, THUMBNAIL_LONG_EDGE), (640, 400));
        assert_eq!(thumbnail_size(800, 1280, THUMBNAIL_LONG_EDGE), (400, 640));
        assert_eq!(thumbnail_size(300, 200, THUMBNAIL_LONG_EDGE), (300, 200));
        assert_eq!(thumbnail_size(0, 0, THUMBNAIL_LONG_EDGE), (1, 1));
    }

    // ---- 解码 ----

    #[test]
    fn content_type_gate() {
        assert!(is_image_content_type("image/jpeg"));
        assert!(is_image_content_type("image/png; charset=binary"));
        assert!(!is_image_content_type("text/html"));
        assert!(!is_image_content_type("application/octet-stream"));
        assert!(!is_image_content_type(""));
        assert_eq!(
            preferred_format("image/jpeg; charset=binary"),
            Some(image::ImageFormat::Jpeg)
        );
        assert_eq!(preferred_format("image/webp"), None);
    }

    #[test]
    fn decode_rejects_oversized_payload() {
        let bytes = vec![0u8; MAX_IMAGE_BYTES + 1];
        let error = decode_cover(&bytes, "image/jpeg").unwrap_err();
        assert!(error.contains("上限"), "{error}");
    }

    #[test]
    fn decode_rejects_oversized_dimensions() {
        // 压缩后很小、像素却超限的图必须在解码层被拒，而不是解完再缩。
        for (width, height) in [(MAX_DECODE_WIDTH + 1, 1), (1, MAX_DECODE_HEIGHT + 1)] {
            let source = image::RgbaImage::from_pixel(width, height, image::Rgba([0, 0, 0, 255]));
            let mut bytes = Vec::new();
            image::DynamicImage::ImageRgba8(source)
                .write_to(
                    &mut std::io::Cursor::new(&mut bytes),
                    image::ImageFormat::Png,
                )
                .unwrap();
            assert!(bytes.len() < MAX_IMAGE_BYTES, "用例应只触发像素上限");
            let error = decode_cover(&bytes, "image/png").unwrap_err();
            assert!(error.contains("上限"), "{width}x{height}: {error}");
        }
    }

    #[test]
    fn decode_png_and_scale() {
        let source = image::RgbaImage::from_pixel(1280, 800, image::Rgba([10, 20, 30, 255]));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(source)
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        let cover = decode_cover(&bytes, "image/png").unwrap();
        assert_eq!((cover.width, cover.height), (640, 400));
        assert_eq!(cover.byte_size(), 640 * 400 * 4);

        // 魔数兜底：Content-Type 写错也能解。
        let cover = decode_cover(&bytes, "application/octet-stream").unwrap();
        assert_eq!((cover.width, cover.height), (640, 400));
    }

    // ---- 播放器直接给字节（GSMTC 缩略图）----

    #[test]
    fn reject_overwide_images_before_thumbnailing() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(8193, 1)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        assert!(decode_cover(png.get_ref(), "image/png").is_err());
    }

    #[test]
    fn local_cover_loads_and_off_clears_the_image() {
        let path = std::env::temp_dir().join(format!("halo-cover-{}.png", std::process::id()));
        image::RgbaImage::new(12, 12).save(&path).unwrap();
        let mut loader = ArtworkLoader::new();
        loader.sync_file(path.to_str().unwrap());
        let start = std::time::Instant::now();
        while matches!(loader.state(), ArtworkState::Loading) && start.elapsed().as_secs() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            loader.poll();
        }
        std::fs::remove_file(path).unwrap();
        assert!(matches!(loader.state(), ArtworkState::Ready(_)));
        loader.sync("");
        assert!(matches!(loader.state(), ArtworkState::None));
    }

    #[test]
    fn bytes_feed_skips_the_network() {
        let source = image::RgbaImage::from_pixel(64, 64, image::Rgba([1, 2, 3, 255]));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(source)
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        let mut loader = ArtworkLoader::new();
        loader.sync_bytes("从南到北|刘淼|再见", Arc::from(bytes));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            loader.poll();
            if matches!(loader.state(), ArtworkState::Ready(_)) {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "封面解码超时");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // 同一个键再喂一次：命中缓存，不再开线程。
        loader.sync_bytes("从南到北|刘淼|再见", Arc::from(vec![0u8; 4]));
        assert!(matches!(loader.state(), ArtworkState::Ready(_)));
    }
}

fn load_local_cover(path: &str) -> Result<Arc<CoverImage>, String> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|err| format!("无法打开图片 · {err}"))?;
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return Err("请选择普通图片文件".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_IMAGE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| format!("无法读取图片 · {err}"))?;
    decode_cover(&bytes, "")
}
