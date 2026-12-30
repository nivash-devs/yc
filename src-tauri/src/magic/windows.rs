//! Everything the shortcuts need from Windows: the shortcut, the text around the box, and typing into it.
use super::page::Page;
use super::page::{ENOUGH, ENOUGH_BELOW, LONGEST, LONGEST_BELOW, join, main_part, plain};
use super::talk::{self, Line, Said};
use super::taps::{TAP, Taps};
use crate::apps;
use anyhow::{Context, Result, bail};
use image::{DynamicImage, RgbaImage};
use std::cell::RefCell;
use std::sync::Once;
use std::time::{Duration, Instant};
use tauri::{PhysicalPosition, WebviewWindow};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDC, GetDIBits, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoIncrementMTAUsage};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    AccessibleObjectFromWindow, CUIAutomation, IAccessible, IUIAutomation, IUIAutomationCacheRequest,
    IUIAutomationCondition, IUIAutomationElement, IUIAutomationTextPattern, IUIAutomationValuePattern,
    TreeScope_Subtree, UIA_BoundingRectanglePropertyId, UIA_ControlTypePropertyId, UIA_DocumentControlTypeId,
    UIA_EditControlTypeId, UIA_HasKeyboardFocusPropertyId, UIA_NamePropertyId, UIA_TextControlTypeId,
    UIA_TextPatternId, UIA_ValuePatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_A,
    VK_CONTROL, VK_LBUTTON, VK_LWIN, VK_MENU, VK_RBUTTON, VK_RWIN, VK_SHIFT, VK_V,
};
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT, RIDEV_INPUTSINK, RIM_TYPEKEYBOARD,
    RegisterRawInputDevices,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DispatchMessageW, EnumWindows,
    GetClassNameW, GetForegroundWindow, GetMessageW, GetWindowRect, GetWindowTextW, HWND_MESSAGE, IsWindowVisible, KillTimer, MSG,
    OBJID_CLIENT, RI_KEY_BREAK, RI_KEY_E0, RegisterClassW, SetForegroundWindow, SetTimer, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_INPUT, WM_TIMER, WNDCLASSW,
};
use windows::core::{BOOL, Interface, w};

/// How the shortcuts are called on this system
pub const KEY: &str = "right Alt";
pub const PASTE: &str = "Ctrl V";
pub const TRAY: &str = "the icon near the clock";
/// A key no keyboard has. Windows lets an app come to the front after a key press.
const NO_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);
/// Huge pages can take ages to walk through
const PATIENCE: Duration = Duration::from_millis(2500);

/// Where a box starts and ends on the screen, from the top.
#[derive(Clone, Copy, Default)]
struct Area {
    top: i32,
    bottom: i32,
}

impl From<RECT> for Area {
    fn from(r: RECT) -> Self {
        Self { top: r.top, bottom: r.bottom }
    }
}

/// The box the user is typing in.
pub struct Place {
    window: HWND,
    element: IUIAutomationElement,
    /// Text the user selected in it, as notes for the reply
    pub selected: String,
    /// All that stands in it
    pub written: String,
    /// What stands around it, in reading order
    pub around: String,
    /// The messages above it, if this is a chat
    pub said: Vec<Said>,
    /// If this is an app for chats, so nothing here is a mail
    pub is_chat: bool,
}

// Objects of the multithreaded apartment may be used from any thread
unsafe impl Send for Place {}
unsafe impl Sync for Place {}

pub enum Key {
    /// Just went down, which can still become a tap
    Down,
    Tapped,
    /// The key for an answer was tapped
    Answer,
    /// Still down, longer than a tap takes
    Held,
    /// Let go, after a tap too
    Up,
    Other,
}

struct Watch {
    /// The right Alt key
    right: Taps,
    /// The left one
    left: Taps,
    on_key: Box<dyn FnMut(Key)>,
}

