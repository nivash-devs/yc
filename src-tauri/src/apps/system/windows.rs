use super::Window;
use crate::apps::node::{Area, Kind, Node, View};
use anyhow::{Result, bail};
use std::sync::Once;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT};
use windows::Win32::Globalization::GetUserDefaultGeoName;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoIncrementMTAUsage};
use windows::Win32::System::Power::{
    CallNtPowerInformation, DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, POWERBROADCAST_SETTING,
    PowerSettingRegisterNotification, SystemExecutionState,
};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, OpenInputDesktop,
};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetLastInputInfo, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, LASTINPUTINFO, MOUSE_EVENT_FLAGS,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput, VIRTUAL_KEY,
};
use windows::Win32::UI::Shell::{
    QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DEVICE_NOTIFY_CALLBACK, EnumWindows, GetCursorPos, GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible, OBJID_CLIENT, SW_RESTORE, SW_SHOWMINNOACTIVE, SetCursorPos, SetForegroundWindow,
    ShowWindow,
};
use windows::core::{BOOL, Interface, PWSTR};

type Element = IUIAutomationElement;

/// What a window showed at one moment.
pub struct Snapshot {
    /// All sizes are what they would be on a screen that makes nothing bigger
    pub view: View,
    /// How much bigger the screen makes everything
    pub scale: f32,
    elements: Vec<Element>,
}

// Objects of the multithreaded apartment may be used from any thread
unsafe impl Send for Snapshot {}

impl Snapshot {
    /// Presses a button or opens a row without the mouse, if the app allows that.
    pub fn press(&self, at: usize) -> bool {
        let Some(element) = self.elements.get(at) else { return false };
        unsafe {
            if let Ok(button) = element.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
                return button.Invoke().is_ok();
            }
            let old =
                element.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId);
            old.is_ok_and(|old| {
                old.CurrentDefaultAction().is_ok_and(|a| !a.is_empty()) && old.DoDefaultAction().is_ok()
            })
        }
    }
}

fn automation() -> Result<IUIAutomation> {
    static READY: Once = Once::new();
    unsafe {
        READY.call_once(|| {
            let _ = CoIncrementMTAUsage();
        });
        let automation: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        // A window that hangs must not take the app with it
        if let Ok(patient) = automation.cast::<IUIAutomation2>() {
            let _ = patient.SetConnectionTimeout(2000);
            let _ = patient.SetTransactionTimeout(6000);
        }
        Ok(automation)
    }
}

/// Every window a person could use, from the front to the back.
pub fn windows() -> Vec<Window> {
    unsafe extern "system" fn each(window: HWND, list: LPARAM) -> BOOL {
        let list = unsafe { &mut *(list.0 as *mut Vec<Window>) };
        if unsafe { IsWindowVisible(window) }.as_bool()
            && let Some(window) = describe(window)
        {
            list.push(window);
        }
        true.into()
    }
    let mut list: Vec<Window> = Vec::new();
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut list as *mut _ as isize)) };
    list
}

/// One window by its number.
pub fn window(id: isize) -> Option<Window> {
    describe(HWND(id as _))
}

fn describe(window: HWND) -> Option<Window> {
    let mut title = [0u16; 400];
    let length = unsafe { GetWindowTextW(window, &mut title) }.max(0) as usize;
    if length == 0 {
        return None;
    }
    let title = String::from_utf16_lossy(&title[..length]);
    let is_minimized = unsafe { IsIconic(window) }.as_bool();
    Some(Window { id: window.0 as isize, title, program: program(window)?, is_minimized })
}

fn program(window: HWND) -> Option<String> {
    unsafe {
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        let mut path = [0u16; 1024];
        let mut length = path.len() as u32;
        let found = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut length);
        let _ = CloseHandle(handle);
        found.ok()?;
        let path = String::from_utf16_lossy(&path[..length as usize]);
        path.rsplit('\\').next().map(str::to_string)
    }
}

