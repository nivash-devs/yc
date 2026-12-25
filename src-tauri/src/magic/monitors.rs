//! Puts what was just opened on the monitor the user named.
use anyhow::{Result, bail};
use std::time::{Duration, Instant};
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL,
    DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes,
    QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MONITORINFOEXW,
    MonitorFromWindow,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GWL_EXSTYLE, GetClassNameW, GetWindow, GetWindowLongW, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, IsZoomed, MONITORINFOF_PRIMARY, SW_MAXIMIZE, SW_RESTORE,
    SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, ShowWindow, WS_EX_TOOLWINDOW,
};
use windows::core::BOOL;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Which {
    /// Counted the way Windows does
    Number(usize),
    /// Counted without the screen of the laptop
    External(usize),
    Laptop,
    Main,
    Left,
    Right,
    Top,
    Bottom,
    /// Not the one the user is on
    Other,
}

#[derive(Clone, Debug)]
pub struct Monitor {
    handle: isize,
    number: usize,
    is_main: bool,
    is_laptop: bool,
    middle: (i32, i32),
    /// Without the taskbar
    room: (i32, i32, i32, i32),
}

const SCREEN: &[&str] = &["monitor", "monitors", "screen", "screens", "display"];
const NUMBERS: [(&[&str], usize); 4] = [
    (&["first", "1st", "one", "1"], 1),
    (&["second", "2nd", "two", "2"], 2),
    (&["third", "3rd", "three", "3"], 3),
    (&["fourth", "4th", "four", "4"], 4),
];
const KINDS: &[(&str, Which)] = &[
    ("laptop", Which::Laptop),
    ("built", Which::Laptop),
    ("main", Which::Main),
    ("primary", Which::Main),
    ("left", Which::Left),
    ("right", Which::Right),
    ("top", Which::Top),
    ("upper", Which::Top),
    ("bottom", Which::Bottom),
    ("lower", Which::Bottom),
    ("other", Which::Other),
    ("another", Which::Other),
];
const EXTERNAL: &[&str] = &["external", "extra", "extended"];
const SMALL: &[&str] = &["my", "the", "a", "laptop's", "hand", "side", "in"];
/// "On" is often heard as "or"
const BESIDE: &[&str] = &["on", "onto", "to", "in", "at", "or", "and", "are", "of", "into"];

fn number(word: &str) -> Option<usize> {
    NUMBERS.iter().find(|(words, _)| words.contains(&word)).map(|(_, n)| *n)
}

/// Splits "explorer on my second external monitor" into what to open and where.
pub fn named(said: &str) -> (String, Option<Which>) {
    let words: Vec<&str> = said.split_whitespace().collect();
    let clean: Vec<String> =
        words.iter().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()).collect();
    let all = || (said.to_string(), None);
    let Some(last) = clean.last() else { return all() };
    let (mut at, mut count) = (clean.len() - 1, None);
    // "monitor two"
    if number(last).is_some() && at > 0 && SCREEN.contains(&clean[at - 1].as_str()) {
        count = number(last);
        at -= 1;
    } else if !SCREEN.contains(&last.as_str()) {
        return all();
    }
    let is_monitor = clean[at].starts_with("monitor");
    let (mut kind, mut is_external) = (None, false);
    while at > 0 {
        let word = clean[at - 1].as_str();
        if let Some(n) = number(word) {
            count = Some(n);
        } else if let Some((_, which)) = KINDS.iter().find(|(w, _)| *w == word) {
            kind = Some(*which);
        } else if EXTERNAL.contains(&word) {
            is_external = true;
        } else if !SMALL.contains(&word) || word == "in" && kind != Some(Which::Laptop) {
            break;
        }
        at -= 1;
    }
    let which = match (kind, count, is_external) {
        (Some(kind), _, _) => Some(kind),
        (None, n, true) => Some(Which::External(n.unwrap_or(1))),
        (None, Some(n), false) => Some(Which::Number(n)),
        _ => is_monitor.then_some(Which::External(1)),
    };
    let has_beside = at > 0 && BESIDE.contains(&clean[at - 1].as_str());
    if at == 0 || !has_beside && kind.is_none() && count.is_none() && !is_external {
        return all();
    }
    let what = words[..at - usize::from(has_beside)].join(" ");
    let what = what.trim_end_matches([',', '.', ' ']);
    if what.is_empty() { all() } else { (what.to_string(), which) }
}