thread_local! {
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

/// Runs until the app ends. Windows tells it about keys without letting it slow down or change them.
pub fn watch_keys(on_key: impl FnMut(Key) + 'static) {
    let watch = Watch { right: Taps::default(), left: Taps::default(), on_key: Box::new(on_key) };
    WATCH.with(|w| *w.borrow_mut() = Some(watch));
    unsafe {
        let class = w!("EntopiaKeys");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(on_message), lpszClassName: class, ..Default::default() });
        let (none, style) = (WINDOW_EX_STYLE::default(), WINDOW_STYLE::default());
        let Ok(window) = CreateWindowExW(none, class, class, style, 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None)
        else {
            return;
        };
        let keyboards = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 6, dwFlags: RIDEV_INPUTSINK, hwndTarget: window };
        if RegisterRawInputDevices(&[keyboards], size_of::<RAWINPUTDEVICE>() as u32).is_err() {
            return;
        }
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            DispatchMessageW(&message);
        }
    }
}

unsafe extern "system" fn on_message(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let at = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    if message == WM_TIMER {
        let _ = unsafe { KillTimer(Some(window), w.0) };
        WATCH.with(|watch| {
            if let Some(watch) = watch.borrow_mut().as_mut()
                && watch.right.is_held(at())
            {
                (watch.on_key)(Key::Held);
            }
        });
    } else if message == WM_INPUT
        && let Some((pressed, is_down)) = unsafe { key_of(HRAWINPUT(l.0 as _)) }
    {
        WATCH.with(|watch| {
            let mut watch = watch.borrow_mut();
            let Some(Watch { right: taps, left, on_key }) = watch.as_mut() else { return };
            // Only a press makes it a shortcut. On many keyboards the right Alt key also presses and lets go of Ctrl
            if pressed != Pressed::Right && is_down {
                taps.other();
                on_key(Key::Other);
            }
            if pressed != Pressed::Left && is_down {
                left.other();
            }
            match pressed {
                Pressed::Other => return,
                Pressed::Left => {
                    let is_new = is_down && !left.is_pressed();
                    // Alt and a click mean something in many apps
                    if left.key(is_down, at()) && unsafe { !has_clicked() } {
                        on_key(Key::Answer);
                    }
                    if is_new && unsafe { is_shortcut() || needs_alt() } {
                        left.other();
                    } else if is_new {
                        keep_menu_shut();
                        // Asking forgets the clicks before it
                        unsafe { has_clicked() };
                    }
                    return;
                }
                Pressed::Right => {}
            }
            let is_new = is_down && !taps.is_pressed();
            if is_new {
                keep_menu_shut();
            }
            if taps.key(is_down, at()) {
                on_key(Key::Tapped);
            }
            if is_new {
                unsafe { SetTimer(Some(window), 1, TAP as u32 + 20, None) };
                on_key(Key::Down);
            } else if !is_down {
                on_key(Key::Up);
            }
        });
    }
    unsafe { DefWindowProcW(window, message, w, l) }
}

#[derive(PartialEq)]
enum Pressed {
    Right,
    Left,
    Other,
}

/// Alt on its own opens the menu of an app and takes the cursor out of the box. With another key in between it doesn't.
fn keep_menu_shut() {
    press(&[(NO_KEY, true), (NO_KEY, false)]);
}

/// If Ctrl, Shift or the Windows key is down already, so Alt is part of a shortcut.
unsafe fn is_shortcut() -> bool {
    [VK_CONTROL, VK_SHIFT, VK_LWIN, VK_RWIN].into_iter().any(|key| unsafe { GetAsyncKeyState(key.0 as i32) } < 0)
}

/// Many people work in Excel, Word and PowerPoint with Alt and then letters, so the left one stays theirs there.
unsafe fn needs_alt() -> bool {
    let mut name = [0u16; 64];
    let length = unsafe { GetClassNameW(GetForegroundWindow(), &mut name) }.max(0) as usize;
    ["XLMAIN", "OpusApp", "PPTFrameClass"].contains(&String::from_utf16_lossy(&name[..length]).as_str())
}

/// If a button of the mouse was pressed since the last time this was asked.
unsafe fn has_clicked() -> bool {
    let is_pressed = |button: VIRTUAL_KEY| unsafe { GetAsyncKeyState(button.0 as i32) } != 0;
    // Both are asked, or one of them would remember an old click
    is_pressed(VK_LBUTTON) | is_pressed(VK_RBUTTON)
}

