//! Windows 只读探测的系统调用封装。
//!
//! 来源：`reports/spec_players.md` §6（网易云读进程内存）、§9（汽水 LMDB 文件）、
//! §10（酷我命名共享内存与窗口消息）、§5（QQ 音乐窗口枚举），以及原版
//! `players/netease.py`、`players/kuwo.py`、`players/desktop.py` 里对应片段。
//!
//! 三条纪律：
//!
//! 1. **只读**：这里只有 `PROCESS_VM_READ` 与 `FILE_MAP_READ`，没有任何写内存/写文件入口；
//! 2. 每个句柄都有 RAII 的 `Drop`，失败路径返回 `None`/`false`，不 panic；
//! 3. 枚举窗口只按类名过滤，绝不激活、移动或关闭别人的窗口。

use std::ffi::c_void;
use std::mem::size_of;

use parking_lot::Mutex;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, BOOL, HANDLE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Globalization::MultiByteToWideChar;
use windows::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Module32FirstW, Module32NextW, Process32FirstW, Process32NextW,
    MODULEENTRY32W, PROCESSENTRY32W, TH32CS_SNAPMODULE, TH32CS_SNAPMODULE32, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_READ,
};
use windows::Win32::System::ProcessStatus::EnumProcesses;
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW,
    PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
    IsWindowVisible, SendMessageTimeoutW, SMTO_ABORTIFHUNG, SMTO_ERRORONEXIT,
};

/// Windows 消息常量（不在 windows crate 的公共常量里，按 WinUser.h 抄写）。
pub const WM_COPYDATA: u32 = 0x004A;
pub const WM_HOTKEY: u32 = 0x0312;

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn utf16_to_string(buffer: &[u16]) -> String {
    let end = buffer
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

/// 一个进程的只读句柄；`Drop` 自动 `CloseHandle`。
#[derive(Debug)]
pub struct Process {
    handle: HANDLE,
    pub pid: u32,
}

impl Process {
    /// 打开进程。只请求读权限（`PROCESS_VM_READ`），绝不请求写权限。
    pub fn open(pid: u32) -> Option<Self> {
        let access: PROCESS_ACCESS_RIGHTS = PROCESS_VM_READ | PROCESS_QUERY_LIMITED_INFORMATION;
        let handle = unsafe { OpenProcess(access, false, pid) }.ok()?;
        Some(Self { handle, pid })
    }

    /// 精确读取 `buffer.len()` 字节；读不全就算失败（与原版一致）。
    pub fn read(&self, address: usize, buffer: &mut [u8]) -> bool {
        let mut read = 0usize;
        let result = unsafe {
            ReadProcessMemory(
                self.handle,
                address as *const c_void,
                buffer.as_mut_ptr() as *mut c_void,
                buffer.len(),
                Some(&mut read),
            )
        };
        result.is_ok() && read == buffer.len()
    }

    pub fn read_u64(&self, address: usize) -> Option<u64> {
        let mut buffer = [0u8; 8];
        self.read(address, &mut buffer)
            .then(|| u64::from_le_bytes(buffer))
    }

    pub fn read_f64(&self, address: usize) -> Option<f64> {
        let mut buffer = [0u8; 8];
        self.read(address, &mut buffer)
            .then(|| f64::from_le_bytes(buffer))
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.handle) };
    }
}

/// 本进程 pid。
pub fn current_pid() -> u32 {
    unsafe { GetCurrentProcessId() }
}

/// 本进程所在的会话 id。沙箱/不同登录会话会让进程互相看不见。
pub fn session_id(pid: u32) -> Option<u32> {
    let mut session = 0u32;
    unsafe { ProcessIdToSessionId(pid, &mut session) }.ok()?;
    Some(session)
}

/// 父进程 pid（只用于诊断：看 app 是被谁拉起来的）。
pub fn parent_pid(pid: u32) -> Option<u32> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.ok()?;
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut ok = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
    let mut found = None;
    while ok {
        if entry.th32ProcessID == pid {
            found = Some(entry.th32ParentProcessID);
            break;
        }
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        ok = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
    }
    let _ = unsafe { CloseHandle(snapshot) };
    found
}