/// Everything in a window, also while it is minimized or behind others.
pub fn snapshot(window: isize) -> Result<Snapshot> {
    const FEW: usize = 12;
    let automation = automation()?;
    let handle = HWND(window as _);
    let start = Instant::now();
    let scale = (unsafe { GetDpiForWindow(handle) }.max(96)) as f32 / 96.0;
    unsafe {
        let what = automation.CreateCacheRequest()?;
        for property in [
            UIA_NamePropertyId,
            UIA_BoundingRectanglePropertyId,
            UIA_ControlTypePropertyId,
            UIA_AutomationIdPropertyId,
            UIA_ClassNamePropertyId,
            UIA_AriaRolePropertyId,
        ] {
            what.AddProperty(property)?;
        }
        what.SetTreeFilter(&automation.RawViewCondition()?)?;
        what.SetTreeScope(TreeScope_Subtree)?;
        let is_page = automation
            .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_DocumentControlTypeId.0))?;
        let top = automation.ElementFromHandle(handle)?;
        loop {
            let page = top.FindFirst(TreeScope_Subtree, &is_page);
            if let Ok(found) = page.as_ref().unwrap_or(&top).BuildUpdatedCache(&what) {
                let mut snapshot = Snapshot { view: View::default(), scale, elements: Vec::new() };
                collect(&found, 0, &mut snapshot);
                // Browsers only describe a page once someone asks for it
                if snapshot.view.0.len() > FEW || start.elapsed() > Duration::from_secs(3) {
                    return Ok(snapshot);
                }
            } else if start.elapsed() > Duration::from_secs(3) {
                bail!("That window could not be read");
            }
            ask_old_way(handle);
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}

fn ask_old_way(window: HWND) {
    let mut old: Option<IAccessible> = None;
    let asked = unsafe {
        AccessibleObjectFromWindow(window, OBJID_CLIENT.0 as u32, &IAccessible::IID, &mut old as *mut _ as _)
    };
    if asked.is_ok()
        && let Some(old) = old
    {
        let _ = unsafe { old.get_accName(&VARIANT::from(0)) };
        let _ = unsafe { old.accFocus() };
    }
}

unsafe fn collect(element: &Element, depth: usize, into: &mut Snapshot) {
    const MOST: usize = 20_000;
    if into.elements.len() > MOST || depth > 120 {
        return;
    }
    unsafe {
        let text = |found: windows::core::Result<windows::core::BSTR>| {
            found.map(|t| t.display().to_string()).unwrap_or_default()
        };
        let role = text(element.CachedAriaRole());
        let area = element.CachedBoundingRectangle().unwrap_or_default();
        let scale = into.scale;
        let size = |pixels: i32| (pixels as f32 / scale).round() as i32;
        into.view.0.push(Node {
            depth,
            kind: kind(element.CachedControlType().unwrap_or_default(), &role),
            name: text(element.CachedName()),
            id: text(element.CachedAutomationId()),
            class: text(element.CachedClassName()),
            area: Area {
                left: size(area.left),
                top: size(area.top),
                right: size(area.right),
                bottom: size(area.bottom),
            },
        });
        into.elements.push(element.clone());
        let Ok(inside) = element.GetCachedChildren() else { return };
        for i in 0..inside.Length().unwrap_or(0) {
            if let Ok(child) = inside.GetElement(i) {
                collect(&child, depth + 1, into);
            }
        }
    }
}

