use std::{ptr::null_mut, thread, time::Duration};

use once_cell::sync::OnceCell;
use tauri::AppHandle;
use windows::{
    core::Interface,
    Win32::{
        Foundation::{HINSTANCE, LPARAM, LRESULT, POINT, WPARAM},
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
                COINIT_APARTMENTTHREADED,
            },
            LibraryLoader::GetModuleHandleW,
        },
        UI::{
            Input::KeyboardAndMouse::VK_SPACE,
            Accessibility::{
                CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTextPattern,
                TreeScope_Descendants, UIA_IsTextPatternAvailablePropertyId, UIA_TextPatternId,
            },
            WindowsAndMessaging::{
                CallNextHookEx, GetMessageW, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK,
                KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN,
                WM_LBUTTONDOWN, WM_LBUTTONUP,
            },
        },
    },
};

type SelectionCallback = fn(&AppHandle, String, i32, i32);

static mut MOUSE_HOOK: HHOOK = HHOOK(null_mut());
static mut KEYBOARD_HOOK: HHOOK = HHOOK(null_mut());
static APP_HANDLE: OnceCell<AppHandle> = OnceCell::new();
static CALLBACK: OnceCell<SelectionCallback> = OnceCell::new();
static mut MOUSE_DOWN: POINT = POINT { x: 0, y: 0 };
static mut LAST_SELECTION_START_POINT: POINT = POINT { x: 0, y: 0 };
static mut LAST_SELECTION_POINT: POINT = POINT { x: 0, y: 0 };
static mut HAS_PENDING_SELECTION: bool = false;

pub fn start(app: AppHandle, callback: SelectionCallback) {
    let _ = APP_HANDLE.set(app);
    let _ = CALLBACK.set(callback);

    thread::spawn(|| unsafe {
        let module = GetModuleHandleW(None).unwrap_or_default();
        MOUSE_HOOK = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), Some(HINSTANCE(module.0)), 0)
            .unwrap_or_default();
        KEYBOARD_HOOK = SetWindowsHookExW(
            WH_KEYBOARD_LL,
            Some(keyboard_proc),
            Some(HINSTANCE(module.0)),
            0,
        )
            .unwrap_or_default();
        if MOUSE_HOOK.0.is_null() || KEYBOARD_HOOK.0.is_null() {
            return;
        }

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {}
    });
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let info = *(lparam.0 as *const MSLLHOOKSTRUCT);
        if wparam.0 as u32 == WM_LBUTTONDOWN {
            HAS_PENDING_SELECTION = false;
            MOUSE_DOWN = info.pt;
        } else if wparam.0 as u32 == WM_LBUTTONUP && looks_like_drag(MOUSE_DOWN, info.pt) {
            LAST_SELECTION_START_POINT = MOUSE_DOWN;
            LAST_SELECTION_POINT = info.pt;
            HAS_PENDING_SELECTION = true;
        }
    }

    CallNextHookEx(Some(MOUSE_HOOK), code, wparam, lparam)
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && wparam.0 as u32 == WM_KEYDOWN {
        let info = *(lparam.0 as *const KBDLLHOOKSTRUCT);
        if info.vkCode == VK_SPACE.0 as u32 && HAS_PENDING_SELECTION {
            HAS_PENDING_SELECTION = false;
            let start_point = LAST_SELECTION_START_POINT;
            let point = LAST_SELECTION_POINT;
            if let (Some(app), Some(callback)) = (APP_HANDLE.get().cloned(), CALLBACK.get().copied()) {
                thread::spawn(move || {
                    thread::sleep(Duration::from_millis(80));
                    if let Some(text) = read_selected_text(start_point, point) {
                        callback(&app, text, point.x, point.y);
                    }
                });
            }
            return LRESULT(1);
        }
    }

    CallNextHookEx(Some(KEYBOARD_HOOK), code, wparam, lparam)
}