/// If it is one of the Alt keys, and if it went down. Nothing else about a key leaves this function.
unsafe fn key_of(handle: HRAWINPUT) -> Option<(Pressed, bool)> {
    let mut input = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    let header = size_of::<RAWINPUTHEADER>() as u32;
    let read = unsafe { GetRawInputData(handle, RID_INPUT, Some(&mut input as *mut _ as _), &mut size, header) };
    if read == u32::MAX || input.header.dwType != RIM_TYPEKEYBOARD.0 {
        return None;
    }
    let key = unsafe { input.data.keyboard };
    // 255 stands for half of a key that comes in two parts
    if key.VKey == 255 || key.VKey == NO_KEY.0 {
        return None;
    }
    let is_extended = key.Flags as u32 & RI_KEY_E0 != 0;
    let pressed = match key.VKey == VK_MENU.0 {
        true if is_extended => Pressed::Right,
        true => Pressed::Left,
        false => Pressed::Other,
    };
    Some((pressed, key.Flags as u32 & RI_KEY_BREAK == 0))
}

fn automation() -> Result<IUIAutomation> {
    static READY: Once = Once::new();
    unsafe {
        READY.call_once(|| {
            let _ = CoIncrementMTAUsage();
        });
        Ok(CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?)
    }
}

/// The first window with such a title, from the front to the back.
pub fn find(is_it: impl Fn(&str) -> bool) -> Option<isize> {
    struct Search<'a>(&'a dyn Fn(&str) -> bool, Option<isize>);
    unsafe extern "system" fn look_at(window: HWND, search: LPARAM) -> BOOL {
        let search = unsafe { &mut *(search.0 as *mut Search) };
        let mut title = [0u16; 400];
        let length = unsafe { GetWindowTextW(window, &mut title) }.max(0) as usize;
        if length > 0
            && unsafe { IsWindowVisible(window) }.as_bool()
            && (search.0)(&String::from_utf16_lossy(&title[..length]))
        {
            search.1 = Some(window.0 as isize);
        }
        search.1.is_none().into()
    }
    let mut search = Search(&is_it, None);
    // It reports an error when the search stops early
    let _ = unsafe { EnumWindows(Some(look_at), LPARAM(&mut search as *mut _ as isize)) };
    search.1
}

/// The start of the page in a window, like the newest mails of an inbox.
pub fn read_start(window: isize, most: usize) -> Result<String> {
    let automation = automation()?;
    let window = HWND(window as _);
    unsafe {
        let top = automation.ElementFromHandle(window)?;
        let find = Find::new(&automation)?;
        let page = VARIANT::from(UIA_DocumentControlTypeId.0);
        let is_page = automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &page)?;
        let start = Instant::now();
        while start.elapsed() < PATIENCE * 2 {
            if let Ok(page) = top.FindFirst(TreeScope_Subtree, &is_page) {
                let lines = find.texts(&page).unwrap_or_default();
                let edge = page.CurrentBoundingRectangle().unwrap_or_default().left;
                // The menu on the side is one or two words a line
                let is_menu = |l: &Line| l.text.split_whitespace().count() < 3 && l.right - edge < 260;
                let text = plain(&lines.into_iter().filter(|l| !is_menu(l)).collect::<Vec<_>>());
                if text.len() > 600 {
                    return Ok(text.chars().take(most).collect());
                }
            }
            wake(&automation, window, &top);
            std::thread::sleep(Duration::from_millis(250));
        }
    }
    bail!("I couldn't read your inbox. Check that you are signed in, then ask again")
}

/// The window in front, as a number that can go to other threads.
pub fn front() -> isize {
    unsafe { GetForegroundWindow() }.0 as isize
}

