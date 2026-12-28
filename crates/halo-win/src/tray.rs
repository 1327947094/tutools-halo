//! Win32 托盘图标：独立线程 + 隐藏窗口接收 Shell_NotifyIconW 回调。
//!
//! 线程只发事件（std mpsc），不碰 controller；菜单文案来自共享的 TrayState，
//! 由 UI 线程用 update_state 刷新，避免托盘线程读业务状态。

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_SETVERSION,
    NOTIFYICONDATAW, NOTIFYICON_VERSION_4,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW, GetWindowLongPtrW, LoadIconW,
    LoadImageW, PostMessageW, PostQuitMessage, RegisterClassW, SetForegroundWindow,
    SetWindowLongPtrW, ShowWindow, TrackPopupMenu, TranslateMessage, GWLP_USERDATA, HICON, HMENU,
    IDI_APPLICATION, IMAGE_ICON, LR_LOADFROMFILE, MENU_ITEM_FLAGS, MF_GRAYED, MF_SEPARATOR,
    MF_STRING, MSG, SW_SHOW, SW_SHOWNOACTIVATE, TPM_BOTTOMALIGN, TPM_RIGHTBUTTON, WM_APP, WM_CLOSE,
    WM_COMMAND, WM_CONTEXTMENU, WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_RBUTTONUP,
    WNDCLASSW, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
};

const WINDOW_CLASS: &str = "TutoolsHaloTrayWindow";
const WINDOW_TITLE: &str = "Tutools-Halo Tray";
const TRAY_UID: u32 = 1;
/// 托盘回调消息：WM_APP 段不会与 eframe 窗口的消息冲突。
const TRAY_CALLBACK: u32 = WM_APP + 1;
const MENU_SHOW: usize = 1;
const MENU_TOGGLE: usize = 2;
const MENU_QUIT: usize = 3;

/// 托盘唤醒回调：隐藏窗口不再重绘时，靠它把 UI 线程叫醒。
pub type TrayWake = Arc<dyn Fn(TrayEvent) + Send + Sync>;

/// 托盘菜单事件；UI 线程每帧 drain。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    /// 显示并聚焦主窗口。
    ShowWindow,
    /// 连接 / 断开设备。
    ToggleConnection,
    /// 退出应用。
    Quit,
}

/// 从托盘线程直接显示主窗口。
///
/// 隐藏到托盘后 eframe 的 viewport 命令要等下一次 update 才生效，而隐藏窗口
/// 恰好不再 update；这里用 Win32 直接 ShowWindow，让窗口先回到可见状态，
/// 事件循环才会继续派发重绘与关闭请求。
pub fn show_main_window(activate: bool) -> bool {
    unsafe {
        let title = HSTRING::from(halo_core::MAIN_WINDOW_TITLE);
        let Ok(hwnd) = FindWindowW(PCWSTR::null(), &title) else {
            return false;
        };
        if hwnd.is_invalid() {
            return false;
        }
        let command = if activate { SW_SHOW } else { SW_SHOWNOACTIVATE };
        let _ = ShowWindow(hwnd, command);
        if activate {
            let _ = SetForegroundWindow(hwnd);
        }
        true
    }
}

/// 托盘菜单里显示的设备状态。
#[derive(Debug, Clone)]
pub struct TrayState {
    pub device_label: String,
    pub connected: bool,
}

impl Default for TrayState {
    fn default() -> Self {
        Self {
            device_label: "未连接".to_string(),
            connected: false,
        }
    }
}

struct TrayCtx {
    events: Sender<TrayEvent>,
    state: Arc<Mutex<TrayState>>,
    wake: Arc<Mutex<Option<TrayWake>>>,
}

/// 托盘句柄：Drop 时删除图标、结束托盘线程。
pub struct Tray {
    hwnd: isize,
    state: Arc<Mutex<TrayState>>,
    events: Receiver<TrayEvent>,
    wake: Arc<Mutex<Option<TrayWake>>>,
    thread: Option<JoinHandle<()>>,
}