fn kind(control: UIA_CONTROLTYPE_ID, role: &str) -> Kind {
    match role {
        "banner" => return Kind::Banner,
        "heading" => return Kind::Heading,
        "row" | "gridcell" => return Kind::Row,
        "grid" => return Kind::Grid,
        _ => {}
    }
    match control {
        c if c == UIA_DocumentControlTypeId => Kind::Page,
        c if c == UIA_DataGridControlTypeId || c == UIA_TableControlTypeId => Kind::Grid,
        c if c == UIA_DataItemControlTypeId => Kind::Row,
        c if c == UIA_ListItemControlTypeId || c == UIA_TreeItemControlTypeId => Kind::Item,
        c if c == UIA_ButtonControlTypeId => Kind::Button,
        c if c == UIA_HyperlinkControlTypeId => Kind::Link,
        c if c == UIA_TextControlTypeId => Kind::Text,
        c if c == UIA_ImageControlTypeId => Kind::Picture,
        c if c == UIA_EditControlTypeId => Kind::Box,
        _ => Kind::Other,
    }
}

/// When the last click or scroll of this app was, so it is not taken for the user's.
static OWN: AtomicU32 = AtomicU32::new(0);
static OWN_CURSOR: AtomicU64 = AtomicU64::new(0);

fn send(inputs: &[INPUT]) -> bool {
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) } == inputs.len() as u32;
    OWN.store(unsafe { GetTickCount() }, Ordering::SeqCst);
    sent
}

fn mouse(flags: MOUSE_EVENT_FLAGS, by: i32) -> INPUT {
    let mi = MOUSEINPUT { dwFlags: flags, mouseData: by as u32, ..Default::default() };
    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } }
}

fn point_at((x, y): (i32, i32)) -> bool {
    let moved = unsafe { SetCursorPos(x, y) }.is_ok();
    OWN_CURSOR.store((x as u32 as u64) << 32 | y as u32 as u64, Ordering::SeqCst);
    moved
}

pub fn click(at: (i32, i32)) -> bool {
    point_at(at) && send(&[mouse(MOUSEEVENTF_LEFTDOWN, 0), mouse(MOUSEEVENTF_LEFTUP, 0)])
}

/// Up is positive.
pub fn scroll(at: (i32, i32), notches: i32) -> bool {
    point_at(at) && send(&[mouse(MOUSEEVENTF_WHEEL, notches * 120)])
}

/// How long nobody touched the computer. The app's own clicks do not count while it is reading.
pub fn idle() -> Duration {
    let mut last = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    let _ = unsafe { GetLastInputInfo(&mut last) };
    Duration::from_millis(unsafe { GetTickCount() }.wrapping_sub(last.dwTime) as u64)
}

/// If the user touched the mouse or the keyboard after the last click of this app.
pub fn user_is_back() -> bool {
    let mut last = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    let _ = unsafe { GetLastInputInfo(&mut last) };
    let after = last.dwTime.wrapping_sub(OWN.load(Ordering::SeqCst)) as i32;
    if after > 60 {
        return true;
    }
    let mut now = POINT::default();
    let own = OWN_CURSOR.load(Ordering::SeqCst);
    unsafe { GetCursorPos(&mut now) }.is_ok()
        && own != 0
        && ((now.x - (own >> 32) as u32 as i32).abs() > 3 || (now.y - own as u32 as i32).abs() > 3)
}

/// If the user took the mouse somewhere else since the last click of this app. A hand that only rests on it wobbles.
pub fn mouse_was_taken() -> bool {
    const WOBBLE: i32 = 160;
    let mut now = POINT::default();
    let own = OWN_CURSOR.load(Ordering::SeqCst);
    unsafe { GetCursorPos(&mut now) }.is_ok()
        && own != 0
        && ((now.x - (own >> 32) as u32 as i32).abs() > WOBBLE || (now.y - own as u32 as i32).abs() > WOBBLE)
}

/// What to put back when the reading is over.
pub struct Before {
    front: isize,
    cursor: POINT,
    was_minimized: bool,
}

