//! 原生 Windows HID：SetupAPI 枚举 + 重叠 IO（Overlapped）读写。
//!
//! 对齐 `device__transport.dis.txt` 的 `NativeWindowsBackend`（`_enumerate` / `_inspect_path` /
//! `open`）与 `NativeWindowsConnection`（`write` / `read` / `close`）。
//!
//! 计划 §2.3 原本首选 hidapi；本机无 crates.io 网络且 `hidapi` 未进缓存，
//! 因此 M2 只实现这一条后端（README「尚未实现」一节已记录该偏差）。

use std::ffi::c_void;

use halo_core::error::{HaloError, HaloResult};
use windows::core::GUID;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_List_SizeW,
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInterfaceDetailW, CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CR_SUCCESS,
    DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, SP_DEVICE_INTERFACE_DATA,
    SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows::Win32::Devices::HumanInterfaceDevice::{
    HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetHidGuid, HidD_GetPreparsedData,
    HidD_GetProductString, HidD_GetSerialNumberString, HidP_GetCaps, HIDD_ATTRIBUTES, HIDP_CAPS,
    PHIDP_PREPARSED_DATA,
};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, BOOLEAN, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT, WIN32_ERROR,
};
use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
use windows::Win32::Storage::FileSystem::FILE_FLAG_OVERLAPPED;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_MODE, OPEN_EXISTING,
};
use windows::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

use crate::hid::{DeviceInfo, HidBackend};
use crate::win_util::{
    describe_error, from_wide, interface_number_from_path, is_invalid_handle, pcwstr, to_wide,
};

/// 读产品名/序列号字符串的栈缓冲长度（UTF-16 单元数）。
const STRING_BUFFER_UNITS: usize = 128;

/// 打开设备时用的共享模式：与原版一致，允许读和写共享。
const SHARE_MODE: FILE_SHARE_MODE = FILE_SHARE_MODE(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0);

