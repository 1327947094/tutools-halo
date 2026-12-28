//! HID 后端抽象与 hidapi 实现占位。

use halo_core::error::{HaloError, HaloResult};

/// 一台可枚举的 HID 设备。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub path: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub serial_number: Option<String>,
    pub product_string: Option<String>,
    pub usage_page: u16,
    pub usage: u16,
    pub interface_number: i32,
    pub input_report_length: u16,
    pub output_report_length: u16,
    pub feature_report_length: u16,
    pub selection_id: String,
}

impl DeviceInfo {
    /// 原版 display_label：款名 · 序列号末 6 位。
    pub fn display_label(&self) -> String {
        let model = halo_core::protocol::constants::model::display_name(self.product_id)
            .map(|s| s.to_string())
            .or_else(|| self.product_string.clone())
            .unwrap_or_else(|| "EDIFIER HID".to_string());
        match &self.serial_number {
            Some(serial) if !serial.is_empty() => {
                let tail: String = {
                    let chars: Vec<char> = serial.chars().collect();
                    let start = chars.len().saturating_sub(6);
                    chars[start..].iter().collect()
                };
                format!("{model} · {tail}")
            }
            _ => model,
        }
    }

    /// 下拉框过滤链（原版 _devices_scanned，第一处白名单）：
    /// 只看 VID / PID / usage_page / usage，不看 output_report_length。
    pub fn is_listed_device(&self) -> bool {
        self.vendor_id == halo_core::protocol::constants::EDIFIER_VID
            && halo_core::protocol::constants::model::WHITELIST.contains(&self.product_id)
            && self.usage_page == halo_core::protocol::constants::CONTROL_USAGE_PAGE
            && self.usage == halo_core::protocol::constants::CONTROL_USAGE
    }

    /// 控制设备过滤链（DeviceManager 的第二处白名单）：
    /// 在第一处之上再要求 output_report_length ∈ {0, 64, 65}。
    pub fn is_control_device(&self) -> bool {
        self.is_listed_device()
            && halo_core::protocol::constants::CONTROL_OUTPUT_REPORT_LENGTHS
                .contains(&self.output_report_length)
    }

    /// 假后端专用过滤链（第三处白名单，仅 FakeBackend 下使用）。
    pub fn is_legacy_fake_device(&self) -> bool {
        self.vendor_id == halo_core::protocol::constants::EDIFIER_VID
            && halo_core::protocol::constants::model::WHITELIST.contains(&self.product_id)
            && self.usage_page == 0
            && self.usage == 0
    }

    /// 原版 _candidate_score：五元组比较顺序就是偏好顺序。
    ///
    /// (`usage_page==65300 && usage==1`,
    ///  `output_report_length in (64,65)`,
    ///  `interface_number==4`,
    ///  `product_string 里 halo/pixel/花再 的命中数`,
    ///  `usage_page != 0`) —— 由调用方 `sort(reverse=True)` 后使用。
    pub fn candidate_score(&self) -> (bool, bool, bool, usize, bool) {
        let lowered = self
            .product_string
            .as_deref()
            .unwrap_or_default()
            .to_lowercase();
        let keyword_hits = ["halo", "pixel", "花再"]
            .iter()
            .filter(|keyword| lowered.contains(**keyword))
            .count();
        (
            self.usage_page == halo_core::protocol::constants::CONTROL_USAGE_PAGE
                && self.usage == halo_core::protocol::constants::CONTROL_USAGE,
            matches!(self.output_report_length, 64 | 65),
            self.interface_number == 4,
            keyword_hits,
            self.usage_page != 0,
        )
    }
}

/// 按 `candidate_score` 降序排序，并按 `selection_id` 去重（先到先得）。
///
/// 对应原版扫描末尾的 `sort(reverse=True)` + 去重两步。
pub fn rank_candidates(devices: &[DeviceInfo]) -> Vec<DeviceInfo> {
    let mut ranked: Vec<DeviceInfo> = devices.to_vec();
    ranked.sort_by_key(|device| std::cmp::Reverse(device.candidate_score()));
    let mut seen: Vec<String> = Vec::new();
    ranked.retain(|device| {
        if seen.contains(&device.selection_id) {
            false
        } else {
            seen.push(device.selection_id.clone());
            true
        }
    });
    ranked
}

/// HID 后端契约（计划 §3.4）。
pub trait HidBackend: Send {
    fn enumerate(&self) -> HaloResult<Vec<DeviceInfo>>;
    fn open(&mut self, device: &DeviceInfo) -> HaloResult<()>;
    fn write_report(&mut self, report: &[u8]) -> HaloResult<usize>;
    fn read_report(&mut self, timeout_ms: u32) -> HaloResult<Vec<u8>>;
    fn close(&mut self);
}

