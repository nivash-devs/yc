//! The monitors and windows of a Mac.
use super::Monitor;
use crate::apps::system;
use crate::mac::{self, Point, Rect, Size};
use std::time::Duration;

/// The monitor a window is on.
pub fn monitor_of(window: isize) -> isize {
    let (x, y) = system::area(window).middle();
    let (x, y) = (x as f64, y as f64);
    let displays = mac::displays();
    let is_on = |r: &Rect| {
        (r.origin.x..r.origin.x + r.size.width).contains(&x) && (r.origin.y..r.origin.y + r.size.height).contains(&y)
    };
    displays.iter().find(|d| is_on(&d.area)).or(displays.first()).map_or(0, |d| d.number as isize)
}

pub fn title(window: isize) -> String {
    let app = mac::listed_window(window as u32).map(|w| w.app).unwrap_or_default();
    let title = mac::window(window as u32).map(|w| w.text("AXTitle")).unwrap_or_default();
    format!("{title} {app}")
}

pub fn process(window: isize) -> u32 {
    mac::listed_window(window as u32).map_or(0, |w| w.process as u32)
}

pub fn all() -> Vec<Monitor> {
    let monitor = |(i, d): (usize, mac::Display)| Monitor {
        handle: d.number as isize,
        number: i + 1,
        is_main: i == 0,
        is_laptop: d.is_built_in,
        middle: (
            (d.area.origin.x + d.area.size.width / 2.0) as i32,
            (d.area.origin.y + d.area.size.height / 2.0) as i32,
        ),
        room: (
            d.room.origin.x as i32,
            d.room.origin.y as i32,
            d.room.size.width as i32,
            d.room.size.height as i32,
        ),
    };
    mac::displays().into_iter().enumerate().map(monitor).collect()
}

/// The windows of apps, without those of this app.
pub fn open_windows() -> Vec<isize> {
    let own = std::process::id() as i32;
    mac::on_screen().into_iter().filter(|w| w.process != own).map(|w| w.number as isize).collect()
}

pub fn put(window: isize, to: &Monitor) -> bool {
    // An app may still go back to its last place while it starts
    for _ in 0..4 {
        if monitor_of(window) != to.handle
            && let Some(window) = mac::window(window as u32)
        {
            if window.is("AXFullScreen") {
                window.turn_off("AXFullScreen");
                std::thread::sleep(Duration::from_millis(900));
            }
            let area = window.area();
            let (left, top, wide, high) = to.room;
            let (width, height) = (area.size.width.min(wide as f64), area.size.height.min(high as f64));
            let origin = Point {
                x: left as f64 + (wide as f64 - width) / 2.0,
                y: top as f64 + (high as f64 - height) / 2.0,
            };
            window.put_at(Rect { origin, size: Size { width, height } });
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    monitor_of(window) == to.handle
}

#[cfg(test)]
pub fn close(window: isize) {
    if let Some(button) = mac::window(window as u32).and_then(|w| w.element("AXCloseButton")) {
        button.act("AXPress");
    }
}
