use super::{SECRET, Window};
use crate::apps::node::{Area, Kind, Node, View};
use anyhow::{Result, bail};
use image::RgbaImage;
use std::sync::{Arc, Once};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{COLORREF, CloseHandle, HWND, LPARAM, POINT, RECT};
use windows::Win32::Globalization::GetUserDefaultGeoName;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleBitmap, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDC, GetDIBits, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, ReleaseDC,
    SelectObject,
};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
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
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput, VIRTUAL_KEY,
};
use windows::Win32::UI::Shell::{
    QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DEVICE_NOTIFY_CALLBACK, EVENT_OBJECT_SHOW, EnumWindows, OBJID_WINDOW, GA_ROOT, GetAncestor, GetCursorPos, GetForegroundWindow, GetWindowRect,
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, IsZoomed, OBJID_CLIENT, SET_WINDOW_POS_FLAGS,
    HWND_BOTTOM, SW_RESTORE, SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetCursorPos, SetForegroundWindow, SetWindowPos,
    GWL_EXSTYLE, GetLayeredWindowAttributes, GetWindowLongPtrW, HWND_NOTOPMOST, HWND_TOPMOST, LWA_ALPHA,
    SetLayeredWindowAttributes, SetWindowLongPtrW, ShowWindow, WS_EX_LAYERED, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WindowFromPoint,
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

    /// Picks a row of a list, like a file in a folder. The chats of WhatsApp say they can be pressed too, but nothing
    /// happens then.
    pub fn pick(&self, at: usize) -> bool {
        let row = self.elements.get(at).and_then(|element| unsafe {
            element.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId).ok()
        });
        match row {
            Some(row) => unsafe { row.Select() }.is_ok(),
            None => self.press(at),
        }
    }

    /// If something is on or picked, or what is written in a box.
    pub fn state(&self, at: usize) -> Option<String> {
        let element = self.elements.get(at)?;
        let kind = self.view.0.get(at)?.kind;
        unsafe {
            if kind == Kind::Box {
                if element.CurrentIsPassword().is_ok_and(|p| p.as_bool()) {
                    return Some(SECRET.into());
                }
                let value: IUIAutomationValuePattern = element.GetCurrentPatternAs(UIA_ValuePatternId).ok()?;
                return Some(value.CurrentValue().ok()?.display().to_string()).filter(|v| !v.trim().is_empty());
            }
            if let Ok(toggle) = element.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) {
                return Some(if toggle.CurrentToggleState().ok()? == ToggleState_On { "on" } else { "off" }.into());
            }
            let row: IUIAutomationSelectionItemPattern =
                element.GetCurrentPatternAs(UIA_SelectionItemPatternId).ok()?;
            row.CurrentIsSelected().is_ok_and(|s| s.as_bool()).then(|| "picked".into())
        }
    }

    /// Scrolls something into sight inside its own window, without the mouse. Also if that window is behind others.
    pub fn show(&self, at: usize) -> bool {
        self.elements.get(at).is_some_and(|element| unsafe {
            element
                .GetCurrentPatternAs::<IUIAutomationScrollItemPattern>(UIA_ScrollItemPatternId)
                .is_ok_and(|part| part.ScrollIntoView().is_ok())
        })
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
            // Otherwise whatever is pressed takes the keyboard, and its window jumps in front of what the user does
            let _ = patient.SetAutoSetFocus(false);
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
/// Only the page, if there is one.
pub fn snapshot(window: isize) -> Result<Snapshot> {
    look(window, true)
}

/// With the tabs, menus and buttons around the page.
pub fn snapshot_whole(window: isize) -> Result<Snapshot> {
    look(window, false)
}

fn look(window: isize, only_page: bool) -> Result<Snapshot> {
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
            UIA_IsOffscreenPropertyId,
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
            let part = page.as_ref().ok().filter(|_| only_page).unwrap_or(&top);
            if let Ok(found) = part.BuildUpdatedCache(&what) {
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
            is_hidden: element.CachedIsOffscreen().is_ok_and(|off| off.as_bool()),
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
        c if c == UIA_ButtonControlTypeId || c == UIA_SplitButtonControlTypeId => Kind::Button,
        c if c == UIA_CheckBoxControlTypeId || c == UIA_RadioButtonControlTypeId => Kind::Choice,
        c if c == UIA_TabItemControlTypeId || c == UIA_MenuItemControlTypeId => Kind::Choice,
        c if c == UIA_HyperlinkControlTypeId => Kind::Link,
        c if c == UIA_TextControlTypeId => Kind::Text,
        c if c == UIA_ImageControlTypeId => Kind::Picture,
        // A search field with suggestions, like the one of YouTube, says it is a combo box
        c if c == UIA_EditControlTypeId || c == UIA_ComboBoxControlTypeId => Kind::Box,
        _ => Kind::Other,
    }
}

/// What a window looks like, also behind others. Nothing if it is minimized, because then nobody draws it.
pub fn picture(window: isize) -> Option<RgbaImage> {
    let handle = HWND(window as _);
    if unsafe { IsIconic(handle) }.as_bool() {
        return None;
    }
    let area = area(window);
    let (width, height) = (area.width(), area.height());
    if width < 40 || height < 40 || width > 20_000 || height > 20_000 {
        return None;
    }
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    // Also what the graphics card draws
    const EVERYTHING: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);
    let is_done = unsafe {
        let screen = GetDC(None);
        let copy = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let old = SelectObject(copy, bitmap.into());
        let is_drawn = PrintWindow(handle, copy, EVERYTHING).as_bool();
        SelectObject(copy, old);
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Negative means the first row is the top one
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let rows = GetDIBits(copy, bitmap, 0, height as u32, Some(pixels.as_mut_ptr() as _), &mut info, DIB_RGB_COLORS);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(copy);
        ReleaseDC(None, screen);
        is_drawn && rows > 0
    };
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    RgbaImage::from_raw(width as u32, height as u32, pixels).filter(|_| is_done)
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

pub fn cursor() -> (i32, i32) {
    let mut now = POINT::default();
    let _ = unsafe { GetCursorPos(&mut now) };
    (now.x, now.y)
}

pub fn move_to(at: (i32, i32)) -> bool {
    // A real move, so that what lies under the mouse notices it
    point_at(at) && send(&[mouse(MOUSEEVENTF_MOVE, 0)])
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
    /// Where the window was, if it had to be moved
    place: Option<RECT>,
}

/// Brings a window to the front. The user does not mind, because they asked for it or are not there.
pub fn raise(window: &Window) -> Option<Before> {
    let handle = HWND(window.id as _);
    unsafe {
        let mut before = Before {
            front: GetForegroundWindow().0 as isize,
            cursor: POINT::default(),
            was_minimized: IsIconic(handle).as_bool(),
            place: None,
        };
        let _ = GetCursorPos(&mut before.cursor);
        if before.was_minimized {
            let _ = ShowWindow(handle, SW_RESTORE);
        }
        allow_front();
        let _ = SetForegroundWindow(handle);
        OWN_CURSOR.store(0, Ordering::SeqCst);
        before.place = into_view(handle);
        std::thread::sleep(Duration::from_millis(700));
        (GetForegroundWindow() == handle).then_some(before)
    }
}

const QUIETLY: SET_WINDOW_POS_FLAGS = SET_WINDOW_POS_FLAGS(SWP_NOZORDER.0 | SWP_NOACTIVATE.0);

/// Moves a window that hangs off the screen or behind the taskbar to where all of it can be clicked. Gives the place
/// it had.
fn into_view(window: HWND) -> Option<RECT> {
    /// Windows have a border that nobody sees
    const BORDER: i32 = 12;
    let (mut old, mut screen) = (RECT::default(), MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() });
    unsafe {
        if IsZoomed(window).as_bool() || GetWindowRect(window, &mut old).is_err() {
            return None;
        }
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        if !GetMonitorInfoW(monitor, &mut screen).as_bool() {
            return None;
        }
        let free = screen.rcWork;
        let is_in_view = old.left >= free.left - BORDER
            && old.top >= free.top - BORDER
            && old.right <= free.right + BORDER
            && old.bottom <= free.bottom + BORDER;
        if is_in_view {
            return None;
        }
        let (width, height) = ((old.right - old.left).min(free.right - free.left), (old.bottom - old.top).min(free.bottom - free.top));
        let left = old.left.clamp(free.left, free.right - width);
        let top = old.top.clamp(free.top, free.bottom - height);
        SetWindowPos(window, None, left, top, width, height, QUIETLY).is_ok().then_some(old)
    }
}