/// So what is opened next comes to the front and does not only blink in the taskbar.
pub fn let_others_to_front() {
    press(&[(NO_KEY, true), (NO_KEY, false)]);
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

pub fn to_front(window: isize) -> bool {
    let window = HWND(window as _);
    unsafe {
        if SetForegroundWindow(window).as_bool() {
            return true;
        }
        press(&[(NO_KEY, true), (NO_KEY, false)]);
        SetForegroundWindow(window).as_bool()
    }
}

/// The middle of a window.
fn middle(window: isize) -> (i32, i32) {
    let mut area = RECT::default();
    let _ = unsafe { GetWindowRect(HWND(window as _), &mut area) };
    ((area.left + area.right) / 2, (area.top + area.bottom) / 2)
}

pub fn is_in_front(panel: &WebviewWindow) -> bool {
    panel.hwnd().is_ok_and(|h| h.0 as isize == front())
}

pub fn focus(panel: &WebviewWindow) {
    if let Ok(window) = panel.hwnd() {
        to_front(window.0 as isize);
    }
    let _ = panel.set_focus();
}

pub fn show(panel: &WebviewWindow) {
    let _ = panel.show();
}

/// Moves the drawer to the left edge of the screen `over` is on, or keeps the screen it has.
pub fn put(panel: &WebviewWindow, height: f64, over: Option<isize>) {
    let monitor = over.and_then(|window| {
        let (x, y) = middle(window);
        let monitors = panel.available_monitors().unwrap_or_default();
        let on = |m: &&tauri::window::Monitor| {
            let (at, size) = (m.position(), m.size());
            (at.x..at.x + size.width as i32).contains(&x) && (at.y..at.y + size.height as i32).contains(&y)
        };
        monitors.iter().find(on).or(monitors.first()).cloned()
    });
    let Some(monitor) = monitor.or_else(|| panel.current_monitor().ok().flatten()) else { return };
    let work = monitor.work_area();
    let (top, room) = (work.position.y, work.size.height as i32);
    let height = (height * monitor.scale_factor()) as i32;
    let y = top + (room * 3 / 10).min((room - height).max(0));
    let _ = panel.set_position(PhysicalPosition::new(work.position.x, y));
}

/// Presses keys and lets go of them, in this order.
fn press(keys: &[(VIRTUAL_KEY, bool)]) -> bool {
    let keys: Vec<INPUT> = keys
        .iter()
        .map(|(key, is_down)| {
            let flags = if *is_down { KEYBD_EVENT_FLAGS::default() } else { KEYEVENTF_KEYUP };
            let ki = KEYBDINPUT { wVk: *key, dwFlags: flags, ..Default::default() };
            INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }
        })
        .collect();
    unsafe { SendInput(&keys, size_of::<INPUT>() as i32) == keys.len() as u32 }
}

fn press_ctrl(key: VIRTUAL_KEY) -> bool {
    press(&[(VK_CONTROL, true), (key, true), (key, false), (VK_CONTROL, false)])
}

/// The box the user is in, if there is one.
pub fn look() -> Result<Option<Place>> {
    let automation = automation()?;
    let window = unsafe { GetForegroundWindow() };
    // Browsers only describe their pages once someone asks, so the first try can come too early
    let start = Instant::now();
    let element = loop {
        if let Some(element) = focused(&automation, window) {
            if unsafe { element.CurrentIsPassword() }.is_ok_and(|p| p.as_bool()) {
                bail!("This looks like a password box, so I stay out of it");
            }
            if can_write(&element) {
                break element;
            }
            wake(&automation, window, &element);
        }
        if start.elapsed() > Duration::from_millis(3500) {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(150));
    };
    place(&automation, window, element).map(Some)
}

/// Where the cursor is. Some apps, like WhatsApp, are a web page inside of a normal window. They say that the window
/// has the focus, and only the page knows which box it is.
fn focused(automation: &IUIAutomation, window: HWND) -> Option<IUIAutomationElement> {
    unsafe {
        let element = automation.GetFocusedElement();
        if element.as_ref().is_ok_and(|e| can_write(e) || e.CurrentIsPassword().is_ok_and(|p| p.as_bool())) {
            return element.ok();
        }
        let is = |property, value: VARIANT| automation.CreatePropertyCondition(property, &value).ok();
        let is_page = is(UIA_ControlTypePropertyId, VARIANT::from(UIA_DocumentControlTypeId.0))?;
        let is_edit = is(UIA_ControlTypePropertyId, VARIANT::from(UIA_EditControlTypeId.0))?;
        let has_focus = is(UIA_HasKeyboardFocusPropertyId, VARIANT::from(true))?;
        let is_box = automation.CreateAndCondition(&has_focus, &is_edit).ok()?;
        let inside = automation
            .ElementFromHandle(window)
            .and_then(|top| top.FindFirst(TreeScope_Subtree, &is_page))
            .and_then(|page| page.FindFirst(TreeScope_Subtree, &is_box));
        inside.or(element).ok()
    }
}