/// 诊断：本进程的令牌与沙箱状态（只读）。
///
/// 回答「为什么同一个 exe 只看得见 30 来个进程」：完整性级别、是否提权、
/// 受限 SID 数量、是否在 job 对象里。全部只读，不改任何东西。
pub fn sandbox_report() -> Vec<String> {
    use windows::Win32::Security::{
        GetSidSubAuthority, GetTokenInformation, TokenElevation, TokenIntegrityLevel,
        TokenRestrictedSids, TOKEN_ELEVATION, TOKEN_GROUPS, TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
    };
    use windows::Win32::System::JobObjects::IsProcessInJob;
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let mut lines = Vec::new();
    let mut token = HANDLE::default();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_err() {
        lines.push("令牌：OpenProcessToken 失败".to_string());
        return lines;
    }
    let mut returned = 0u32;
    let mut buffer = [0u8; 256];
    let integrity = unsafe {
        GetTokenInformation(
            token,
            TokenIntegrityLevel,
            Some(buffer.as_mut_ptr() as *mut c_void),
            buffer.len() as u32,
            &mut returned,
        )
    };
    if integrity.is_ok() {
        let label = unsafe { &*(buffer.as_ptr() as *const TOKEN_MANDATORY_LABEL) };
        let rid = unsafe { *GetSidSubAuthority(label.Label.Sid, 0) };
        let name = match rid {
            0x0000 => "Untrusted",
            0x1000 => "Low",
            0x2000 => "Medium",
            0x3000 => "High",
            0x4000 => "System",
            _ => "其他",
        };
        lines.push(format!("完整性级别：{name}（0x{rid:04X}）"));
    } else {
        lines.push("完整性级别：读不到".to_string());
    }
    let mut elevation = TOKEN_ELEVATION::default();
    let elevated = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut c_void),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    };
    if elevated.is_ok() {
        lines.push(format!("已提权：{}", elevation.TokenIsElevated != 0));
    }
    let mut groups = [0u8; 512];
    let restricted = unsafe {
        GetTokenInformation(
            token,
            TokenRestrictedSids,
            Some(groups.as_mut_ptr() as *mut c_void),
            groups.len() as u32,
            &mut returned,
        )
    };
    if restricted.is_ok() {
        let groups = unsafe { &*(groups.as_ptr() as *const TOKEN_GROUPS) };
        lines.push(format!("受限 SID 数量：{}", groups.GroupCount));
    } else {
        lines.push("受限 SID 数量：读不到".to_string());
    }
    let mut in_job = BOOL(0);
    if unsafe { IsProcessInJob(GetCurrentProcess(), None, &mut in_job) }.is_ok() {
        lines.push(format!("在 job 对象里：{}", in_job.as_bool()));
    }
    let _ = unsafe { CloseHandle(token) };
    lines
}

/// Toolhelp 版的全进程列表，只给诊断用：和 `process_names()`（EnumProcesses）
/// 对拍，一眼看出哪条路被挡。
pub fn toolhelp_process_names() -> Vec<(u32, String)> {
    let mut result = Vec::new();
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return result;
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut ok = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
    while ok {
        result.push((entry.th32ProcessID, utf16_to_string(&entry.szExeFile)));
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        ok = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
    }
    let _ = unsafe { CloseHandle(snapshot) };
    result
}

/// 按可执行文件名（大小写不敏感）找进程 id。
pub fn process_ids(exe_name: &str) -> Vec<u32> {
    process_ids_where(|name| name.eq_ignore_ascii_case(exe_name))
}

/// 按谓词找进程 id（进程名大小写不敏感）。网易云 3.x 会起多个同前缀进程，
/// 名字精确匹配不够用。
pub fn process_ids_where(predicate: impl Fn(&str) -> bool) -> Vec<u32> {
    process_names()
        .into_iter()
        .filter(|(_, name)| predicate(name))
        .map(|(pid, _)| pid)
        .collect()
}