/// hidapi 后端（计划 §2.3 的首选，与原版一致）。
///
/// 之前这里是个只会返回失败的占位：当时 `hidapi` 未进本地缓存、且沙箱环境下拉不到
/// （沙箱受限令牌让 Schannel 建不出 TLS 客户端凭证，见 README「沙箱环境下 HTTPS 不可用」）。
/// 在系统环境补上依赖后按原版优先级实现，Windows 上用 `windows-native` 后端，
/// 不依赖任何 C 静态库。
///
/// 与原生 Overlapped 后端的**语义对齐点**（两条都必须一致，否则同一份测试会得出不同结论）：
///
/// 1. **写不补 report id**：hidapi 的 `fill_buffer` 只是把数据拷进 `OutputReportByteLength`
///    大小的缓冲、尾部补 0，不会在开头插入报告号。我们的帧本身已经补齐 64 字节，
///    所以按原样写出即可 —— 与原生后端 `WriteFile(Some(report))` 完全相同。
/// 2. **读结果截断到实际字节数**：原生后端用 `GetOverlappedResult` 拿 transferred 再
///    `truncate`；hidapi 的 `read_timeout` 直接返回 usize，这里同样截断，
///    上层解析看到的载荷长度才一致。
///
/// 只在 Windows 上存在（hidapi 走 windows-native 后端）；非 Windows 由
/// `create_backend` 返回 `MockHidBackend` 兜底。
#[cfg(windows)]
#[derive(Default)]
pub struct HidApiBackend {
    api: Option<hidapi::HidApi>,
    device: Option<hidapi::HidDevice>,
    /// 打开时的输入报告长度，用于决定读缓冲大小（与原生后端同一口径）。
    input_report_length: usize,
}

#[cfg(windows)]
impl std::fmt::Debug for HidApiBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HidApiBackend")
            .field("open", &self.device.is_some())
            .finish()
    }
}

#[cfg(windows)]
impl HidApiBackend {
    pub fn new() -> Self {
        Self::default()
    }

    /// 惰性初始化 HidApi：构造本身可能失败（驱动未就绪），所以错误留到调用点。
    fn api(&mut self) -> HaloResult<&hidapi::HidApi> {
        if self.api.is_none() {
            self.api =
                Some(hidapi::HidApi::new().map_err(|err| HaloError::transport(err.to_string()))?);
        }
        Ok(self.api.as_ref().expect("刚刚初始化过"))
    }
}

#[cfg(windows)]
impl HidBackend for HidApiBackend {
    fn enumerate(&self) -> HaloResult<Vec<DeviceInfo>> {
        // enumerate 是 &self，不能惰性建 HidApi；用一次性实例读设备表。
        let mut api = hidapi::HidApi::new().map_err(|err| HaloError::transport(err.to_string()))?;
        api.refresh_devices()
            .map_err(|err| HaloError::transport(err.to_string()))?;

        let mut devices = Vec::new();
        for info in api.device_list() {
            let path = info.path().to_string_lossy().into_owned();
            let device = DeviceInfo {
                vendor_id: info.vendor_id(),
                product_id: info.product_id(),
                serial_number: info
                    .serial_number()
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
                product_string: info.product_string().map(str::to_string),
                usage_page: info.usage_page(),
                usage: info.usage(),
                interface_number: info.interface_number(),
                // hidapi 不暴露报告长度，按输出侧约定给出 64；输入侧在 open 时补读。
                input_report_length: halo_core::protocol::constants::REPORT_SIZE as u16,
                output_report_length: halo_core::protocol::constants::REPORT_SIZE as u16,
                feature_report_length: 0,
                selection_id: halo_core::device_identity::selection_id(
                    info.vendor_id(),
                    info.product_id(),
                    info.serial_number(),
                    &path,
                ),
                path,
            };
            devices.push(device);
        }
        Ok(devices)
    }

    fn open(&mut self, device: &DeviceInfo) -> HaloResult<()> {
        self.close();
        let path = std::ffi::CString::new(device.path.as_str())
            .map_err(|_| HaloError::transport("设备路径包含非法字符"))?;
        let api = self.api()?;
        let handle = api
            .open_path(&path)
            .map_err(|err| HaloError::transport(err.to_string()))?;
        // 非阻塞读：超时由 read_report 的 timeout 决定，避免 read_timeout 之外再挂一次。
        handle
            .set_blocking_mode(false)
            .map_err(|err| HaloError::transport(err.to_string()))?;
        self.input_report_length = device
            .input_report_length
            .max(halo_core::protocol::constants::REPORT_SIZE as u16)
            as usize;
        self.device = Some(handle);
        Ok(())
    }

    fn write_report(&mut self, report: &[u8]) -> HaloResult<usize> {
        let device = self
            .device
            .as_ref()
            .ok_or_else(|| HaloError::transport("设备未连接"))?;
        let written = device
            .write(report)
            .map_err(|err| HaloError::transport(err.to_string()))?;
        if written == 0 {
            // 对齐原生后端与原版：写 0 字节视为失败。
            return Err(HaloError::transport("HID WriteFile failed"));
        }
        Ok(written)
    }