/// "Chrome on the first monitor and WhatsApp on the second monitor" is more than one order.
pub fn orders(said: &str) -> Vec<(String, Option<Which>)> {
    let mut orders = Vec::new();
    let mut before = String::new();
    for part in said.split(" and ") {
        let part = if before.is_empty() { part.to_string() } else { format!("{before} and {part}") };
        match named(&part) {
            (what, Some(which)) => {
                let what = what.strip_prefix("open ").unwrap_or(&what).to_string();
                orders.push((what, Some(which)));
                before.clear();
            }
            _ => before = part,
        }
    }
    if !before.is_empty() {
        // Also takes off "on my screen"
        orders.push(named(&before));
    }
    orders
}

/// The monitor the user means. `user_is_on` is the window in front.
pub fn choose(which: Which, user_is_on: isize) -> Result<Monitor> {
    let here = unsafe { MonitorFromWindow(HWND(user_is_on as _), MONITOR_DEFAULTTONEAREST) }.0 as isize;
    let all = all();
    let count = all.len();
    match pick(which, &all, here) {
        Some(monitor) => Ok(monitor.clone()),
        None if count == 1 => bail!("Only one screen is connected"),
        None => bail!("I can't find that monitor, {count} screens are connected"),
    }
}

fn pick(which: Which, all: &[Monitor], here: isize) -> Option<&Monitor> {
    let external: Vec<&Monitor> = all.iter().filter(|m| !m.is_laptop).collect();
    // With two monitors beside a laptop, left and right are about those two
    let beside: Vec<&Monitor> = if external.len() > 1 { external.clone() } else { all.iter().collect() };
    match which {
        Which::Number(n) => all.get(n.checked_sub(1)?),
        Which::External(n) => external.get(n.checked_sub(1)?).copied(),
        Which::Laptop => all.iter().find(|m| m.is_laptop),
        Which::Main => all.iter().find(|m| m.is_main),
        Which::Left => beside.into_iter().min_by_key(|m| m.middle.0),
        Which::Right => beside.into_iter().max_by_key(|m| m.middle.0),
        Which::Top => all.iter().min_by_key(|m| m.middle.1),
        Which::Bottom => all.iter().max_by_key(|m| m.middle.1),
        Which::Other => external.into_iter().chain(all).find(|m| m.handle != here),
    }
}

fn all() -> Vec<Monitor> {
    unsafe extern "system" fn add(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        unsafe { (*(list.0 as *mut Vec<HMONITOR>)).push(monitor) };
        true.into()
    }
    let mut handles: Vec<HMONITOR> = Vec::new();
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(add), LPARAM(&mut handles as *mut _ as isize)) };
    let laptop = laptop_screens();
    let monitor = |handle: HMONITOR| {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let is_read = unsafe { GetMonitorInfoW(handle, &mut info as *mut _ as *mut MONITORINFO) }.as_bool();
        let name = wide(&info.szDevice);
        let (area, room) = (info.monitorInfo.rcMonitor, info.monitorInfo.rcWork);
        is_read.then(|| Monitor {
            handle: handle.0 as isize,
            number: name.trim_start_matches(|c: char| !c.is_ascii_digit()).parse().unwrap_or(99),
            is_main: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
            is_laptop: laptop.contains(&name),
            middle: ((area.left + area.right) / 2, (area.top + area.bottom) / 2),
            room: (room.left, room.top, room.right - room.left, room.bottom - room.top),
        })
    };
    let mut all: Vec<Monitor> = handles.into_iter().filter_map(monitor).collect();
    all.sort_by_key(|m| m.number);
    all
}

fn wide(text: &[u16]) -> String {
    String::from_utf16_lossy(&text[..text.iter().position(|c| *c == 0).unwrap_or(text.len())])
}