/// Brings a window to the front. The user does not mind, because they asked for it or are not there.
pub fn raise(window: &Window) -> Option<Before> {
    let handle = HWND(window.id as _);
    unsafe {
        let mut before = Before {
            front: GetForegroundWindow().0 as isize,
            cursor: POINT::default(),
            was_minimized: IsIconic(handle).as_bool(),
        };
        let _ = GetCursorPos(&mut before.cursor);
        if before.was_minimized {
            let _ = ShowWindow(handle, SW_RESTORE);
        }
        // Windows lets an app bring something to the front after a key press, and no keyboard has this key
        let ki = KEYBDINPUT { wVk: VIRTUAL_KEY(0xE8), ..Default::default() };
        send(&[INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }]);
        let _ = SetForegroundWindow(handle);
        OWN_CURSOR.store(0, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(700));
        (GetForegroundWindow() == handle).then_some(before)
    }
}

pub fn put_back(window: &Window, before: Before, user_is_back: bool) {
    let handle = HWND(window.id as _);
    unsafe {
        if before.was_minimized {
            let _ = ShowWindow(handle, SW_SHOWMINNOACTIVE);
        }
        if user_is_back {
            return;
        }
        let _ = SetCursorPos(before.cursor.x, before.cursor.y);
        let _ = SetForegroundWindow(HWND(before.front as _));
    }
}

pub fn is_in_front(window: &Window) -> bool {
    unsafe { GetForegroundWindow() }.0 as isize == window.id
}

/// If the mouse can be used without disturbing anyone. Not while the screen is locked or off, and not while a film
/// or a game runs.
pub fn may_use_mouse() -> bool {
    unsafe {
        let Ok(desktop) = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) else { return false };
        let _ = CloseDesktop(desktop);
        is_screen_on() && !is_watching()
    }
}

/// A film keeps the screen on, and so do slides and games.
fn is_watching() -> bool {
    let mut state = 0u32;
    let asked = unsafe {
        CallNtPowerInformation(
            SystemExecutionState,
            None,
            0,
            Some(&mut state as *mut u32 as _),
            size_of::<u32>() as u32,
        )
    };
    const DISPLAY_REQUIRED: u32 = 2;
    if asked.is_ok() && state & DISPLAY_REQUIRED != 0 {
        return true;
    }
    unsafe { SHQueryUserNotificationState() }
        .is_ok_and(|s| [QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN].contains(&s))
}

fn is_screen_on() -> bool {
    static ON: AtomicBool = AtomicBool::new(true);
    static READY: Once = Once::new();
    unsafe extern "system" fn changed(_: *const std::ffi::c_void, _: u32, setting: *const std::ffi::c_void) -> u32 {
        const CHANGED: usize = 0;
        let setting = setting as *const POWERBROADCAST_SETTING;
        if setting as usize != CHANGED {
            ON.store(unsafe { (*setting).Data[0] } != 0, Ordering::SeqCst);
        }
        0
    }
    READY.call_once(|| {
        let mut subscription =
            DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS { Callback: Some(changed), Context: std::ptr::null_mut() };
        let mut handle = std::ptr::null_mut();
        // It answers at once with how things are right now
        let _ = unsafe {
            PowerSettingRegisterNotification(
                &GUID_CONSOLE_DISPLAY_STATE,
                DEVICE_NOTIFY_CALLBACK,
                windows::Win32::Foundation::HANDLE(&mut subscription as *mut _ as _),
                &mut handle,
            )
        };
    });
    ON.load(Ordering::SeqCst)
}

/// Where the user lives, for the way dates are written.
pub fn region() -> Option<String> {
    let mut name = [0u16; 10];
    let length = unsafe { GetUserDefaultGeoName(&mut name) };
    (length > 1).then(|| String::from_utf16_lossy(&name[..length as usize - 1]))
}

/// The size of a window on the screen.
pub fn area(window: isize) -> Area {
    let mut area = RECT::default();
    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowRect(HWND(window as _), &mut area) };
    Area { left: area.left, top: area.top, right: area.right, bottom: area.bottom }
}

/// Windows lets every app do that.
pub fn may_read_windows() -> bool {
    true
}