/// 全部进程的 `(pid, 可执行文件名)`。
///
/// 不用 Toolhelp：实测这台机器上 `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS)`
/// 在 release 里只返回 31 条（普通 cmd 里 `Get-Process` 有 384 条），
/// 很可能被安全软件 hook 了。`EnumProcesses` 走的是另一条内核路径，稳定得多；
/// 文件名用 `QueryFullProcessImageNameW` 取，系统进程打不开就跳过。
pub fn process_names() -> Vec<(u32, String)> {
    let mut pids = vec![0u32; 1024];
    let mut needed = 0u32;
    loop {
        let ok = unsafe { EnumProcesses(pids.as_mut_ptr(), (pids.len() * 4) as u32, &mut needed) };
        if ok.is_err() {
            return Vec::new();
        }
        if (needed as usize) < pids.len() * 4 {
            break;
        }
        // 缓冲区不够（进程数在枚举过程中变多）：翻倍重来。
        pids = vec![0u32; pids.len() * 2];
    }
    pids.truncate((needed as usize) / 4);
    pids.into_iter()
        .filter(|pid| *pid != 0)
        .filter_map(|pid| image_name(pid).map(|name| (pid, name)))
        .collect()
}

/// 单个进程的可执行文件名（不含路径）。打不开（系统进程 / 受保护进程）返回 `None`。
fn image_name(pid: u32) -> Option<String> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buffer = [0u16; 1024];
    let mut size = buffer.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut size,
        )
    };
    let _ = unsafe { CloseHandle(handle) };
    ok.ok()?;
    let path = String::from_utf16_lossy(&buffer[..size as usize]);
    Some(
        path.rsplit(['\\', '/'])
            .next()
            .unwrap_or(path.as_str())
            .to_string(),
    )
}

/// 已加载模块：基址、大小、磁盘路径。
#[derive(Debug, Clone)]
pub struct ModuleInfo {
    pub base: usize,
    pub size: u32,
    pub path: String,
}

/// 在指定进程里查一个模块（例如网易云的 `cloudmusic.dll`）。
pub fn module_info(pid: u32, module_name: &str) -> Option<ModuleInfo> {
    let snapshot =
        unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid) }.ok()?;
    let mut entry = MODULEENTRY32W {
        dwSize: size_of::<MODULEENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = None;
    let mut ok = unsafe { Module32FirstW(snapshot, &mut entry) }.is_ok();
    while ok {
        if utf16_to_string(&entry.szModule).eq_ignore_ascii_case(module_name) {
            found = Some(ModuleInfo {
                base: entry.modBaseAddr as usize,
                size: entry.modBaseSize,
                path: utf16_to_string(&entry.szExePath),
            });
            break;
        }
        entry.dwSize = size_of::<MODULEENTRY32W>() as u32;
        ok = unsafe { Module32NextW(snapshot, &mut entry) }.is_ok();
    }
    let _ = unsafe { CloseHandle(snapshot) };
    found
}

/// 顶层窗口。
#[derive(Debug, Clone)]
pub struct WindowInfo {
    /// 句柄按整数保存：`HWND` 内含裸指针，不能放进跨线程的静态缓冲。
    pub raw: usize,
    pub pid: u32,
    pub class: String,
    pub title: String,
    pub visible: bool,
}

impl WindowInfo {
    pub fn hwnd(&self) -> HWND {
        HWND(self.raw as *mut c_void)
    }
}

static WINDOW_SINK: Mutex<Vec<WindowInfo>> = Mutex::new(Vec::new());

unsafe extern "system" fn collect_window(hwnd: HWND, _lparam: LPARAM) -> BOOL {
    let mut class_buffer = [0u16; 256];
    let mut title_buffer = [0u16; 512];
    let class_len = unsafe { GetClassNameW(hwnd, &mut class_buffer) };
    let title_len = unsafe { GetWindowTextW(hwnd, &mut title_buffer) };
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    let window = WindowInfo {
        raw: hwnd.0 as usize,
        pid,
        class: utf16_to_string(&class_buffer[..class_len.max(0) as usize]),
        title: utf16_to_string(&title_buffer[..title_len.max(0) as usize]),
        visible: unsafe { IsWindowVisible(hwnd) }.as_bool(),
    };
    WINDOW_SINK.lock().push(window);
    BOOL(1)
}

/// 枚举当前所有顶层窗口（只读标题/类名/进程 id，不碰窗口状态）。
pub fn top_level_windows() -> Vec<WindowInfo> {
    let mut sink = WINDOW_SINK.lock();
    sink.clear();
    drop(sink);
    let _ = unsafe { EnumWindows(Some(collect_window), LPARAM(0)) };
    std::mem::take(&mut *WINDOW_SINK.lock())
}