fn place(automation: &IUIAutomation, window: HWND, element: IUIAutomationElement) -> Result<Place> {
    let area: Area = unsafe { element.CurrentBoundingRectangle() }.unwrap_or_default().into();
    let selected = selection(&element).unwrap_or_default();
    let written = written(&element).unwrap_or_default();
    let chat = apps::chat_in(window.0 as isize);
    let is_chat = chat.is_some();
    let told = chat.map(|(is_direct, messages)| talk::from_app(is_direct, messages)).unwrap_or_default();
    if !told.is_empty() {
        return Ok(Place { window, element, selected, written, around: String::new(), said: told, is_chat });
    }
    let (mut around, said) = text_around(automation, &element).unwrap_or_default();
    if around.trim().chars().count() < 20 {
        // Some apps draw their own text, so read it off the screen like a person would
        around = text_on_screen(window, area).unwrap_or_default();
    }
    Ok(Place { window, element, selected, written, around, said, is_chat })
}

#[cfg(test)]
impl Place {
    pub fn number(&self) -> isize {
        self.window.0 as isize
    }
}

/// The last box in a window, without it being in front.
#[cfg(test)]
pub fn look_at(title: &str) -> Result<Place> {
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    let automation = automation()?;
    let title = windows::core::HSTRING::from(title);
    let start = Instant::now();
    unsafe {
        let window = FindWindowW(None, &title)?;
        let top = automation.ElementFromHandle(window)?;
        loop {
            let every = automation.CreateTrueCondition()?;
            let all = top.FindAll(TreeScope_Subtree, &every)?;
            let boxes = (0..all.Length()?).rev().filter_map(|i| all.GetElement(i).ok());
            if let Some(element) = boxes
                .into_iter()
                .find(|e| can_write(e) && e.CurrentControlType().is_ok_and(|kind| kind == UIA_EditControlTypeId))
            {
                return place(&automation, window, element);
            }
            if start.elapsed() > Duration::from_secs(8) {
                bail!("no box in there");
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    }
}

/// Browsers start to describe a page when someone reads it like a screen reader does. Asking what has the focus
/// is not always enough for that.
fn wake(automation: &IUIAutomation, window: HWND, element: &IUIAutomationElement) {
    unsafe {
        let _ = element.CurrentName();
        let _ = text_pattern(element);
        // The old way in, which every browser and Electron app still answers
        let mut old: Option<IAccessible> = None;
        if AccessibleObjectFromWindow(window, OBJID_CLIENT.0 as u32, &IAccessible::IID, &mut old as *mut _ as _).is_ok()
            && let Some(old) = old
        {
            let _ = old.get_accName(&VARIANT::from(0));
            let _ = old.accFocus();
        }
        let Ok(top) = automation.ElementFromHandle(window) else { return };
        let page = VARIANT::from(UIA_DocumentControlTypeId.0);
        if let Ok(is_page) = automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &page)
            && let Ok(page) = top.FindFirst(TreeScope_Subtree, &is_page)
        {
            let _ = page.CurrentName();
            let _ = text_pattern(&page).map(|text| text.DocumentRange());
        }
    }
}

fn can_write(element: &IUIAutomationElement) -> bool {
    unsafe {
        if let Ok(value) = element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
            return value.CurrentIsReadOnly().is_ok_and(|r| !r.as_bool());
        }
        let kind = element.CurrentControlType().unwrap_or_default();
        kind == UIA_EditControlTypeId || kind == UIA_DocumentControlTypeId && text_pattern(element).is_some()
    }
}

