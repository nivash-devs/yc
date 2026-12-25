//! The monitors and windows of Windows.
use super::Monitor;
use std::time::Duration;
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

/// The monitor a window is on.
pub fn monitor_of(window: isize) -> isize {
    unsafe { MonitorFromWindow(HWND(window as _), MONITOR_DEFAULTTONEAREST) }.0 as isize
}

pub fn title(window: isize) -> String {
    let mut title = [0u16; 400];
    unsafe { GetWindowTextW(HWND(window as _), &mut title) };
    wide(&title)
}

pub fn all() -> Vec<Monitor> {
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
        hidden == 0 && !is_shell && is_big && process(window.0 as isize) != std::process::id()
    }
}

pub fn process(window: isize) -> u32 {
    let mut id = 0;
    unsafe { GetWindowThreadProcessId(HWND(window as _), Some(&mut id)) };
    id
}

fn is_on(window: HWND, monitor: &Monitor) -> bool {
    unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) }.0 as isize == monitor.handle
}

pub fn put(window: isize, to: &Monitor) -> bool {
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
pub fn close(window: isize) {
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
    let _ = unsafe { PostMessageW(Some(HWND(window as _)), WM_CLOSE, Default::default(), Default::default()) };
}