/// 按窗口类名（大小写不敏感）筛顶层窗口。
pub fn windows_of_class(class_name: &str) -> Vec<WindowInfo> {
    top_level_windows()
        .into_iter()
        .filter(|window| window.class.eq_ignore_ascii_case(class_name))
        .collect()
}

/// 在指定进程集合里挑第一个匹配类名的顶层窗口。
pub fn window_of_class_for_pids(class_name: &str, pids: &[u32]) -> Option<WindowInfo> {
    windows_of_class(class_name)
        .into_iter()
        .find(|window| pids.contains(&window.pid))
}

/// 窗口矩形 `(left, top, right, bottom)`。
pub fn window_rect(hwnd: HWND) -> Option<(i32, i32, i32, i32)> {
    let mut rect = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut rect) }.ok()?;
    Some((rect.left, rect.top, rect.right, rect.bottom))
}

/// `SendMessageTimeoutW`：带超时，目标无响应时返回 false 而不是卡住。
pub fn send_message_timeout(hwnd: HWND, message: u32, wparam: usize, lparam: isize) -> bool {
    let flags = SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT;
    let mut result = 0usize;
    let delivered = unsafe {
        SendMessageTimeoutW(
            hwnd,
            message,
            WPARAM(wparam),
            LPARAM(lparam),
            flags,
            250,
            Some(&mut result),
        )
    };
    delivered.0 != 0
}

/// `WM_COPYDATA`：酷我暂停用的窄指令通道。
pub fn send_copy_data(hwnd: HWND, command: usize, payload: &[u8]) -> bool {
    #[repr(C)]
    struct CopyData {
        data: usize,
        bytes: u32,
        pointer: *mut c_void,
    }
    let mut block = CopyData {
        data: command,
        bytes: payload.len() as u32,
        pointer: payload.as_ptr() as *mut c_void,
    };
    let mut result = 0usize;
    let delivered = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&mut block as *mut CopyData as isize),
            SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
            250,
            Some(&mut result),
        )
    };
    delivered.0 != 0
}

/// `WM_HOTKEY`：把播放器自己注册的快捷键投递给它的窗口。
///
/// `lparam` 的高 16 位是虚拟键码（原版 `lParam = vk << 16`）。
pub fn send_hotkey(hwnd: HWND, hotkey_id: usize, virtual_key: u32) -> bool {
    send_message_timeout(
        hwnd,
        WM_HOTKEY,
        hotkey_id,
        (virtual_key as isize) << 16,
    )
}

/// 打开命名共享内存并复制前 `len` 字节（酷我 `kwplayobject.section`）。
pub fn named_shared_bytes(name: &str, len: usize) -> Option<Vec<u8>> {
    let name = wide(name);
    let handle = unsafe { OpenFileMappingW(FILE_MAP_READ.0, false, PCWSTR(name.as_ptr())) }.ok()?;
    let view = unsafe { MapViewOfFile(handle, FILE_MAP_READ, 0, 0, len) };
    if view.Value.is_null() {
        let _ = unsafe { CloseHandle(handle) };
        return None;
    }
    let mut buffer = vec![0u8; len];
    unsafe {
        std::ptr::copy_nonoverlapping(view.Value as *const u8, buffer.as_mut_ptr(), len);
        let _ = UnmapViewOfFile(view);
        let _ = CloseHandle(handle);
    }
    Some(buffer)
}

/// GB18030（代码页 54936）→ UTF-8；失败返回 `None`。
pub fn decode_gb18030(bytes: &[u8]) -> Option<String> {
    const GB18030: u32 = 54936;
    let flags = windows::Win32::Globalization::MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0);
    let needed = unsafe { MultiByteToWideChar(GB18030, flags, bytes, None) };
    if needed <= 0 {
        return None;
    }
    let mut buffer = vec![0u16; needed as usize];
    let written = unsafe { MultiByteToWideChar(GB18030, flags, bytes, Some(&mut buffer)) };
    if written <= 0 {
        return None;
    }
    buffer.truncate(written as usize);
    Some(String::from_utf16_lossy(&buffer))
}

/// `(`[`UTF-16`]`)` 字符串 → 窄字节（酷我 `WM_COPYDATA` 的 payload）。
pub fn utf16le_bytes(value: &str) -> Vec<u8> {
    value
        .encode_utf16()
        .flat_map(|unit| unit.to_le_bytes())
        .collect()
}