/// Names of the screens that are built in.
fn laptop_screens() -> Vec<String> {
    let (mut paths, mut modes) = (0, 0);
    unsafe {
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes).is_err() {
            return Vec::new();
        }
        let mut path = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
        let mut mode = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
        let read = QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut paths,
            path.as_mut_ptr(),
            &mut modes,
            mode.as_mut_ptr(),
            None,
        );
        if read.is_err() {
            return Vec::new();
        }
        path.truncate(paths as usize);
        let built_in = [DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED];
        path.iter()
            .filter(|p| built_in.contains(&p.targetInfo.outputTechnology))
            .filter_map(|p| {
                let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                    header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                        r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                        size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                        adapterId: p.sourceInfo.adapterId,
                        id: p.sourceInfo.id,
                    },
                    ..Default::default()
                };
                (DisplayConfigGetDeviceInfo(&mut name.header) == 0).then(|| wide(&name.viewGdiDeviceName))
            })
            .collect()
    }
}

/// The windows of apps, without those of this app.
pub fn open_windows() -> Vec<isize> {
    unsafe extern "system" fn add(window: HWND, list: LPARAM) -> BOOL {
        if unsafe { is_app(window) } {
            unsafe { (*(list.0 as *mut Vec<isize>)).push(window.0 as isize) };
        }
        true.into()
    }
    let mut list: Vec<isize> = Vec::new();
    let _ = unsafe { EnumWindows(Some(add), LPARAM(&mut list as *mut _ as isize)) };
    list
}

unsafe fn is_app(window: HWND) -> bool {
    unsafe {
        let is_tool = GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
        if !IsWindowVisible(window).as_bool() || is_tool || GetWindow(window, GW_OWNER).is_ok_and(|w| !w.is_invalid()) {
            return false;
        }
        // Windows keeps apps that are not really there
        let mut hidden = 0u32;
        let _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, &mut hidden as *mut _ as _, 4);
        let (mut class, mut area) = ([0u16; 64], RECT::default());
        GetClassNameW(window, &mut class);
        let is_shell =
            ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"].contains(&wide(&class).as_str());
        let is_big = GetWindowRect(window, &mut area).is_ok()
            && (IsIconic(window).as_bool() || area.right - area.left > 160 && area.bottom - area.top > 100);
        hidden == 0 && !is_shell && is_big && process(window) != std::process::id()
    }
}

fn process(window: HWND) -> u32 {
    let mut id = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut id)) };
    id
}

/// What was there before something is opened.
pub struct Before {
    windows: Vec<isize>,
    front: isize,
}

pub fn before() -> Before {
    Before { windows: open_windows(), front: super::windows::front() }
}

/// Waits for the window of what was just opened and moves it. False if none came or Windows keeps it where it is.
pub fn bring(before: &Before, name: &str, to: &Monitor) -> bool {
    let start = Instant::now();
    let names: Vec<String> = crate::search::words(name).into_iter().filter(|w| w.chars().count() > 2).collect();
    let is_it = |window: isize| {
        let mut title = [0u16; 400];
        unsafe { GetWindowTextW(HWND(window as _), &mut title) };
        let title = wide(&title).to_lowercase();
        names.iter().any(|n| title.contains(n.as_str()))
    };
    while start.elapsed() < Duration::from_secs(12) {
        std::thread::sleep(Duration::from_millis(100));
        let new = open_windows().into_iter().find(|w| !before.windows.contains(w));
        // An app that was open already only comes to the front
        let front = super::windows::front();
        let wait = Duration::from_millis(if front == before.front { 2500 } else { 600 });
        let same = || (start.elapsed() > wait && before.windows.contains(&front) && is_it(front)).then_some(front);
        let Some(window) = new.or_else(same) else { continue };
        let is_there = put(window, to);
        if new.is_some() {
            follow(process(HWND(window as _)), window, before.windows.clone(), to.clone());
        }
        return is_there;
    }
    false
}

/// Some apps first show a small window and then the real one.
fn follow(app: u32, first: isize, before: Vec<isize>, to: Monitor) {
    std::thread::spawn(move || {
        let mut done = vec![first];
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(6) {
            std::thread::sleep(Duration::from_millis(150));
            for window in open_windows() {
                if !before.contains(&window) && !done.contains(&window) && process(HWND(window as _)) == app {
                    put(window, &to);
                    done.push(window);
                }
            }
        }
    });
}

fn is_on(window: HWND, monitor: &Monitor) -> bool {
    unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) }.0 as isize == monitor.handle
}

