//! 诊断用的 UIA 文本转储。
//!
//! 只在 `--netease-probe` 里用：进程枚举被限制时，内存读不到曲目，但 UI 自动化
//! 仍可能拿到窗口里的文字。这里不做任何判断，只把元素名按顺序倒出来，让人看。
//!
//! Chromium 系窗口（网易云是 `OrpheusBrowserHost`）的辅助功能树是**惰性开启**的：
//! 第一次 `FindAll` 常常返回 0 个元素，等它把树建起来再查才有。所以这里重试几次，
//! 并把每次的元素数都打出来 —— 有数没名和有数有名是两种完全不同的结论。
#![cfg(windows)]

use std::time::Duration;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation, TreeScope_Descendants};

/// 重试次数与间隔：给 Chromium 建树留时间。
const ATTEMPTS: usize = 3;
const RETRY_DELAY: Duration = Duration::from_millis(400);

/// 查一次：返回（元素总数, 非空名字，最多 `limit` 条）。
fn collect(automation: &IUIAutomation, hwnd: HWND, limit: usize) -> (usize, Vec<String>) {
    let root = match unsafe { automation.ElementFromHandle(hwnd) } {
        Ok(value) => value,
        Err(err) => return (0, vec![format!("（ElementFromHandle 失败：{err}）")]),
    };
    let condition = match unsafe { automation.CreateTrueCondition() } {
        Ok(value) => value,
        Err(err) => return (0, vec![format!("（CreateTrueCondition 失败：{err}）")]),
    };
    let elements = match unsafe { root.FindAll(TreeScope_Descendants, &condition) } {
        Ok(value) => value,
        Err(err) => return (0, vec![format!("（FindAll 失败：{err}）")]),
    };
    let count = unsafe { elements.Length() }.unwrap_or(0).max(0) as usize;
    let mut names = Vec::new();
    for index in 0..count.min(limit) {
        let Ok(element) = (unsafe { elements.GetElement(index as i32) }) else {
            continue;
        };
        let Ok(name) = (unsafe { element.CurrentName() }) else {
            continue;
        };
        let name = name.to_string();
        if !name.trim().is_empty() {
            names.push(name);
        }
    }
    (count, names)
}

/// 按窗口类名转储：窗口信息 + 每次尝试的元素数 + 第一次拿到的名字。
pub fn dump_class(class_name: &str, limit: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let automation: IUIAutomation =
        match unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) } {
            Ok(value) => value,
            Err(err) => return vec![format!("（UIA 初始化失败：{err}）")],
        };
    for window in crate::win32::windows_of_class(class_name) {
        lines.push(format!(
            "window pid={} visible={} hwnd=0x{:x} title={:?}",
            window.pid, window.visible, window.raw, window.title
        ));
        let hwnd = HWND(window.raw as *mut core::ffi::c_void);
        let mut printed = false;
        for attempt in 0..ATTEMPTS {
            let (count, names) = collect(&automation, hwnd, limit);
            lines.push(format!("  attempt {attempt}: elements={count}"));
            if names.is_empty() {
                continue;
            }
            if !printed {
                for (index, name) in names.iter().enumerate() {
                    lines.push(format!("    #{index} {name}"));
                }
                printed = true;
            }
            break;
        }
        if !printed {
            lines.push("  （三次尝试都没有拿到非空名字）".to_string());
        }
        std::thread::sleep(RETRY_DELAY);
    }
    lines
}
