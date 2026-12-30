//! 协议常量。全部来自反编译字节码逐条核实（计划 §1.3、§3.1）。

/// HID 报告长度：所有帧补齐到 64 字节。
pub const REPORT_SIZE: usize = 64;

/// EDIFIER 的 USB 厂商 ID。
pub const EDIFIER_VID: u16 = 11673;

/// 帧起始两字节。
pub const FRAME_HEADER: [u8; 2] = [0x2E, 0xAA];

/// Halo 型号（PID）。本项目只实现 Pro，另外两个值仅用于白名单与守卫。
pub mod model {
    /// 花再 Halo 2025 款：扫描会列出，但场景/亮度路径不实现，由型号守卫拒绝。
    pub const PIXELBAR: u16 = 41222;
    /// Halo PixelBar AI：原版本就不放行。
    pub const PIXELBAR_AI: u16 = 41287;
    /// 花再 Halo 2026 款（测试机 A160）：唯一实现目标。
    pub const PIXELBAR_PRO: u16 = 41312;

    /// 扫描白名单保留原版两个值（计划 D5）。
    pub const WHITELIST: [u16; 2] = [PIXELBAR, PIXELBAR_PRO];

    /// 中文款名，对应原版 display_label 的映射表。
    pub fn display_name(pid: u16) -> Option<&'static str> {
        match pid {
            PIXELBAR => Some("花再 Halo 2025 款"),
            PIXELBAR_PRO => Some("花再 Halo 2026 款"),
            _ => None,
        }
    }
}

/// 控制用 HID collection 的 usage_page / usage。
pub const CONTROL_USAGE_PAGE: u16 = 65300; // 0xFF14
pub const CONTROL_USAGE: u16 = 1;

/// 可接受的 output_report_length 集合（DeviceManager 过滤链第二处）。
pub const CONTROL_OUTPUT_REPORT_LENGTHS: [u16; 3] = [0, 64, 65];

/// 设备协议字节。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum DeviceProtocol {
    /// 主机到设备。
    Ec = 236,
    /// 壁纸 / HZ 组。
    Ed = 237,
}

impl DeviceProtocol {
    pub const fn value(self) -> u8 {
        self as u8
    }

    pub fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            236 => Some(DeviceProtocol::Ec),
            237 => Some(DeviceProtocol::Ed),
            _ => None,
        }
    }
}

/// 命令码。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Command {
    PixelImage = 0x17,
    VolumeQuery = 0x66,
    Volume = 0x67,
    LightingQuery = 0x6A,
    Lighting = 0x6B,
    LightingReset = 0x72,
    ClockSet = 0x77,
    SoundModeSet = 0xC4,
    FirmwareQuery = 0xC6,
    SoundModeQuery = 0xD5,
    FeaturesQuery = 0xD8,
    TextQuery = 0xE7,
    TextSet = 0xE8,
    ScreenQuery = 0xEE,
    ScreenSet = 0xEF,
    HzScreenQuery = 0x01,
    HzWallpaperSet = 0x03,
}

impl Command {
    pub const fn value(self) -> u8 {
        self as u8
    }

    pub fn from_byte(byte: u8) -> Option<Self> {
        Some(match byte {
            0x17 => Command::PixelImage,
            0x66 => Command::VolumeQuery,
            0x67 => Command::Volume,
            0x6A => Command::LightingQuery,
            0x6B => Command::Lighting,
            0x72 => Command::LightingReset,
            0x77 => Command::ClockSet,
            0xC4 => Command::SoundModeSet,
            0xC6 => Command::FirmwareQuery,
            0xD5 => Command::SoundModeQuery,
            0xD8 => Command::FeaturesQuery,
            0xE7 => Command::TextQuery,
            0xE8 => Command::TextSet,
            0xEE => Command::ScreenQuery,
            0xEF => Command::ScreenSet,
            0x01 => Command::HzScreenQuery,
            0x03 => Command::HzWallpaperSet,
            _ => return None,
        })
    }
}

/// 文字颜色。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum TextColor {
    White = 0,
    Red = 1,
    Green = 2,
    Blue = 3,
    Yellow = 4,
    Cyan = 5,
    Magenta = 6,
}

impl TextColor {
    pub const fn value(self) -> u8 {
        self as u8
    }