fn looks_like_drag(start: POINT, end: POINT) -> bool {
    (start.x - end.x).abs() > 8 || (start.y - end.y).abs() > 8
}

fn read_selected_text(start_point: POINT, end_point: POINT) -> Option<String> {
    unsafe {
        if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
            return None;
        }
        let result = read_selected_text_inner(start_point, end_point);
        CoUninitialize();
        result
    }
}

unsafe fn read_selected_text_inner(start_point: POINT, end_point: POINT) -> Option<String> {
    let automation: IUIAutomation =
        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;

    for point in [end_point, start_point, midpoint(start_point, end_point)] {
        let from_point = automation.ElementFromPoint(point).ok();
        if let Some(element) = from_point {
            if element_matches_drag(&element, start_point, end_point) {
                if let Some(text) = read_from_element(&automation, &element) {
                    return Some(text);
                }
            }
        }
    }

    let focused = automation.GetFocusedElement().ok();
    if let Some(element) = focused {
        if element_matches_drag(&element, start_point, end_point) {
            if let Some(text) = read_from_element(&automation, &element) {
                return Some(text);
            }
        }
    }

    None
}

unsafe fn element_matches_drag(
    element: &IUIAutomationElement,
    start_point: POINT,
    end_point: POINT,
) -> bool {
    let Ok(rect) = element.CurrentBoundingRectangle() else {
        return true;
    };

    if rect.left == 0 && rect.top == 0 && rect.right == 0 && rect.bottom == 0 {
        return true;
    }

    let midpoint = midpoint(start_point, end_point);
    [start_point, end_point, midpoint]
        .iter()
        .any(|point| point_near_rect(*point, rect, 48))
}

fn point_near_rect(point: POINT, rect: windows::Win32::Foundation::RECT, margin: i32) -> bool {
    point.x >= rect.left - margin
        && point.x <= rect.right + margin
        && point.y >= rect.top - margin
        && point.y <= rect.bottom + margin
}

fn midpoint(start: POINT, end: POINT) -> POINT {
    POINT {
        x: start.x + (end.x - start.x) / 2,
        y: start.y + (end.y - start.y) / 2,
    }
}

unsafe fn read_from_element(
    automation: &IUIAutomation,
    element: &IUIAutomationElement,
) -> Option<String> {
    if let Some(text) = read_text_pattern(element) {
        return Some(text);
    }

    let condition = automation
        .CreatePropertyCondition(
            UIA_IsTextPatternAvailablePropertyId,
            &true.into(),
        )
        .ok()?;
    let descendants = element.FindAll(TreeScope_Descendants, &condition).ok()?;
    let count = descendants.Length().ok()?;
    for index in 0..count {
        let child = descendants.GetElement(index).ok()?;
        if let Some(text) = read_text_pattern(&child) {
            return Some(text);
        }
    }

    None
}

unsafe fn read_text_pattern(element: &IUIAutomationElement) -> Option<String> {
    let pattern = element.GetCurrentPattern(UIA_TextPatternId).ok()?;
    let text_pattern: IUIAutomationTextPattern = pattern.cast().ok()?;
    let ranges = text_pattern.GetSelection().ok()?;
    let count = ranges.Length().ok()?;
    let mut parts = Vec::new();

    for index in 0..count {
        let range = ranges.GetElement(index).ok()?;
        let bstr = range.GetText(-1).ok()?;
        let text = bstr.to_string();
        if !text.trim().is_empty() {
            parts.push(text.trim().to_string());
        }
    }

    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n"))
    }
}

#[allow(dead_code)]
pub fn stop() {
    unsafe {
        if !MOUSE_HOOK.0.is_null() {
            let _ = UnhookWindowsHookEx(MOUSE_HOOK);
            MOUSE_HOOK = HHOOK(null_mut());
        }
        if !KEYBOARD_HOOK.0.is_null() {
            let _ = UnhookWindowsHookEx(KEYBOARD_HOOK);
            KEYBOARD_HOOK = HHOOK(null_mut());
        }
    }
}