/// If the chats of a window can be opened while it is behind others.
pub const READS_COVERED: bool = true;

/// Opens a minimized window behind all others, so the user goes on with what they do.
pub fn open_behind(window: &Window) {
    let handle = HWND(window.id as _);
    unsafe {
        let _ = ShowWindow(handle, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(handle, Some(HWND_BOTTOM), 0, 0, 0, 0, IN_PLACE);
    }
    std::thread::sleep(Duration::from_millis(700));
}

/// How strong a window is painted while it is see-through, out of 255. Nobody sees that, and no app picks it by itself.
const FAINT: u8 = 1;
const IN_PLACE: SET_WINDOW_POS_FLAGS = SET_WINDOW_POS_FLAGS(SWP_NOMOVE.0 | SWP_NOSIZE.0 | SWP_NOACTIVATE.0);
const VEIL: isize = (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as isize;

/// Keeps a window over all others without anyone seeing it, and clicks go through to what is behind it. Most apps only
/// load older messages while their window can be seen, and this counts. Over when it is dropped, or as soon as the user
/// goes to the window.
pub struct Veil {
    window: Window,
    is_over: Arc<AtomicBool>,
}

impl Veil {
    pub fn over(window: &Window) -> Option<Self> {
        let handle = HWND(window.id as _);
        unsafe {
            let style = GetWindowLongPtrW(handle, GWL_EXSTYLE);
            // One that is painted in its own way or stays on top would not come back as it was
            let is_special = style & (VEIL | WS_EX_TOPMOST.0 as isize) != 0;
            if is_special || is_in_front(window) || IsIconic(handle).as_bool() {
                return None;
            }
            SetWindowLongPtrW(handle, GWL_EXSTYLE, style | VEIL);
            let is_faint = SetLayeredWindowAttributes(handle, COLORREF(0), FAINT, LWA_ALPHA).is_ok();
            if !is_faint || SetWindowPos(handle, Some(HWND_TOPMOST), 0, 0, 0, 0, IN_PLACE).is_err() {
                make_solid(window);
                return None;
            }
        }
        let is_over = Arc::new(AtomicBool::new(false));
        let (watched, stop) = (window.clone(), is_over.clone());
        std::thread::spawn(move || {
            /// Apps only check again if they can be seen when some window appears or moves, so they get told that one did
            const TELL_EVERY: Duration = Duration::from_secs(2);
            let mut told: Option<Instant> = None;
            while !stop.load(Ordering::SeqCst) {
                if is_in_front(&watched) {
                    make_solid(&watched);
                    return;
                }
                if told.is_none_or(|t| t.elapsed() > TELL_EVERY) {
                    told = Some(Instant::now());
                    unsafe { NotifyWinEvent(EVENT_OBJECT_SHOW, HWND(watched.id as _), OBJID_WINDOW.0, 0) };
                }
                std::thread::sleep(Duration::from_millis(40));
            }
        });
        Some(Self { window: window.clone(), is_over })
    }
}

impl Drop for Veil {
    fn drop(&mut self) {
        self.is_over.store(true, Ordering::SeqCst);
        make_solid(&self.window);
    }
}

/// If a window is see-through, also from before Entopia was started again.
pub fn is_see_through(window: &Window) -> bool {
    let handle = HWND(window.id as _);
    let mut alpha = 255;
    unsafe {
        GetWindowLongPtrW(handle, GWL_EXSTYLE) & VEIL == VEIL
            && GetLayeredWindowAttributes(handle, None, Some(&mut alpha), None).is_ok()
            && alpha == FAINT
    }
}

/// Makes a see-through window normal again, behind the others unless the user just went to it.
pub fn make_solid(window: &Window) {
    if !is_see_through(window) {
        return;
    }
    let handle = HWND(window.id as _);
    unsafe {
        let _ = SetWindowPos(handle, Some(HWND_NOTOPMOST), 0, 0, 0, 0, IN_PLACE);
        if !is_in_front(window) {
            let _ = SetWindowPos(handle, Some(HWND_BOTTOM), 0, 0, 0, 0, IN_PLACE);
        }
        let _ = SetLayeredWindowAttributes(handle, COLORREF(0), 255, LWA_ALPHA);
        SetWindowLongPtrW(handle, GWL_EXSTYLE, GetWindowLongPtrW(handle, GWL_EXSTYLE) & !VEIL);
    }
}

/// Starts an app and keeps its window behind all others, so the user goes on with what they do. Gives the window once it
/// is there.
pub fn start_behind(start: impl FnOnce() -> bool, is_it: impl Fn(&Window) -> bool) -> Option<Window> {
    /// The first start after an update takes long
    const LONGEST: Duration = Duration::from_secs(40);
    /// Many show a small window first, and then the real one
    const SETTLES: Duration = Duration::from_secs(4);
    let front = unsafe { GetForegroundWindow() };
    if !start() {
        return None;
    }
    let begin = Instant::now();
    let mut there: Option<(Window, Instant)> = None;
    while begin.elapsed() < LONGEST && there.as_ref().is_none_or(|(_, since)| since.elapsed() < SETTLES) {
        std::thread::sleep(Duration::from_millis(60));
        let Some(window) = windows().into_iter().find(&is_it) else { continue };
        let handle = HWND(window.id as _);
        let is_new = there.as_ref().is_none_or(|(w, _)| w.id != window.id);
        let is_in_front = is_in_front(&window);
        // Later on it only comes to the front because the user wants it there
        if is_new && window.is_minimized {
            open_behind(&window);
        } else if is_new || is_in_front && idle() > begin.elapsed() {
            unsafe {
                let _ = SetWindowPos(handle, Some(HWND_BOTTOM), 0, 0, 0, 0, IN_PLACE);
                if is_in_front {
                    allow_front();
                    let _ = SetForegroundWindow(front);
                }
            }
        }
        if is_new {
            there = Some((window, Instant::now()));
        }
    }
    there.map(|(window, _)| window)
}

/// Windows lets an app bring something to the front after a key press, and no keyboard has this key.
fn allow_front() {
    let ki = KEYBDINPUT { wVk: VIRTUAL_KEY(0xE8), ..Default::default() };
    send(&[INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }]);
}

pub fn minimize(window: &Window) {
    let _ = unsafe { ShowWindow(HWND(window.id as _), SW_SHOWMINNOACTIVE) };
}

/// If the user can see some of a window, and not only its edge.
pub fn is_seen(window: &Window) -> bool {
    let mut area = RECT::default();
    if unsafe { GetWindowRect(HWND(window.id as _), &mut area) }.is_err() {
        return false;
    }
    let part = |from: i32, to: i32, n: i32| from + (to - from) * n / 8;
    let mut spots = (1..8).flat_map(|x| (1..8).map(move |y| (x, y)));
    !window.is_minimized
        && spots.any(|(x, y)| is_over(window.id, (part(area.left, area.right, x), part(area.top, area.bottom, y))))
}

/// If a click there would reach this window, and not something that lies over it.
pub fn is_over(window: isize, (x, y): (i32, i32)) -> bool {
    unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT).0 as isize == window }
}