fn text_pattern(element: &IUIAutomationElement) -> Option<IUIAutomationTextPattern> {
    unsafe { element.GetCurrentPatternAs(UIA_TextPatternId).ok() }
}

fn selection(element: &IUIAutomationElement) -> Option<String> {
    unsafe {
        let parts = text_pattern(element)?.GetSelection().ok()?;
        if parts.Length().ok()? == 0 {
            return None;
        }
        Some(parts.GetElement(0).ok()?.GetText(4000).ok()?.display().to_string())
    }
}

fn written(element: &IUIAutomationElement) -> Option<String> {
    unsafe {
        if let Some(text) = text_pattern(element) {
            return Some(text.DocumentRange().ok()?.GetText(6000).ok()?.display().to_string());
        }
        let value: IUIAutomationValuePattern = element.GetCurrentPatternAs(UIA_ValuePatternId).ok()?;
        Some(value.CurrentValue().ok()?.display().to_string())
    }
}

/// What a window shows, or only what is selected in it. It does not have to be in front.
pub fn read(window: isize) -> Result<Page> {
    if let Some((is_direct, messages)) = apps::chat_in(window).filter(|(_, m)| !m.is_empty()) {
        return Ok(Page::Chat(talk::from_app(is_direct, messages)));
    }
    let automation = automation()?;
    let window = HWND(window as _);
    let start = Instant::now();
    unsafe {
        let top = automation.ElementFromHandle(window)?;
        let find = Find::new(&automation)?;
        let kind = |id: i32| automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(id));
        let (is_page, is_edit) = (kind(UIA_DocumentControlTypeId.0)?, kind(UIA_EditControlTypeId.0)?);
        while start.elapsed() < PATIENCE {
            if let Ok(page) = top.FindFirst(TreeScope_Subtree, &is_page) {
                if let Some(selected) = selection(&page).filter(|s| s.split_whitespace().count() > 3) {
                    return Ok(Page::Text(selected));
                }
                // The message box is the last one, a search box comes before it
                if let Ok(boxes) = page.FindAll(TreeScope_Subtree, &is_edit)
                    && let Ok(last) = boxes.GetElement(boxes.Length().unwrap_or(0) - 1)
                    && let Ok((_, said)) = text_around(&automation, &last)
                    && !said.is_empty()
                {
                    return Ok(Page::Chat(said));
                }
                let text = plain(&find.texts(&page).unwrap_or_default());
                if text.len() > 200 {
                    return Ok(Page::Text(main_part(&text)));
                }
            }
            wake(&automation, window, &top);
            std::thread::sleep(Duration::from_millis(200));
        }
        let text = plain(&find.texts(&top).unwrap_or_default());
        if text.len() > 200 {
            return Ok(Page::Text(main_part(&text)));
        }
    }
    text_on_screen(window, Area::default()).map(|text| Page::Text(main_part(&text)))
}

/// Finds the texts in a part of a window.
struct Find {
    is_text: IUIAutomationCondition,
    what: IUIAutomationCacheRequest,
}

impl Find {
    fn new(automation: &IUIAutomation) -> Result<Self> {
        unsafe {
            // Also what is scrolled out of sight. The start of a long mail is up there.
            let kind = VARIANT::from(UIA_TextControlTypeId.0);
            let is_text = automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &kind)?;
            let what = automation.CreateCacheRequest()?;
            what.AddProperty(UIA_NamePropertyId)?;
            what.AddProperty(UIA_BoundingRectanglePropertyId)?;
            // Links and the messages in WhatsApp are only in the full view
            what.SetTreeFilter(&automation.RawViewCondition()?)?;
            Ok(Self { is_text, what })
        }
    }

    fn texts(&self, element: &IUIAutomationElement) -> Result<Vec<Line>> {
        let mut lines = Vec::new();
        unsafe {
            let found = element.FindAllBuildCache(TreeScope_Subtree, &self.is_text, &self.what)?;
            for i in 0..found.Length()? {
                let part = found.GetElement(i)?;
                let text = part.CachedName()?.display().to_string().trim().to_string();
                if !text.is_empty() {
                    let area = part.CachedBoundingRectangle().unwrap_or_default();
                    lines.push(Line { text, left: area.left, right: area.right, over: -area.top });
                }
            }
        }
        Ok(lines)
    }
}