impl Tray {
    /// 启动托盘线程；窗口或图标创建失败时返回 None（调用方回落为无托盘运行）。
    pub fn spawn(icon_path: Option<&Path>) -> Option<Self> {
        let (events_tx, events_rx) = channel();
        let (ready_tx, ready_rx) = channel();
        let state = Arc::new(Mutex::new(TrayState::default()));
        let wake: Arc<Mutex<Option<TrayWake>>> = Arc::new(Mutex::new(None));
        let thread_state = state.clone();
        let thread_wake = wake.clone();
        let icon_path = icon_path.map(PathBuf::from);
        let thread = std::thread::Builder::new()
            .name("halo-tray".to_string())
            .spawn(move || {
                run_tray(
                    icon_path,
                    &ready_tx,
                    &events_tx,
                    &thread_state,
                    &thread_wake,
                )
            })
            .ok()?;
        match ready_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(hwnd)) => Some(Self {
                hwnd,
                state,
                events: events_rx,
                wake,
                thread: Some(thread),
            }),
            _ => {
                let _ = thread.join();
                None
            }
        }
    }

    /// 取一个托盘事件（无事件返回 None）。
    pub fn try_recv(&self) -> Option<TrayEvent> {
        self.events.try_recv().ok()
    }

    /// 设置唤醒回调：托盘线程发出事件后调用，用来叫醒隐藏窗口的 UI。
    pub fn set_wake<F>(&self, wake: F)
    where
        F: Fn(TrayEvent) + Send + Sync + 'static,
    {
        if let Ok(mut slot) = self.wake.lock() {
            *slot = Some(Arc::new(wake));
        }
    }

    /// 刷新菜单里的设备状态文案。
    pub fn update_state(&self, device_label: &str, connected: bool) {
        if let Ok(mut state) = self.state.lock() {
            state.device_label = device_label.to_string();
            state.connected = connected;
        }
    }

    /// 隐藏窗口句柄（调试/日志用）。
    pub fn hwnd(&self) -> isize {
        self.hwnd
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = PostMessageW(
                HWND(self.hwnd as *mut core::ffi::c_void),
                WM_CLOSE,
                WPARAM(0),
                LPARAM(0),
            );
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// 托盘自检：创建图标 -> 等待 300ms -> 删除图标，返回是否全程成功。
pub fn self_test() -> bool {
    let hinstance = match unsafe { GetModuleHandleW(None) } {
        Ok(module) => HINSTANCE(module.0),
        Err(_) => return false,
    };
    let Some(hwnd) = create_hidden_window(hinstance) else {
        return false;
    };
    let icon = load_icon(None);
    let data = icon_data(hwnd, icon.0, "Tutools-Halo 自检");
    let added = unsafe { Shell_NotifyIconW(NIM_ADD, &data).as_bool() };
    if added {
        let version = NOTIFYICONDATAW {
            uCallbackMessage: TRAY_CALLBACK,
            Anonymous: windows::Win32::UI::Shell::NOTIFYICONDATAW_0 {
                uVersion: NOTIFYICON_VERSION_4,
            },
            ..data
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &version);
        }
        std::thread::sleep(Duration::from_millis(300));
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
        }
    }
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    if icon.1 {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyIcon(icon.0);
        }
    }
    added
}

fn run_tray(
    icon_path: Option<PathBuf>,
    ready: &Sender<Result<isize, String>>,
    events: &Sender<TrayEvent>,
    state: &Arc<Mutex<TrayState>>,
    wake: &Arc<Mutex<Option<TrayWake>>>,
) {
    let hinstance = match unsafe { GetModuleHandleW(None) } {
        Ok(module) => HINSTANCE(module.0),
        Err(error) => {
            let _ = ready.send(Err(format!("GetModuleHandleW 失败：{error}")));
            return;
        }
    };
    let Some(hwnd) = create_hidden_window(hinstance) else {
        let _ = ready.send(Err("创建托盘隐藏窗口失败".to_string()));
        return;
    };
    let icon = load_icon(icon_path.as_deref());
    let data = icon_data(hwnd, icon.0, "Tutools-Halo");
    if !unsafe { Shell_NotifyIconW(NIM_ADD, &data).as_bool() } {
        let _ = ready.send(Err("Shell_NotifyIconW(NIM_ADD) 失败".to_string()));
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return;
    }
    let mut version = data;
    version.Anonymous = windows::Win32::UI::Shell::NOTIFYICONDATAW_0 {
        uVersion: NOTIFYICON_VERSION_4,
    };
    unsafe {
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &version);
    }

    let ctx = Box::new(TrayCtx {
        events: events.clone(),
        state: state.clone(),
        wake: wake.clone(),
    });
    let ctx_ptr = Box::into_raw(ctx);
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ctx_ptr as isize);
    }
    let _ = ready.send(Ok(hwnd.0 as isize));

    let mut msg = MSG::default();
    loop {
        let result = unsafe { GetMessageW(&mut msg, HWND::default(), 0, 0) };
        let code = result.0;
        if code == 0 || code == -1 {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Box::from_raw(ctx_ptr));
    }
    if icon.1 {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyIcon(icon.0);
        }
    }
}

fn create_hidden_window(hinstance: HINSTANCE) -> Option<HWND> {
    let class_name = HSTRING::from(WINDOW_CLASS);
    let window_name = HSTRING::from(WINDOW_TITLE);
    let wndclass = WNDCLASSW {
        hInstance: hinstance,
        lpfnWndProc: Some(wnd_proc),
        lpszClassName: PCWSTR(class_name.as_ptr()),
        ..Default::default()
    };
    let atom = unsafe { RegisterClassW(&wndclass) };
    if atom == 0 {
        // 类已注册（同进程重复 spawn）时继续；其它失败由 CreateWindowExW 暴露。
        let error = unsafe { windows::Win32::Foundation::GetLastError() };
        if error != windows::Win32::Foundation::ERROR_CLASS_ALREADY_EXISTS {
            return None;
        }
    }
    unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            &class_name,
            &window_name,
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            HWND::default(),
            HMENU::default(),
            hinstance,
            None,
        )
        .ok()
    }
}