pub fn put_back(window: &Window, before: Before, user_is_back: bool) {
    let handle = HWND(window.id as _);
    unsafe {
        if let Some(p) = before.place.filter(|_| !user_is_back) {
            let _ = SetWindowPos(handle, None, p.left, p.top, p.right - p.left, p.bottom - p.top, QUIETLY);
        }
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
    if is_locked() {
        return false;
    }
    unsafe {
        let Ok(desktop) = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) else { return false };
        let _ = CloseDesktop(desktop);
        is_screen_on() && !is_watching()
    }
}

/// The picture with the time counts too. Windows only calls it locked once it wants the PIN, which can be minutes later,
/// and until then the picture is a window like any other.
pub fn is_locked() -> bool {
    let front = unsafe { GetForegroundWindow() };
    is_session_locked() || !front.is_invalid() && program(front).is_some_and(|p| p.eq_ignore_ascii_case("LockApp.exe"))
}

fn is_session_locked() -> bool {
    use windows::Win32::System::RemoteDesktop::{
        WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK, WTSFreeMemory, WTSINFOEXW, WTSQuerySessionInformationW, WTSSessionInfoEx,
    };
    unsafe {
        let (mut info, mut size) = (windows::core::PWSTR::null(), 0);
        if WTSQuerySessionInformationW(None, WTS_CURRENT_SESSION, WTSSessionInfoEx, &mut info, &mut size).is_err() {
            return false;
        }
        let is_whole = size as usize >= size_of::<WTSINFOEXW>();
        let is_locked = is_whole && {
            let info = (info.0 as *const WTSINFOEXW).read_unaligned();
            info.Level == 1 && info.Data.WTSInfoExLevel1.SessionFlags as u32 == WTS_SESSIONSTATE_LOCK
        };
        WTSFreeMemory(info.0 as _);
        is_locked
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
    let _ = unsafe { GetWindowRect(HWND(window as _), &mut area) };
    Area { left: area.left, top: area.top, right: area.right, bottom: area.bottom }
}

/// Windows lets every app do that.
pub fn may_read_windows() -> bool {
    true
}
