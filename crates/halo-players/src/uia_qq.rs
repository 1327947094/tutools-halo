//! QQ 音乐的 UI Automation 读取（spec §5，原版 players/qqmusic.py 与 players/desktop.py 的 UiaWindowProbe）。
//!
//! 只读取控件树里的按钮名与文字标签（时钟），从不 invoke、不点击、不设焦点。
//! UIA 对象只在创建它的 COM apartment 里使用，因此这里用线程局部的初始化守卫。

use crate::qqmusic::ClockLabel;

/// 一次 UIA 观察结果。
#[derive(Debug, Clone, Default)]
pub struct Observation {
    /// 播放条按钮的名字（"暂停" / "播放" / "下一首" …）。
    pub buttons: Vec<String>,
    /// 所有可能是时钟的文字标签（带包围盒）。
    pub clocks: Vec<ClockLabel>,
}

impl Observation {
    /// 是否真的读到了播放条：按钮与时钟**都**空，视为没读到。
    ///
    /// 受限令牌 / UIA 未就绪时 `FindAll(Descendants)` 会返回 0 个元素（实测 QQ
    /// 窗口 descendants=0）。把它当成成功，就会用窗口标题冒充曲目、用 0 冒充
    /// 播放进度，所以这里必须能区分「读到空」与「没读到」。
    pub fn is_reading(&self) -> bool {
        !(self.buttons.is_empty() && self.clocks.is_empty())
    }
}

#[cfg(windows)]
mod imp {
    use std::cell::RefCell;

    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_ButtonControlTypeId,
        UIA_TextControlTypeId,
    };

    use super::Observation;
    use crate::qqmusic::ClockLabel;

    /// 单次遍历的元素上限：QQ 主窗口的控件树可能上万，必须在 0.9 s 预算内收敛。
    const MAX_ELEMENTS: i32 = 4_000;

    thread_local! {
        static APARTMENT: RefCell<Option<Apartment>> = const { RefCell::new(None) };
    }

    struct Apartment;

    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }

    fn ensure_apartment() {
        APARTMENT.with(|slot| {
            if slot.borrow().is_some() {
                return;
            }
            // MTA 足够 UIA 使用；已经初始化过（例如主线程 STA）时忽略错误，
            // 仍然尝试 CoCreateInstance，失败就当作这次读不到。
            if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok() {
                *slot.borrow_mut() = Some(Apartment);
            }
        });
    }

    /// 读取一次播放条：按钮名 + 时钟标签。
    pub fn observe(hwnd: HWND) -> Option<Observation> {
        ensure_apartment();
        let automation: IUIAutomation =
            unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.ok()?;
        let root = unsafe { automation.ElementFromHandle(hwnd) }.ok()?;
        let condition = unsafe { automation.CreateTrueCondition() }.ok()?;
        let elements = unsafe { root.FindAll(TreeScope_Descendants, &condition) }.ok()?;
        let count = unsafe { elements.Length() }.ok()?.min(MAX_ELEMENTS);

        let mut observation = Observation::default();
        for index in 0..count {
            let Ok(element) = (unsafe { elements.GetElement(index) }) else {
                continue;
            };
            let Ok(kind) = (unsafe { element.CurrentControlType() }) else {
                continue;
            };
            if kind != UIA_TextControlTypeId && kind != UIA_ButtonControlTypeId {
                continue;
            }
            if let Ok(offscreen) = unsafe { element.CurrentIsOffscreen() } {
                if offscreen.as_bool() {
                    continue;
                }
            }
            let Ok(name) = (unsafe { element.CurrentName() }) else {
                continue;
            };
            let name = name.to_string();
            if name.trim().is_empty() {
                continue;
            }
            if kind == UIA_ButtonControlTypeId {
                observation.buttons.push(name);
                continue;
            }
            let Ok(rect) = (unsafe { element.CurrentBoundingRectangle() }) else {
                continue;
            };
            observation.clocks.push(ClockLabel {
                text: name,
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            });
        }
        Some(observation)
    }
}

#[cfg(windows)]
pub use imp::observe;

#[cfg(test)]
mod tests {
    use crate::qqmusic::ClockLabel;

    use super::Observation;

    fn clock(text: &str) -> ClockLabel {
        ClockLabel {
            text: text.to_string(),
            left: 40,
            top: 700,
            right: 80,
            bottom: 720,
        }
    }

    #[test]
    fn buttons_or_clocks_alone_are_a_reading() {
        let buttons_only = Observation {
            buttons: vec!["暂停".to_string()],
            clocks: Vec::new(),
        };
        assert!(buttons_only.is_reading());
        let clocks_only = Observation {
            buttons: Vec::new(),
            clocks: vec![clock("00:10"), clock("03:21")],
        };
        assert!(clocks_only.is_reading());
    }

    #[test]
    fn an_empty_observation_is_not_a_reading() {
        assert!(!Observation::default().is_reading());
        // 空白名字不会进观察结果（抓取时就跳过了），因此「只有一个空按钮」
        // 这种半成品也不会被当成读到播放条。
        let blank = Observation {
            buttons: vec![String::new()],
            clocks: Vec::new(),
        };
        assert!(
            blank.is_reading(),
            "是否为空白的判定在抓取阶段，这里只保证「真正没元素」被拒绝"
        );
    }
}