fn load_icon(path: Option<&Path>) -> (HICON, bool) {
    if let Some(path) = path {
        if path.is_file() {
            let wide = HSTRING::from(path.to_string_lossy().to_string());
            if let Ok(handle) =
                unsafe { LoadImageW(None, &wide, IMAGE_ICON, 0, 0, LR_LOADFROMFILE) }
            {
                return (HICON(handle.0), true);
            }
        }
    }
    match unsafe { LoadIconW(None, IDI_APPLICATION) } {
        Ok(icon) => (icon, false),
        Err(_) => (HICON::default(), false),
    }
}

fn icon_data(hwnd: HWND, icon: HICON, tip: &str) -> NOTIFYICONDATAW {
    let mut data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: TRAY_CALLBACK,
        hIcon: icon,
        ..Default::default()
    };
    let wide: Vec<u16> = tip.encode_utf16().take(127).collect();
    data.szTip[..wide.len()].copy_from_slice(&wide);
    data
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ctx_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const TrayCtx;
    let ctx = if ctx_ptr.is_null() {
        None
    } else {
        Some(&*ctx_ptr)
    };
    match msg {
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        TRAY_CALLBACK => {
            if let Some(ctx) = ctx {
                match (lparam.0 as u32) & 0xFFFF {
                    WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(hwnd, ctx),
                    WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                        notify(ctx, TrayEvent::ShowWindow);
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            if let Some(ctx) = ctx {
                match wparam.0 & 0xFFFF {
                    MENU_SHOW => notify(ctx, TrayEvent::ShowWindow),
                    MENU_TOGGLE => notify(ctx, TrayEvent::ToggleConnection),
                    MENU_QUIT => notify(ctx, TrayEvent::Quit),
                    _ => {}
                }
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn notify(ctx: &TrayCtx, event: TrayEvent) {
    let _ = ctx.events.send(event);
    let wake = ctx.wake.lock().ok().and_then(|slot| slot.clone());
    if let Some(wake) = wake {
        wake(event);
    }
}

fn show_menu(hwnd: HWND, ctx: &TrayCtx) {
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };
    let (device_label, connected) = match ctx.state.lock() {
        Ok(state) => (state.device_label.clone(), state.connected),
        Err(_) => ("未知".to_string(), false),
    };
    let status = HSTRING::from(format!("设备：{device_label}"));
    let toggle = HSTRING::from(if connected {
        "断开连接"
    } else {
        "连接设备"
    });
    let _ = append(menu, MF_STRING, MENU_SHOW, &HSTRING::from("显示主窗口"));
    let _ = append(menu, MF_STRING | MF_GRAYED, 0, &status);
    let _ = append(menu, MF_STRING, MENU_TOGGLE, &toggle);
    let _ = append(menu, MF_SEPARATOR, 0, &HSTRING::from(""));
    let _ = append(menu, MF_STRING, MENU_QUIT, &HSTRING::from("退出"));
    let mut point = POINT::default();
    let _ = unsafe { GetCursorPos(&mut point) };
    let _ = unsafe { SetForegroundWindow(hwnd) };
    let _ = unsafe {
        TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
            point.x,
            point.y,
            0,
            hwnd,
            None,
        )
    };
    let _ = unsafe { DestroyMenu(menu) };
    let _ = unsafe { PostMessageW(hwnd, 0, WPARAM(0), LPARAM(0)) };
}

fn append(
    menu: HMENU,
    flags: MENU_ITEM_FLAGS,
    id: usize,
    text: &HSTRING,
) -> windows::core::Result<()> {
    unsafe { AppendMenuW(menu, flags, id, text) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_events_are_comparable() {
        assert_ne!(TrayEvent::ShowWindow, TrayEvent::Quit);
        assert_eq!(TrayEvent::ToggleConnection, TrayEvent::ToggleConnection);
    }

    #[test]
    fn icon_data_fills_size_and_tip() {
        let data = icon_data(HWND::default(), HICON::default(), "Tutools-Halo 正在运行");
        assert_eq!(data.cbSize as usize, std::mem::size_of::<NOTIFYICONDATAW>());
        assert_eq!(data.uID, TRAY_UID);
        assert_eq!(data.uCallbackMessage, TRAY_CALLBACK);
        let expected = "Tutools-Halo 正在运行";
        let tip = String::from_utf16_lossy(&data.szTip[..expected.encode_utf16().count()]);
        assert_eq!(tip, expected);
        assert!(data.uFlags.contains(NIF_TIP));
    }

    #[test]
    fn tray_icon_round_trip_works_on_this_desktop() {
        if std::env::var_os("HALO_SKIP_TRAY_TEST").is_some() {
            eprintln!("跳过：HALO_SKIP_TRAY_TEST 已设置（无桌面会话）");
            return;
        }
        assert!(self_test(), "托盘自检必须能 NIM_ADD/NIM_DELETE 成功");
    }
}