/// Starts at the box and goes outwards, so what is closest to it comes first. In a chat it stops where the chat ends.
fn text_around(automation: &IUIAutomation, element: &IUIAutomationElement) -> Result<(String, Vec<Said>)> {
    let start = Instant::now();
    let (mut above, mut below): (Vec<Line>, Vec<Line>) = Default::default();
    let mut said = Vec::new();
    unsafe {
        let area = element.CurrentBoundingRectangle().unwrap_or_default();
        let walker = automation.RawViewWalker()?;
        let find = Find::new(automation)?;
        let mut inner = element.clone();
        for _ in 0..80 {
            for (lines, up) in [(&mut above, true), (&mut below, false)] {
                let (enough, longest) = if up { (ENOUGH, LONGEST) } else { (ENOUGH_BELOW, LONGEST_BELOW) };
                let mut size: usize = lines.iter().map(|l| l.text.len() + 1).sum();
                if size >= enough {
                    continue;
                }
                // The paragraphs of a mail can stand side by side, so this goes on to the last one
                let mut beside = inner.clone();
                while size < longest && start.elapsed() < PATIENCE {
                    let next = if up {
                        walker.GetPreviousSiblingElement(&beside)
                    } else {
                        walker.GetNextSiblingElement(&beside)
                    };
                    let Ok(next) = next else { break };
                    let mut part = find.texts(&next).unwrap_or_default();
                    part.iter_mut().for_each(|l| l.over += area.top);
                    size += part.iter().map(|l| l.text.len() + 1).sum::<usize>();
                    let at = if up { 0 } else { lines.len() };
                    lines.splice(at..at, part);
                    beside = next;
                }
            }
            said = talk::messages(&above, (area.left, area.right));
            let Ok(outer) = walker.GetParentElement(&inner) else { break };
            // Around the page are only the tabs and buttons of the browser
            if !said.is_empty()
                || outer.CurrentControlType().is_ok_and(|kind| kind == UIA_DocumentControlTypeId)
                || start.elapsed() > PATIENCE
            {
                break;
            }
            inner = outer;
        }
    }
    Ok((join(&plain(&above), &plain(&below)), said))
}

fn text_on_screen(window: HWND, place: Area) -> Result<String> {
    let mut area = RECT::default();
    unsafe { GetWindowRect(window, &mut area)? };
    // Messages stand above the box. A box at the top has them below.
    let above = place.top - area.top > (area.bottom - area.top) / 3;
    if above {
        area.bottom = place.top;
    } else if place.bottom > area.top {
        area.top = place.bottom;
    }
    let mut pieces = crate::ocr::read(&picture(area)?)?;
    pieces.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.left.total_cmp(&b.left)));
    let lines: Vec<String> = pieces.into_iter().map(|p| p.text).collect();
    let text = lines.join("\n");
    Ok(if above { join(&text, "") } else { join("", &text) })
}

fn picture(area: RECT) -> Result<DynamicImage> {
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    if width < 40 || height < 40 {
        bail!("There is nothing to see");
    }
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    unsafe {
        let screen = GetDC(None);
        let copy = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let old = SelectObject(copy, bitmap.into());
        let copied = BitBlt(copy, 0, 0, width, height, Some(screen), area.left, area.top, SRCCOPY);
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
        copied?;
        if rows == 0 {
            bail!("The screen could not be read");
        }
    }
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    let image = RgbaImage::from_raw(width as u32, height as u32, pixels).context("The screen could not be read")?;
    Ok(DynamicImage::ImageRgba8(image))
}