    pub fn from_byte(byte: u8) -> Option<Self> {
        Some(match byte {
            0 => TextColor::White,
            1 => TextColor::Red,
            2 => TextColor::Green,
            3 => TextColor::Blue,
            4 => TextColor::Yellow,
            5 => TextColor::Cyan,
            6 => TextColor::Magenta,
            _ => return None,
        })
    }

    /// 原版 _TEXT_COLOR_RGB。
    pub const fn rgb(self) -> (u8, u8, u8) {
        match self {
            TextColor::White => (255, 255, 255),
            TextColor::Red => (255, 0, 0),
            TextColor::Green => (0, 255, 0),
            TextColor::Blue => (0, 0, 255),
            TextColor::Yellow => (255, 255, 0),
            TextColor::Cyan => (0, 255, 255),
            TextColor::Magenta => (255, 0, 255),
        }
    }
}

/// 文字布局。布局只由用户选择决定，与文本长度无关（计划 §2.2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextLayout {
    Left,
    Center,
    Right,
    Stretch,
    ScrollLeftToRight,
    ScrollRightToLeft,
    VerticalSwitch,
}

impl TextLayout {
    pub const ALL: [TextLayout; 7] = [
        TextLayout::Left,
        TextLayout::Center,
        TextLayout::Right,
        TextLayout::Stretch,
        TextLayout::ScrollLeftToRight,
        TextLayout::ScrollRightToLeft,
        TextLayout::VerticalSwitch,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            TextLayout::Left => "left",
            TextLayout::Center => "center",
            TextLayout::Right => "right",
            TextLayout::Stretch => "stretch",
            TextLayout::ScrollLeftToRight => "scroll_left_to_right",
            TextLayout::ScrollRightToLeft => "scroll_right_to_left",
            TextLayout::VerticalSwitch => "vertical_switch",
        }
    }

    /// 解析布局字符串；未知名返回 None，调用方负责给出原版文案。
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "left" => TextLayout::Left,
            "center" => TextLayout::Center,
            "right" => TextLayout::Right,
            "stretch" => TextLayout::Stretch,
            "scroll_left_to_right" => TextLayout::ScrollLeftToRight,
            "scroll_right_to_left" => TextLayout::ScrollRightToLeft,
            "vertical_switch" => TextLayout::VerticalSwitch,
            _ => return None,
        })
    }

    pub const fn is_scroll(self) -> bool {
        matches!(
            self,
            TextLayout::ScrollLeftToRight | TextLayout::ScrollRightToLeft
        )
    }

    pub const fn is_static(self) -> bool {
        matches!(
            self,
            TextLayout::Left | TextLayout::Center | TextLayout::Right | TextLayout::Stretch
        )
    }
}

/// A106 自定义文字（原生通道）字符上限规则（计划 §1.4、§2.5）。
pub const A106_STABLE_LYRIC_COLUMNS: u32 = 16;
pub const A106_STATIC_TEXT_MAX_CHARACTERS: usize = 16;
pub const A106_SCROLL_TEXT_MAX_CHARACTERS: usize = 32;
pub const A106_CUSTOM_TEXT_SOURCE: u8 = 0;
pub const A106_CUSTOM_TEXT_MAX_UTF8_BYTES: usize = A106_STATIC_TEXT_MAX_CHARACTERS * 3;
pub const A106_CUSTOM_TEXT_DEFAULT_PACKAGE_LENGTH: u8 = 50;
pub const A106_VERTICAL_TEXT_HALF_COLUMNS: usize = 32;

/// 音乐歌词 lane 常量。
pub const LYRIC_TEXT_SOURCE: u8 = 0x0E;
pub const LYRIC_TEXT_PACKET_BYTES: usize = 55;
pub const LYRIC_TEXT_MAX_UTF8_BYTES: usize = 255;

/// 文本通道失败冷却（秒）。
pub const NATIVE_MARQUEE_RETRY_COOLDOWN_SECS: f64 = 2.0;
pub const LYRIC_LANE_FAILURE_COOLDOWN_SECS: f64 = 5.0;

/// 灯光：A160 用 array 32 + 10 档亮度；A106 的 array 19 / 3 档不实现。
pub const LIGHTING_ARRAY_PRO: u8 = 32;
pub const LIGHTING_ARRAY_A106: u8 = 19;