/// 从设备路径里读出一台 HID collection 的完整信息。
///
/// 等价原版 `NativeWindowsBackend._inspect_path`：CreateFileW（0 访问权限）→
/// HidD_GetAttributes → HidD_GetProductString → HidD_GetPreparsedData + HidP_GetCaps → 关句柄。
///
/// **只要求厂商号**（原版在枚举阶段没有按 VID 过滤，是调用方 `scan_control_devices` 做的），
/// 这样 `--diagnose` 打印的诊断列表能覆盖全部 HID 设备。
fn inspect_path(path: &str) -> Option<DeviceInfo> {
    let wide = to_wide(path);
    // 原版 CreateFileW(path, 0, 3, None, 3, 0, None)：无访问权限打开，仅用于读取属性。
    let handle = unsafe {
        CreateFileW(
            pcwstr(&wide),
            0,
            SHARE_MODE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    };
    let Ok(handle) = handle else {
        return None;
    };
    if is_invalid_handle(handle) {
        return None;
    }

    let info = inspect_open_handle(path, handle);
    unsafe {
        let _ = CloseHandle(handle);
    }
    info
}

/// 句柄已打开后的属性读取部分，单独拆出来是为了保证所有返回路径都关句柄。
fn inspect_open_handle(path: &str, handle: HANDLE) -> Option<DeviceInfo> {
    let mut attributes = HIDD_ATTRIBUTES {
        Size: std::mem::size_of::<HIDD_ATTRIBUTES>() as u32,
        ..Default::default()
    };
    let ok = unsafe { HidD_GetAttributes(handle, &mut attributes) };
    if !ok.as_bool() {
        return None;
    }

    // 产品名：拿不到就用空串（原版 product 初值就是 ''）。
    let mut product_buffer = [0u16; STRING_BUFFER_UNITS];
    let mut product = String::new();
    let ok = unsafe {
        HidD_GetProductString(
            handle,
            product_buffer.as_mut_ptr().cast::<c_void>(),
            (STRING_BUFFER_UNITS * 2) as u32,
        )
    };
    if ok.as_bool() {
        product = from_wide(&product_buffer);
    }

    // 序列号：原版从 HidDeviceInfo 里取 serial_number，缺失保持 None。
    let mut serial_buffer = [0u16; STRING_BUFFER_UNITS];
    let mut serial: Option<String> = None;
    let ok = unsafe {
        HidD_GetSerialNumberString(
            handle,
            serial_buffer.as_mut_ptr().cast::<c_void>(),
            (STRING_BUFFER_UNITS * 2) as u32,
        )
    };
    if ok.as_bool() {
        let value = from_wide(&serial_buffer);
        if !value.is_empty() {
            serial = Some(value);
        }
    }

    let (usage_page, usage, input_length, output_length, feature_length) =
        read_caps(handle).unwrap_or((0, 0, 0, 0, 0));

    Some(DeviceInfo {
        path: path.to_string(),
        vendor_id: attributes.VendorID,
        product_id: attributes.ProductID,
        serial_number: serial,
        product_string: if product.is_empty() {
            None
        } else {
            Some(product)
        },
        usage_page,
        usage,
        interface_number: interface_number_from_path(path),
        input_report_length: input_length,
        output_report_length: output_length,
        feature_report_length: feature_length,
        selection_id: halo_core::device_identity::selection_id(
            attributes.VendorID,
            attributes.ProductID,
            None,
            path,
        ),
    })
}

/// 读 HID 能力：usage page / usage / 三种报告长度。任一失败返回 None（原版保留 0）。
fn read_caps(handle: HANDLE) -> Option<(u16, u16, u16, u16, u16)> {
    let mut preparsed = PHIDP_PREPARSED_DATA::default();
    let ok = unsafe { HidD_GetPreparsedData(handle, &mut preparsed) };
    if !ok.as_bool() {
        return None;
    }
    let mut caps = HIDP_CAPS::default();
    let status = unsafe { HidP_GetCaps(preparsed, &mut caps) };
    unsafe {
        let _ = HidD_FreePreparsedData(preparsed);
    }
    if status.is_err() {
        return None;
    }
    Some((
        caps.UsagePage,
        caps.Usage,
        caps.InputReportByteLength,
        caps.OutputReportByteLength,
        caps.FeatureReportByteLength,
    ))
}

/// 只列出当前 HID 接口，不打开设备。查询失败（含热插拔时列表变长）留到下次检查。
fn present_interfaces() -> Option<Vec<u16>> {
    let class = unsafe { HidD_GetHidGuid() };
    let flags = CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
    let all = windows::core::PCWSTR::null();
    let mut len = 0;
    if unsafe { CM_Get_Device_Interface_List_SizeW(&mut len, &class, all, flags) } != CR_SUCCESS {
        return None;
    }
    let mut paths = vec![0u16; len as usize];
    if unsafe { CM_Get_Device_Interface_ListW(&class, all, &mut paths, flags) } != CR_SUCCESS {
        return None;
    }
    Some(paths)
}

pub fn interface_present(path: &str) -> Option<bool> {
    let units = path.encode_utf16().count();
    Some(present_interfaces()?.split(|&unit| unit == 0).any(|entry| {
        entry.len() == units && String::from_utf16_lossy(entry).eq_ignore_ascii_case(path)
    }))
}

/// 重连时跳过明确属于其他厂商的接口。保留重复身份，让调用方拒绝歧义。
pub fn reconnect_candidates() -> Option<Vec<DeviceInfo>> {
    let paths = present_interfaces()?;
    let vendor = format!("vid_{:04x}", halo_core::protocol::constants::EDIFIER_VID);
    let devices = paths
        .split(|&unit| unit == 0)
        .take_while(|entry| !entry.is_empty())
        .map(String::from_utf16_lossy)
        .filter(|path| {
            let path = path.to_ascii_lowercase();
            !path.contains("hid#vid_") || path.contains(&vendor)
        })
        .filter_map(|path| inspect_path(&path))
        .filter(DeviceInfo::is_control_device)
        .collect();
    Some(devices)
}

/// 枚举系统上**全部** HID 设备（含非 EDIFIER）。`--diagnose` 与扫描共用这一条。
pub fn enumerate_all_hid_devices() -> Vec<DeviceInfo> {
    let mut devices = Vec::new();
    let Ok(device_info_set) = (unsafe {
        SetupDiGetClassDevsW(
            Some(&HidD_GetHidGuid()),
            windows::core::PCWSTR::null(),
            None,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
    }) else {
        log::warn!(
            "SetupDiGetClassDevsW 失败：{}",
            describe_error(unsafe { GetLastError() })
        );
        return devices;
    };

    let mut index = 0u32;
    loop {
        let mut interface_data = SP_DEVICE_INTERFACE_DATA {
            cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
            ..Default::default()
        };
        let ok = unsafe {
            SetupDiEnumDeviceInterfaces(
                device_info_set,
                None,
                &HidD_GetHidGuid(),
                index,
                &mut interface_data,
            )
        };
        if ok.is_err() {
            // ERROR_NO_MORE_ITEMS 是正常结束；其它错误也停止，避免死循环。
            break;
        }
        index += 1;
        if let Some(path) = interface_path(device_info_set, &interface_data) {
            if let Some(info) = inspect_path(&path) {
                devices.push(info);
            }
        }
    }

    unsafe {
        let _ = SetupDiDestroyDeviceInfoList(device_info_set);
    }
    devices
}

/// 取一个设备接口的符号链接路径。
fn interface_path(
    set: windows::Win32::Devices::DeviceAndDriverInstallation::HDEVINFO,
    interface_data: &SP_DEVICE_INTERFACE_DATA,
) -> Option<String> {
    // 先问需要多大缓冲。
    let mut required: u32 = 0;
    let _ = unsafe {
        SetupDiGetDeviceInterfaceDetailW(set, interface_data, None, 0, Some(&mut required), None)
    };
    // 防御下限：结构头 cbSize 占 4 字节、DevicePath 在偏移 4 处，路径至少还要
    // 容得下结尾 NUL（2 字节）。required 小于 8 说明 API 返回了不可能的尺寸，
    // 继续走会在写 cbSize 时越界、且后面 `(required - 4) / 2` 也无意义，直接放弃。
    // 真实设备路径远长于此，正常路径行为不变。
    if required < 8 {
        return None;
    }
    // 缓冲按字节计：首 4 字节是 cbSize，其后是宽字符路径。
    // 用 u32 元素分配保证 4 字节对齐：Vec<u8> 只保证 1 字节对齐，把它强转成
    // SP_DEVICE_INTERFACE_DETAIL_DATA_W 指针解引用是未对齐访问（UB）。
    // 向上取整后实际分配 >= required 字节，传给 API 的仍是 required。
    let mut buffer = vec![0u32; (required as usize).div_ceil(4)];
    let detail = buffer
        .as_mut_ptr()
        .cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
    unsafe {
        // x64 上 cbSize = 8（4 字节 u32 + 4 字节对齐填充）；x86 上是 6。
        (*detail).cbSize = if cfg!(target_arch = "x86") { 6 } else { 8 };
    }
    let ok = unsafe {
        SetupDiGetDeviceInterfaceDetailW(set, interface_data, Some(detail), required, None, None)
    };
    if ok.is_err() {
        return None;
    }
    // 把 DevicePath 字段当作以 NUL 结尾的宽字符串读出来。
    let units = ((required as usize) - 4) / 2;
    let path_ptr = unsafe { (*detail).DevicePath.as_ptr() };
    let units = std::cmp::min(units, unsafe {
        (0..units)
            .position(|i| *path_ptr.add(i) == 0)
            .unwrap_or(units)
    });
    let slice = unsafe { std::slice::from_raw_parts(path_ptr, units) };
    Some(String::from_utf16_lossy(slice))
}

/// 原生 Win32 HID 后端（Overlapped + 事件对象）。
///
/// 写是同步阻塞的（写超时 1200 ms），读是一次阻塞的 `ReadFile`；
/// 上层的单 IO 线程负责把读串行化（计划 §3.2）。
#[derive(Debug, Default)]
pub struct NativeWindowsBackend {
    handle: Option<HANDLE>,
    input_report_length: usize,
}

// HANDLE 本质是内核句柄值，跨线程移动是安全的（同一时刻只有一个线程用它）。
unsafe impl Send for NativeWindowsBackend {}

impl NativeWindowsBackend {
    pub fn new() -> Self {
        Self::default()
    }

    /// 句柄是否已打开。
    pub fn is_open(&self) -> bool {
        self.handle.is_some()
    }

    fn handle(&self) -> HaloResult<HANDLE> {
        self.handle
            .ok_or_else(|| HaloError::transport("Halo PixelBar is not connected"))
    }

    /// 关闭句柄；重复调用安全（对齐原版 `close()` 的幂等语义）。
    fn close_handle(&mut self) {
        if let Some(handle) = self.handle.take() {
            unsafe {
                let _ = CloseHandle(handle);
            }
        }
    }
}

impl Drop for NativeWindowsBackend {
    fn drop(&mut self) {
        self.close_handle();
    }
}

impl HidBackend for NativeWindowsBackend {
    fn enumerate(&self) -> HaloResult<Vec<DeviceInfo>> {
        Ok(enumerate_all_hid_devices())
    }

    fn open(&mut self, device: &DeviceInfo) -> HaloResult<()> {
        self.close_handle();
        let wide = to_wide(&device.path);
        let handle = unsafe {
            CreateFileW(
                pcwstr(&wide),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                SHARE_MODE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                None,
            )
        };
        let handle = handle.map_err(|_| {
            HaloError::transport(format!(
                "打开设备失败：{}",
                describe_error(unsafe { GetLastError() })
            ))
        })?;
        if is_invalid_handle(handle) {
            return Err(HaloError::transport(format!(
                "打开设备失败：{}",
                describe_error(unsafe { GetLastError() })
            )));
        }
        // 报告长度至少 64：原版按 input_report_length 收，未取到时退回 REPORT_SIZE。
        let input = if device.input_report_length == 0 {
            halo_core::protocol::constants::REPORT_SIZE
        } else {
            device.input_report_length as usize
        };
        self.handle = Some(handle);
        self.input_report_length = input;
        Ok(())
    }

    fn write_report(&mut self, report: &[u8]) -> HaloResult<usize> {
        let handle = self.handle()?;
        let event = unsafe { CreateEventW(None, true, false, None) }
            .map_err(|_| HaloError::transport("HID WriteFile failed"))?;
        let mut overlapped = OVERLAPPED {
            hEvent: event,
            ..Default::default()
        };

        // 重叠 IO 必须传 NULL 字节数指针，否则 WriteFile 直接返回 ERROR_INVALID_PARAMETER。
        // 实际写入量从 GetOverlappedResult 取。
        let result = unsafe { WriteFile(handle, Some(report), None, Some(&mut overlapped)) };
        let outcome = finish_overlapped(handle, event, &overlapped, result, WRITE_TIMEOUT_MS);
        unsafe {
            let _ = CloseHandle(event);
        }

        let written = outcome.map_err(|kind| {
            HaloError::transport(match kind {
                OverlappedOutcome::Timeout => "HID WriteFile timed out",
                OverlappedOutcome::Failed => "HID WriteFile failed",
            })
        })?;
        if written == 0 || written != report.len() {
            return Err(HaloError::transport("HID WriteFile failed"));
        }
        Ok(written)
    }

    fn read_report(&mut self, timeout_ms: u32) -> HaloResult<Vec<u8>> {
        let handle = self.handle()?;
        let event = unsafe { CreateEventW(None, true, false, None) }
            .map_err(|_| HaloError::transport("HID ReadFile failed"))?;
        let mut buffer = vec![
            0u8;
            self.input_report_length
                .max(halo_core::protocol::constants::REPORT_SIZE)
        ];
        let mut overlapped = OVERLAPPED {
            hEvent: event,
            ..Default::default()
        };

        // 同 write：重叠读也必须传 NULL 字节数指针。
        let result = unsafe { ReadFile(handle, Some(&mut buffer), None, Some(&mut overlapped)) };
        let outcome = finish_overlapped(handle, event, &overlapped, result, wait_ms(timeout_ms));
        unsafe {
            let _ = CloseHandle(event);
        }

        let transferred = outcome.map_err(|kind| {
            HaloError::transport(match kind {
                OverlappedOutcome::Timeout => "等待设备应答超时",
                OverlappedOutcome::Failed => "HID ReadFile failed",
            })
        })?;
        buffer.truncate(transferred);
        Ok(buffer)
    }

    fn close(&mut self) {
        self.close_handle();
    }
}

/// 写操作的重叠等待上限（原版 564 行常量 1200）。
const WRITE_TIMEOUT_MS: u32 = 1200;

/// 避免 0 立即返回或 u32::MAX (INFINITE) 永久等待。
fn wait_ms(timeout_ms: u32) -> u32 {
    timeout_ms.clamp(1, u32::MAX - 1)
}

/// windows-rs 把 Win32 错误码经 `HRESULT::from_win32` 编码后再交出来
/// （997 → `0x800703E5`），所以不能直接和 `ERROR_IO_PENDING.0` 比数值。
fn is_io_pending(code: windows::core::HRESULT) -> bool {
    code == windows::core::HRESULT::from_win32(windows::Win32::Foundation::ERROR_IO_PENDING.0)
}

/// 重叠 IO 的收尾错误：区分「超时」与「真失败」，因为文案不同。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OverlappedOutcome {
    Timeout,
    Failed,
}

/// 重叠 IO 的统一收尾：立即完成、或 `ERROR_IO_PENDING` 后等事件 + 取结果。
///
/// 三条语义必须保持：
/// 1. 等待超时 → `CancelIoEx` 后用 `GetOverlappedResult(bWait = TRUE)` 等取消
///    真正完成再返回 `Timeout`（否则内核可能写已释放的 OVERLAPPED/缓冲区），
///    **绝不重发**（计划 §3.2）；
/// 2. `GetOverlappedResult` 失败 → `Failed`；
/// 3. 其它 Win32 错误 → `Failed`，错误码写进日志便于诊断。
fn finish_overlapped(
    handle: HANDLE,
    event: HANDLE,
    overlapped: &OVERLAPPED,
    result: windows::core::Result<()>,
    timeout_ms: u32,
) -> Result<usize, OverlappedOutcome> {
    let pending = match result {
        Ok(()) => false,
        Err(err) if is_io_pending(err.code()) => true,
        Err(err) => {
            log::warn!("HID 重叠 IO 失败：0x{:08X}", err.code().0 as u32);
            return Err(OverlappedOutcome::Failed);
        }
    };

    if !pending {
        // 立即完成：仍需取实际传输量。
        let mut done: u32 = 0;
        return match unsafe { GetOverlappedResult(handle, overlapped, &mut done, false) } {
            Ok(()) => Ok(done as usize),
            Err(_) => Err(OverlappedOutcome::Failed),
        };
    }

    let wait = unsafe { WaitForSingleObject(event, timeout_ms) };
    if wait != WAIT_OBJECT_0 {
        // 超时（或等待本身失败）：请求取消未完成的 IO，但**必须等取消真正完成**
        // 才能返回。`CancelIoEx` 只是发起取消，IRP 在内核/驱动里完成之前仍可能
        // 写入 OVERLAPPED 结构、读写缓冲区并置位事件对象；若此时直接返回，调用方
        // 会随即 CloseHandle(event) 且栈上的 OVERLAPPED / 读缓冲区 / 写切片随之
        // 释放，内核的迟到写入就落到已释放内存上（use-after-free）。
        // `GetOverlappedResult(bWait = TRUE)` 会阻塞到该 IRP 真正完成（取消完成
        // 时返回 ERROR_OPERATION_ABORTED，竞态下也可能刚好正常完成），此后
        // OVERLAPPED 与缓冲区才不再被内核引用。结果本身忽略：语义仍是超时，
        // 绝不重发（计划 §3.2）。
        unsafe {
            let _ = CancelIoEx(handle, Some(overlapped));
            let mut transferred: u32 = 0;
            let _ = GetOverlappedResult(handle, overlapped, &mut transferred, true);
        }
        return Err(if wait == WAIT_TIMEOUT {
            OverlappedOutcome::Timeout
        } else {
            OverlappedOutcome::Failed
        });
    }
    let mut done: u32 = 0;
    match unsafe { GetOverlappedResult(handle, overlapped, &mut done, false) } {
        Ok(()) => Ok(done as usize),
        Err(_) => Err(OverlappedOutcome::Failed),
    }
}

/// 让 `BOOLEAN` / `WIN32_ERROR` 在测试里可比较的小工具（避免在测试中引入 windows 类型）。
pub fn win32_error_is(error: WIN32_ERROR, expected: WIN32_ERROR) -> bool {
    error == expected
}

/// 把 `BOOLEAN` 转 bool，供上层诊断用。
pub fn boolean_ok(value: BOOLEAN) -> bool {
    value.as_bool()
}

/// 未使用的 `GUID` 引用占位，确保 `windows::core::GUID` 在非测试构建下也被链接。
#[allow(dead_code)]
fn _guid_marker(_value: GUID) {}