/// Pastes into the box, if it is still the one with the focus. The focus is never set here. In an app like WhatsApp, a page
/// inside of a window, that brings an invisible window to the front, which then takes the clicks of every other app.
pub fn paste_into(place: &Place, over_all: bool) -> bool {
    let Ok(automation) = automation() else { return false };
    let is_same = unsafe {
        focused(&automation, place.window)
            .is_some_and(|now| automation.CompareElements(&place.element, &now).is_ok_and(|same| same.as_bool()))
            && GetForegroundWindow() == place.window
    };
    if !is_same {
        return false;
    }
    if over_all {
        press_ctrl(VK_A);
        std::thread::sleep(Duration::from_millis(150));
        // Some apps select more than the box, and that must not be replaced
        if selection(&place.element).is_none_or(|s| letters(&s) != letters(&place.written)) {
            return false;
        }
    }
    // Only the page knows which box it is, so the keys could still go to the window around it
    let is_page = unsafe { automation.GetFocusedElement() }.is_ok_and(|e| !can_write(&e));
    if !press_ctrl(VK_V) {
        return false;
    }
    if !is_page || over_all {
        return true;
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(1500) {
        std::thread::sleep(Duration::from_millis(100));
        if written(&place.element).is_none_or(|now| letters(&now) != letters(&place.written)) {
            return true;
        }
    }
    false
}

fn letters(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Says what it finds in a window, without any of its text. MAGIC_WINDOWS is its title.
    #[test]
    #[ignore = "needs an open window"]
    fn a_window_is_read() {
        let title = std::env::var("MAGIC_WINDOWS").unwrap();
        let window = find(|t| t == title).unwrap();
        let sides = |said: &[Said]| {
            said.iter()
                .map(|s| format!("{}{}", if s.is_user { "you" } else { "them" }, s.text.len()))
                .collect::<Vec<_>>()
        };
        let start = Instant::now();
        match read(window).unwrap() {
            Page::Text(text) => println!("a page with {} letters", text.len()),
            Page::Chat(said) => println!("a chat {:?}", sides(&said)),
        }
        println!("read in {:.0?}", start.elapsed());
        let automation = automation().unwrap();
        let start = Instant::now();
        let found = focused(&automation, HWND(window as _)).filter(can_write);
        println!("box {} in {:.0?}", found.is_some(), start.elapsed());
        let Some(found) = found else { return };
        let start = Instant::now();
        let place = place(&automation, HWND(window as _), found).unwrap();
        println!("{} letters around in {:.0?}, {:?}", place.around.len(), start.elapsed(), sides(&place.said));
    }
}

#[cfg(test)]
mod key_tests {
    use super::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::KEYEVENTF_EXTENDEDKEY;

    fn hold(is_right: bool, is_down: bool) {
        let mut flags = if is_down { KEYBD_EVENT_FLAGS::default() } else { KEYEVENTF_KEYUP };
        if is_right {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        let ki = KEYBDINPUT { wVk: VK_MENU, dwFlags: flags, ..Default::default() };
        let input = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } };
        unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
    }

    #[test]
    #[ignore = "presses real keys"]
    fn both_alt_keys_are_noticed() {
        assert!(!crate::apps::system::is_locked(), "The computer is locked");
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            watch_keys(move |key| {
                let _ = send.send(match key {
                    Key::Down | Key::Other => return,
                    Key::Tapped => "tap",
                    Key::Answer => "answer",
                    Key::Held => "held",
                    Key::Up => "up",
                });
            })
        });
        let wait = |ms| std::thread::sleep(Duration::from_millis(ms));
        let heard = || receive.try_iter().collect::<Vec<_>>();
        let press_it = |is_right, long| {
            hold(is_right, true);
            wait(long);
            hold(is_right, false);
            wait(300);
        };
        wait(500);
        press_it(false, 60);
        assert_eq!(heard(), ["answer"]);
        press_it(true, 60);
        assert_eq!(heard(), ["tap", "up"]);
        press_it(true, 700);
        assert_eq!(heard(), ["held", "up"]);
        press_it(false, 700);
        assert_eq!(heard(), Vec::<&str>::new());
        // Ctrl Alt is a shortcut
        press(&[(VK_CONTROL, true)]);
        press_it(false, 60);
        press(&[(VK_CONTROL, false)]);
        assert_eq!(heard(), Vec::<&str>::new());
    }
}