/// 返回所选 array 的亮度档位（原版 LIGHTING_BRIGHTNESS_VALUES_BY_ARRAY）。
pub fn lighting_brightness_values(array_index: u8) -> Option<&'static [u8]> {
    const PRO: [u8; 10] = [10, 20, 30, 40, 50, 60, 70, 80, 90, 100];
    const A106: [u8; 3] = [20, 40, 60];
    match array_index {
        32 => Some(&PRO),
        19 => Some(&A106),
        _ => None,
    }
}

/// 把亮度百分比换算成 `build_lighting_report` 要的**档位下标（1 起）**。
///
/// 返回值直接可以作为 `brightness_index` 传下去；百分比不在档位表里时取最近的档，
/// 低于最小值取第 1 档，高于最大值取最后一档（原版下拉框永远只产生合法值，
/// 这里做的是防御：配置被手改成 55 也不该发一帧非法亮度出去）。
pub fn lighting_brightness_index(array_index: u8, percent: u8) -> Option<u8> {
    let values = lighting_brightness_values(array_index)?;
    let mut best = 1u8;
    let mut best_gap = u8::MAX;
    for (index, value) in values.iter().enumerate() {
        let gap = value.abs_diff(percent);
        if gap < best_gap {
            best_gap = gap;
            best = (index + 1) as u8;
        }
    }
    Some(best)
}

/// 灯光能力矩阵：effect -> 支持的能力（原版 LIGHTING_CAPABILITIES）。
pub fn lighting_capabilities(effect: u8) -> &'static [&'static str] {
    match effect {
        1 => &["color", "brightness", "speed"],
        2 => &["brightness", "speed"],
        3 => &["color", "brightness"],
        4..=6 => &["brightness"],
        _ => &[],
    }
}

/// 场景预设类别（原版 UiPreset）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum UiPreset {
    Clock = 0,
    Game = 1,
    Work = 2,
    Reading = 3,
    Cat = 4,
    Dog = 5,
    Meme = 6,
    Cyber = 7,
    Spectrum = 8,
}

impl UiPreset {
    pub fn from_byte(byte: u8) -> Option<Self> {
        Some(match byte {
            0 => UiPreset::Clock,
            1 => UiPreset::Game,
            2 => UiPreset::Work,
            3 => UiPreset::Reading,
            4 => UiPreset::Cat,
            5 => UiPreset::Dog,
            6 => UiPreset::Meme,
            7 => UiPreset::Cyber,
            8 => UiPreset::Spectrum,
            _ => return None,
        })
    }

    /// 每个类别下的官方场景数量（原版 PRESET_SCENE_COUNTS）。
    pub const fn scene_count(self) -> u8 {
        match self {
            UiPreset::Clock => 11,
            UiPreset::Game => 16,
            UiPreset::Work => 25,
            UiPreset::Reading => 8,
            UiPreset::Cat => 10,
            UiPreset::Dog => 8,
            UiPreset::Meme => 10,
            UiPreset::Cyber => 9,
            UiPreset::Spectrum => 4,
        }
    }
}

/// 音效模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SoundMode {
    Music = 0,
    Game = 1,
    Movie = 2,
}

impl SoundMode {
    pub fn from_byte(byte: u8) -> Option<Self> {
        Some(match byte {
            0 => SoundMode::Music,
            1 => SoundMode::Game,
            2 => SoundMode::Movie,
            _ => return None,
        })
    }

    pub const fn value(self) -> u8 {
        self as u8
    }

    pub const fn label(self) -> &'static str {
        match self {
            SoundMode::Music => "音乐",
            SoundMode::Game => "游戏",
            SoundMode::Movie => "电影",
        }
    }
}

/// 音量 0..=16。
pub const VOLUME_MAX: u8 = 16;
/// 灯光速度 1..=10。
pub const LIGHTING_SPEED_MAX: u8 = 10;
/// 壁纸传输分片大小（CM_ED03）。
pub const WALLPAPER_CHUNK_SIZE: usize = 52;
/// 像素图分片大小（A106 CM_17，本项目不实现，保留常量供守卫断言）。
pub const PIXEL_IMAGE_MAX_CHUNK_SIZE: usize = REPORT_SIZE - 11;