    fn read_report(&mut self, timeout_ms: u32) -> HaloResult<Vec<u8>> {
        let device = self
            .device
            .as_ref()
            .ok_or_else(|| HaloError::transport("设备未连接"))?;
        let mut buffer = vec![0u8; self.input_report_length];
        let transferred = device
            .read_timeout(&mut buffer, timeout_ms as i32)
            .map_err(|err| HaloError::transport(err.to_string()))?;
        if transferred == 0 {
            return Err(HaloError::transport("等待设备应答超时"));
        }
        buffer.truncate(transferred);
        Ok(buffer)
    }

    fn close(&mut self) {
        self.device = None;
    }
}

/// 假 HID 后端：把一台或多台设备当作已连接，供无真机测试（计划 M1 验收）。
///
/// 行为与真实后端一致的部分：枚举返回 `is_control_device` 过滤后的候选，
/// 写入的报告按写入顺序记录，读取返回预置的应答。
#[derive(Debug, Default)]
pub struct MockHidBackend {
    /// 后端视角下的全部设备（已过滤，模拟真实枚举结果）。
    pub devices: Vec<DeviceInfo>,
    /// 预置的设备应答队列，按 `read_report` 调用顺序弹出。
    pub replies: std::collections::VecDeque<Vec<u8>>,
    /// 已写入的报告，按写入顺序记录。
    pub written: Vec<Vec<u8>>,
    opened: Option<String>,
}

impl MockHidBackend {
    /// 用一批原始设备构造：先按 `is_control_device` 过滤，再按候选分数排序去重。
    pub fn from_devices(raw: Vec<DeviceInfo>) -> Self {
        let candidates: Vec<DeviceInfo> =
            raw.into_iter().filter(|d| d.is_control_device()).collect();
        Self {
            devices: rank_candidates(&candidates),
            replies: std::collections::VecDeque::new(),
            written: Vec::new(),
            opened: None,
        }
    }
}

impl HidBackend for MockHidBackend {
    fn enumerate(&self) -> HaloResult<Vec<DeviceInfo>> {
        Ok(self.devices.clone())
    }

    fn open(&mut self, device: &DeviceInfo) -> HaloResult<()> {
        if self
            .devices
            .iter()
            .any(|d| d.selection_id == device.selection_id)
        {
            self.opened = Some(device.selection_id.clone());
            Ok(())
        } else {
            Err(HaloError::transport("设备不在候选列表中"))
        }
    }

    fn write_report(&mut self, report: &[u8]) -> HaloResult<usize> {
        if self.opened.is_none() {
            return Err(HaloError::transport("设备未连接"));
        }
        self.written.push(report.to_vec());
        Ok(report.len())
    }

    fn read_report(&mut self, _timeout_ms: u32) -> HaloResult<Vec<u8>> {
        self.replies
            .pop_front()
            .ok_or_else(|| HaloError::transport("等待设备应答超时"))
    }

    fn close(&mut self) {
        self.opened = None;
    }
}

/// 当前进程实际会使用的后端名，供 `--diagnose` 与日志直接打印。
///
/// 这是「hidapi 是否真的生效」的唯一可信证据：只看「没有回退警告」是弱证据，
/// 因为警告也可能只是没触发日志订阅。
pub fn active_backend_name() -> &'static str {
    #[cfg(windows)]
    {
        if prefer_hidapi() {
            "hidapi"
        } else {
            "win32-overlapped"
        }
    }
    #[cfg(not(windows))]
    {
        "mock"
    }
}

/// hidapi 是否可用（首次调用探测一次并缓存）。
#[cfg(windows)]
fn prefer_hidapi() -> bool {
    use std::sync::OnceLock;
    static PREFER_HIDAPI: OnceLock<bool> = OnceLock::new();
    *PREFER_HIDAPI.get_or_init(|| match hidapi::HidApi::new() {
        Ok(mut api) => api.refresh_devices().is_ok(),
        Err(err) => {
            log::warn!("hidapi 不可用，回退到原生 Overlapped 后端：{err}");
            false
        }
    })
}

/// 选一个可用的后端 —— **hidapi 首选，原生 Overlapped 兜底**（恢复计划 §2.3 的
/// 原版优先级：原版第一优先级就是 hidapi）。
///
/// 选择是在**进程首次调用时**做一次并记住：hidapi 初始化失败（驱动/服务异常）或
/// 枚举不出设备，就整体退到原生后端，避免每帧枚举时反复在两条路径间抖动。
/// 这比「按设备逐台回退」简单，也符合原版「一个会话内只用一条后端路径」的实际行为。
///
/// 非 Windows 平台没有可用后端，返回 `MockHidBackend`，保证纯逻辑单测在 Linux CI 上
/// 也能构造出一个实例。
pub fn create_backend() -> Box<dyn HidBackend> {
    #[cfg(windows)]
    {
        if prefer_hidapi() {
            Box::new(HidApiBackend::new())
        } else {
            Box::new(crate::hid_native::NativeWindowsBackend::new())
        }
    }
    #[cfg(not(windows))]
    {
        Box::new(MockHidBackend::default())
    }
}