fn put(window: isize, to: &Monitor) -> bool {
    let window = HWND(window as _);
    // An app may still go back to its last place while it starts
    for _ in 0..4 {
        if !is_on(window, to) {
            unsafe {
                let is_full = IsZoomed(window).as_bool();
                if is_full || IsIconic(window).as_bool() {
                    let _ = ShowWindow(window, SW_RESTORE);
                }
                // The second time it has the size for the new monitor, which may be a sharper one
                for _ in 0..2 {
                    let mut area = RECT::default();
                    let _ = GetWindowRect(window, &mut area);
                    let (left, top, wide, high) = to.room;
                    let (width, height) = ((area.right - area.left).min(wide), (area.bottom - area.top).min(high));
                    let (x, y) = (left + (wide - width) / 2, top + (high - height) / 2);
                    let _ = SetWindowPos(window, None, x, y, width, height, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                if is_full {
                    let _ = ShowWindow(window, SW_MAXIMIZE);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    is_on(window, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitors_are_understood() {
        for (said, what, which) in [
            ("my explorer or my second external monitor", "my explorer", Some(Which::External(2))),
            ("my explorer on my second external monitor.", "my explorer", Some(Which::External(2))),
            ("chrome on the external monitor", "chrome", Some(Which::External(1))),
            ("chrome on my monitor", "chrome", Some(Which::External(1))),
            ("chrome on the second screen", "chrome", Some(Which::Number(2))),
            ("chrome on monitor two", "chrome", Some(Which::Number(2))),
            ("youtube in brave on screen 3", "youtube in brave", Some(Which::Number(3))),
            ("whatsapp and discord on the left monitor", "whatsapp and discord", Some(Which::Left)),
            ("word on my laptop screen", "word", Some(Which::Laptop)),
            ("word on the other monitor", "word", Some(Which::Other)),
            ("chrome on my screen", "chrome", None),
            ("chrome", "chrome", None),
            ("resource monitor", "resource monitor", None),
            ("whatsapp and discord", "whatsapp and discord", None),
        ] {
            assert_eq!(orders(said), [(what.to_string(), which)], "{said}");
        }
        let two = orders("chrome on the first monitor and open whatsapp on the second monitor");
        let expected = [("chrome", 1), ("whatsapp", 2)].map(|(w, n)| (w.to_string(), Some(Which::Number(n))));
        assert_eq!(two, expected);
    }

    #[test]
    fn the_right_monitor_is_picked() {
        // A laptop with two monitors above it
        let monitor = |number: usize, middle| Monitor {
            handle: number as isize,
            number,
            is_main: number == 1,
            is_laptop: number == 1,
            middle,
            room: Default::default(),
        };
        let all = [monitor(1, (640, 360)), monitor(2, (960, -540)), monitor(3, (2880, -540))];
        for (which, wanted) in [
            (Which::External(1), Some(2)),
            (Which::External(2), Some(3)),
            (Which::External(3), None),
            (Which::Number(2), Some(2)),
            (Which::Laptop, Some(1)),
            (Which::Left, Some(2)),
            (Which::Right, Some(3)),
            (Which::Bottom, Some(1)),
            (Which::Other, Some(3)),
        ] {
            assert_eq!(pick(which, &all, 2).map(|m| m.number), wanted, "{which:?}");
        }
    }

    /// MAGIC_OPEN is an order like "explorer on my second external monitor".
    #[test]
    #[ignore = "opens something on this computer and closes it again"]
    fn it_opens_on_the_monitor() {
        use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
        for m in all() {
            println!("{} laptop {} main {} at {:?}", m.number, m.is_laptop, m.is_main, m.middle);
        }
        let there = before();
        for (what, which) in orders(&std::env::var("MAGIC_OPEN").unwrap()) {
            let things = super::super::open::meant(&what, &super::super::open::all(Vec::new(), Vec::new()));
            let to = which.map(|w| choose(w, super::super::windows::front()).unwrap());
            println!(
                "{what} to {:?}: {:?}",
                to.as_ref().map(|m| m.number),
                super::super::open::open(&things, to.as_ref())
            );
        }
        std::thread::sleep(Duration::from_millis(1200));
        for window in open_windows().into_iter().filter(|w| !there.windows.contains(w)) {
            let mut area = RECT::default();
            let _ = unsafe { GetWindowRect(HWND(window as _), &mut area) };
            println!("new window at {area:?}");
            let _ = unsafe { PostMessageW(Some(HWND(window as _)), WM_CLOSE, Default::default(), Default::default()) };
        }
    }
}
