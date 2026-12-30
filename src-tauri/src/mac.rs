//! The parts of macOS this app needs, straight from the system libraries. Windows and what is in them come from the
//! accessibility functions, which the user has to allow once.
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use std::ffi::c_void;
use std::ptr::{null, null_mut};

type Ref = *const c_void;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Rect {
    pub origin: Point,
    pub size: Size,
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFBooleanTrue: Ref;
    static kCFTypeArrayCallBacks: c_void;
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    fn CFRetain(it: Ref) -> Ref;
    fn CFRelease(it: Ref);
    fn CFEqual(a: Ref, b: Ref) -> u8;
    fn CFGetTypeID(it: Ref) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFArrayGetTypeID() -> usize;
    fn CFBooleanGetTypeID() -> usize;
    fn CFNumberGetTypeID() -> usize;
    fn CFDictionaryGetTypeID() -> usize;
    fn CFStringCreateWithBytes(memory: Ref, bytes: *const u8, size: isize, encoding: u32, external: u8) -> Ref;
    fn CFStringGetLength(it: Ref) -> isize;
    fn CFStringGetBytes(
        it: Ref,
        range: Range,
        encoding: u32,
        loss: u8,
        external: u8,
        buffer: *mut u8,
        room: isize,
        used: *mut isize,
    ) -> isize;
    fn CFArrayCreate(memory: Ref, values: *const Ref, count: isize, calls: *const c_void) -> Ref;
    fn CFArrayGetCount(it: Ref) -> isize;
    fn CFArrayGetValueAtIndex(it: Ref, at: isize) -> Ref;
    fn CFBooleanGetValue(it: Ref) -> u8;
    fn CFNumberGetValue(it: Ref, kind: isize, out: *mut c_void) -> u8;
    fn CFDictionaryGetValue(it: Ref, key: Ref) -> Ref;
    fn CFDictionaryCreate(
        memory: Ref,
        keys: *const Ref,
        values: *const Ref,
        count: isize,
        key_calls: *const c_void,
        value_calls: *const c_void,
    ) -> Ref;
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Range {
    start: isize,
    length: isize,
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> u8;
    fn AXIsProcessTrustedWithOptions(options: Ref) -> u8;
    fn AXUIElementGetTypeID() -> usize;
    fn AXUIElementCreateApplication(process: i32) -> Ref;
    fn AXUIElementCopyAttributeValue(element: Ref, name: Ref, value: *mut Ref) -> i32;
    fn AXUIElementCopyMultipleAttributeValues(element: Ref, names: Ref, options: u32, values: *mut Ref) -> i32;
    fn AXUIElementSetAttributeValue(element: Ref, name: Ref, value: Ref) -> i32;
    fn AXUIElementIsAttributeSettable(element: Ref, name: Ref, can: *mut u8) -> i32;
    fn AXUIElementPerformAction(element: Ref, name: Ref) -> i32;
    fn AXUIElementSetMessagingTimeout(element: Ref, seconds: f32) -> i32;
    fn AXValueGetTypeID() -> usize;
    fn AXValueGetValue(value: Ref, kind: u32, out: *mut c_void) -> u8;
    fn AXValueCreate(kind: u32, from: *const c_void) -> Ref;
    fn _AXUIElementGetWindow(element: Ref, window: *mut u32) -> i32;

    fn CGWindowListCopyWindowInfo(options: u32, window: u32) -> Ref;
    fn CGRectMakeWithDictionaryRepresentation(from: Ref, to: *mut Rect) -> bool;
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
    fn CGSessionCopyCurrentDictionary() -> Ref;
    fn CGMainDisplayID() -> u32;
    fn CGDisplayIsAsleep(display: u32) -> u32;
    fn CGDisplayIsBuiltin(display: u32) -> u32;

    fn CGEventCreate(source: Ref) -> Ref;
    fn CGEventGetLocation(event: Ref) -> Point;
    fn CGEventCreateKeyboardEvent(source: Ref, key: u16, is_down: bool) -> Ref;
    fn CGEventCreateMouseEvent(source: Ref, kind: u32, at: Point, button: u32) -> Ref;
    fn CGEventCreateScrollWheelEvent2(source: Ref, unit: u32, wheels: u32, a: i32, b: i32, c: i32) -> Ref;
    fn CGEventSetFlags(event: Ref, flags: u64);
    fn CGEventSetLocation(event: Ref, at: Point);
    fn CGEventPost(place: u32, event: Ref);
    fn CGWarpMouseCursorPosition(at: Point) -> i32;
    fn CGEventSourceFlagsState(source: i32) -> u64;
    fn CGEventSourceKeyState(source: i32, key: u16) -> bool;
    fn CGEventSourceCounterForEventType(source: i32, kind: u32) -> u32;
    fn CGEventSourceSecondsSinceLastEventType(source: i32, kind: u32) -> f64;
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPMCopyAssertionsStatus(status: *mut Ref) -> i32;
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

const UTF8: u32 = 0x0800_0100;
/// What the keyboard and mouse themselves did, without what apps pretend
const HARDWARE: i32 = 1;

/// A thing that belongs to the system and is given back when it is no longer needed.
pub struct Cf(Ref);

// These never change after they were made, and the system counts who uses them in a safe way
unsafe impl Send for Cf {}
unsafe impl Sync for Cf {}

impl Clone for Cf {
    fn clone(&self) -> Self {
        Self(unsafe { CFRetain(self.0) })
    }
}

impl Drop for Cf {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) }
    }
}

impl PartialEq for Cf {
    fn eq(&self, other: &Self) -> bool {
        unsafe { CFEqual(self.0, other.0) != 0 }
    }
}

impl Cf {
    /// Something that has to be given back.
    fn made(it: Ref) -> Option<Self> {
        // Not `then_some`, that makes one from nothing and lets go of it, and the system ends every app that does
        (!it.is_null()).then(|| Self(it))
    }

    /// Something that belongs to something else.
    fn lent(it: Ref) -> Option<Self> {
        (!it.is_null()).then(|| Self(unsafe { CFRetain(it) }))
    }

    pub fn text(text: &str) -> Self {
        let made = unsafe { CFStringCreateWithBytes(null(), text.as_ptr(), text.len() as isize, UTF8, 0) };
        Self::made(made).expect("a text")
    }

    fn list(of: &[Cf]) -> Self {
        let inside: Vec<Ref> = of.iter().map(|c| c.0).collect();
        let calls = &raw const kCFTypeArrayCallBacks;
        Self::made(unsafe { CFArrayCreate(null(), inside.as_ptr(), inside.len() as isize, calls) }).expect("a list")
    }

    fn is(&self, kind: usize) -> bool {
        unsafe { CFGetTypeID(self.0) == kind }
    }

    pub fn as_text(&self) -> Option<String> {
        if !self.is(unsafe { CFStringGetTypeID() }) {
            return None;
        }
        let range = Range { start: 0, length: unsafe { CFStringGetLength(self.0) } };
        let mut size = 0;
        unsafe { CFStringGetBytes(self.0, range, UTF8, b'?', 0, null_mut(), 0, &mut size) };
        let mut bytes = vec![0u8; size as usize];
        unsafe { CFStringGetBytes(self.0, range, UTF8, b'?', 0, bytes.as_mut_ptr(), size, &mut size) };
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub fn as_list(&self) -> Vec<Cf> {
        if !self.is(unsafe { CFArrayGetTypeID() }) {
            return Vec::new();
        }
        let count = unsafe { CFArrayGetCount(self.0) };
        (0..count).filter_map(|i| Self::lent(unsafe { CFArrayGetValueAtIndex(self.0, i) })).collect()
    }

    pub fn as_number(&self) -> Option<f64> {
        const DOUBLE: isize = 13;
        let mut number = 0f64;
        let is_read = self.is(unsafe { CFNumberGetTypeID() })
            && unsafe { CFNumberGetValue(self.0, DOUBLE, &mut number as *mut f64 as _) } != 0;
        is_read.then_some(number)
    }

    pub fn as_bool(&self) -> Option<bool> {
        self.is(unsafe { CFBooleanGetTypeID() }).then(|| unsafe { CFBooleanGetValue(self.0) } != 0)
    }

    pub fn get(&self, key: &str) -> Option<Cf> {
        if !self.is(unsafe { CFDictionaryGetTypeID() }) {
            return None;
        }
        Self::lent(unsafe { CFDictionaryGetValue(self.0, Cf::text(key).0) })
    }

    fn as_value<T: Default>(&self, kind: u32) -> Option<T> {
        let mut value = T::default();
        let is_read = self.is(unsafe { AXValueGetTypeID() })
            && unsafe { AXValueGetValue(self.0, kind, &mut value as *mut T as _) } != 0;
        is_read.then_some(value)
    }

    pub fn as_point(&self) -> Option<Point> {
        self.as_value(1)
    }

    pub fn as_size(&self) -> Option<Size> {
        self.as_value(2)
    }
}

/// A window, a button or a piece of text in some app.
#[derive(Clone, PartialEq)]
pub struct Element(Cf);

impl Element {
    pub fn app(process: i32) -> Self {
        let app = Self(Cf::made(unsafe { AXUIElementCreateApplication(process) }).expect("an app"));
        // An app that hangs must not take this one with it
        unsafe { AXUIElementSetMessagingTimeout(app.0.0, 2.5) };
        app
    }

    fn from(it: Cf) -> Option<Self> {
        it.is(unsafe { AXUIElementGetTypeID() }).then_some(Self(it))
    }

    pub fn get(&self, name: &str) -> Option<Cf> {
        let mut value = null();
        unsafe { AXUIElementCopyAttributeValue(self.0.0, Cf::text(name).0, &mut value) };
        Cf::made(value)
    }

    /// Many values in one go, which is a lot faster than one after the other.
    pub fn get_all(&self, names: &Names) -> Vec<Option<Cf>> {
        let mut values = null();
        unsafe { AXUIElementCopyMultipleAttributeValues(self.0.0, names.0.0, 0, &mut values) };
        // What is not there comes back as an error in the same place
        Cf::made(values).map(|v| v.as_list().into_iter().map(Some).collect()).unwrap_or_default()
    }

    pub fn text(&self, name: &str) -> String {
        self.get(name).and_then(|v| v.as_text()).unwrap_or_default()
    }

    pub fn element(&self, name: &str) -> Option<Element> {
        Self::from(self.get(name)?)
    }

    pub fn elements(&self, name: &str) -> Vec<Element> {
        self.get(name).map(|v| Self::all_of(&v)).unwrap_or_default()
    }

    pub fn all_of(list: &Cf) -> Vec<Element> {
        list.as_list().into_iter().filter_map(Self::from).collect()
    }

    pub fn is(&self, name: &str) -> bool {
        self.get(name).and_then(|v| v.as_bool()).unwrap_or(false)
    }

    pub fn can_set(&self, name: &str) -> bool {
        let mut can = 0;
        unsafe { AXUIElementIsAttributeSettable(self.0.0, Cf::text(name).0, &mut can) == 0 && can != 0 }
    }

    pub fn turn_on(&self, name: &str) -> bool {
        unsafe { AXUIElementSetAttributeValue(self.0.0, Cf::text(name).0, kCFBooleanTrue) == 0 }
    }

    pub fn turn_off(&self, name: &str) -> bool {
        #[link(name = "CoreFoundation", kind = "framework")]
        unsafe extern "C" {
            static kCFBooleanFalse: Ref;
        }
        unsafe { AXUIElementSetAttributeValue(self.0.0, Cf::text(name).0, kCFBooleanFalse) == 0 }
    }

    pub fn act(&self, name: &str) -> bool {
        unsafe { AXUIElementPerformAction(self.0.0, Cf::text(name).0) == 0 }
    }

    /// The number the system has for a window.
    pub fn number(&self) -> Option<u32> {
        let mut number = 0;
        (unsafe { _AXUIElementGetWindow(self.0.0, &mut number) } == 0 && number != 0).then_some(number)
    }

    pub fn area(&self) -> Rect {
        let origin = self.get("AXPosition").and_then(|p| p.as_point()).unwrap_or_default();
        let size = self.get("AXSize").and_then(|s| s.as_size()).unwrap_or_default();
        Rect { origin, size }
    }

    pub fn put_at(&self, area: Rect) -> bool {
        let set = |name: &str, kind: u32, from: *const c_void| {
            let value = Cf::made(unsafe { AXValueCreate(kind, from) });
            value.is_some_and(|v| unsafe { AXUIElementSetAttributeValue(self.0.0, Cf::text(name).0, v.0) == 0 })
        };
        let moved = set("AXPosition", 1, &area.origin as *const Point as _);
        // Some windows have a fixed size, and that is fine
        set("AXSize", 2, &area.size as *const Size as _);
        moved && set("AXPosition", 1, &area.origin as *const Point as _)
    }
}

/// The names of values to ask for together.
pub struct Names(Cf);

impl Names {
    pub fn new(names: &[&str]) -> Self {
        Self(Cf::list(&names.iter().map(|n| Cf::text(n)).collect::<Vec<_>>()))
    }
}

/// If the user lets this app read and use windows.
pub fn may_read_windows() -> bool {
    unsafe { AXIsProcessTrusted() != 0 }
}

/// Lets the system ask the user for it. It only does that once.
pub fn ask_to_read_windows() -> bool {
    let key = Cf::text("AXTrustedCheckOptionPrompt");
    unsafe {
        let options = CFDictionaryCreate(
            null(),
            &key.0,
            &kCFBooleanTrue,
            1,
            &raw const kCFTypeDictionaryKeyCallBacks,
            &raw const kCFTypeDictionaryValueCallBacks,
        );
        let options = Cf::made(options).expect("options");
        AXIsProcessTrustedWithOptions(options.0) != 0
    }
}

pub fn may_see_screen() -> bool {
    unsafe { CGPreflightScreenCaptureAccess() }
}

pub fn ask_to_see_screen() -> bool {
    unsafe { CGRequestScreenCaptureAccess() }
}

/// A window as the system lists it, without its title.
#[derive(Clone, Debug)]
pub struct Listed {
    pub number: u32,
    pub process: i32,
    pub app: String,
    pub area: Rect,
}

fn listed(options: u32, window: u32) -> Vec<Listed> {
    let Some(list) = Cf::made(unsafe { CGWindowListCopyWindowInfo(options, window) }) else { return Vec::new() };
    let each = |w: Cf| {
        let number = |key: &str| w.get(key).and_then(|v| v.as_number());
        // Menus, the dock and things that float have another layer
        if number("kCGWindowLayer")? != 0.0 || number("kCGWindowAlpha").is_some_and(|a| a == 0.0) {
            return None;
        }
        let mut area = Rect::default();
        let is_read = unsafe { CGRectMakeWithDictionaryRepresentation(w.get("kCGWindowBounds")?.0, &mut area) };
        if !is_read || area.size.width < 60.0 || area.size.height < 60.0 {
            return None;
        }
        Some(Listed {
            number: number("kCGWindowNumber")? as u32,
            process: number("kCGWindowOwnerPID")? as i32,
            app: w.get("kCGWindowOwnerName").and_then(|n| n.as_text()).unwrap_or_default(),
            area,
        })
    };
    list.as_list().into_iter().filter_map(each).collect()
}

/// What is on the screen, from the front to the back.
pub fn on_screen() -> Vec<Listed> {
    const ON_SCREEN: u32 = 1;
    const NO_DESKTOP: u32 = 16;
    listed(ON_SCREEN | NO_DESKTOP, 0)
}

/// Also what is minimized or on another desktop.
pub fn everywhere() -> Vec<Listed> {
    const NO_DESKTOP: u32 = 16;
    listed(NO_DESKTOP, 0)
}

pub fn listed_window(number: u32) -> Option<Listed> {
    const ONLY_THIS: u32 = 8;
    listed(ONLY_THIS, number).into_iter().find(|w| w.number == number)
}

/// A window by its number, with everything that can be done with it.
pub fn window(number: u32) -> Option<Element> {
    let app = Element::app(listed_window(number)?.process);
    app.elements("AXWindows").into_iter().find(|w| w.number() == Some(number))
}

fn frontmost() -> Option<Retained<AnyObject>> {
    unsafe {
        let workspace: Option<Retained<AnyObject>> = msg_send![class!(NSWorkspace), sharedWorkspace];
        msg_send![&*workspace?, frontmostApplication]
    }
}

/// The app in front.
pub fn front_app() -> Option<i32> {
    objc2::rc::autoreleasepool(|_| {
        let process: i32 = unsafe { msg_send![&*frontmost()?, processIdentifier] };
        (process > 0).then_some(process)
    })
}

/// The window in front, or 0.
pub fn front() -> u32 {
    let Some(process) = front_app() else { return 0 };
    let of_app = || on_screen().into_iter().find(|w| w.process == process).map(|w| w.number);
    if process == std::process::id() as i32 {
        return of_app().unwrap_or(0);
    }
    let focused = Element::app(process).element("AXFocusedWindow").and_then(|w| w.number());
    focused.or_else(of_app).unwrap_or(0)
}

/// Brings a window and its app to the front.
pub fn to_front(number: u32) -> bool {
    let Some(process) = listed_window(number).map(|w| w.process) else { return false };
    if let Some(window) = window(number) {
        if window.is("AXMinimized") {
            window.turn_off("AXMinimized");
        }
        window.turn_on("AXMain");
        window.act("AXRaise");
    }
    let app = Element::app(process);
    app.turn_on("AXFrontmost") | activate(process)
}

pub fn activate(process: i32) -> bool {
    const OVER_OTHERS: usize = 2;
    objc2::rc::autoreleasepool(|_| unsafe {
        let class = class!(NSRunningApplication);
        let app: Option<Retained<AnyObject>> = msg_send![class, runningApplicationWithProcessIdentifier: process];
        app.is_some_and(|app| msg_send![&*app, activateWithOptions: OVER_OTHERS])
    })
}

/// Flags for a key that is held down with another one.
pub const COMMAND: u64 = 1 << 20;

const TO_SESSION: u32 = 1;

pub fn press(key: u16, flags: u64) {
    for is_down in [true, false] {
        if let Some(event) = Cf::made(unsafe { CGEventCreateKeyboardEvent(null(), key, is_down) }) {
            unsafe {
                CGEventSetFlags(event.0, flags);
                CGEventPost(TO_SESSION, event.0);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(12));
    }
}

pub fn cursor() -> Point {
    Cf::made(unsafe { CGEventCreate(null()) }).map(|e| unsafe { CGEventGetLocation(e.0) }).unwrap_or_default()
}

pub fn put_cursor(at: Point) -> bool {
    unsafe { CGWarpMouseCursorPosition(at) == 0 }
}

const MOVED: u32 = 5;

/// A real move, so that what lies under the mouse notices it.
pub fn move_to(at: Point) -> bool {
    let Some(event) = Cf::made(unsafe { CGEventCreateMouseEvent(null(), MOVED, at, 0) }) else { return false };
    unsafe { CGEventPost(TO_SESSION, event.0) };
    true
}

pub fn click(at: Point) -> bool {
    const DOWN: u32 = 1;
    const UP: u32 = 2;
    [MOVED, DOWN, UP].into_iter().all(|kind| {
        let Some(event) = Cf::made(unsafe { CGEventCreateMouseEvent(null(), kind, at, 0) }) else { return false };
        unsafe { CGEventPost(TO_SESSION, event.0) };
        std::thread::sleep(std::time::Duration::from_millis(25));
        true
    })
}

/// Up is positive.
pub fn scroll(at: Point, lines: i32) -> bool {
    const LINES: u32 = 1;
    put_cursor(at);
    let Some(event) = Cf::made(unsafe { CGEventCreateScrollWheelEvent2(null(), LINES, 1, lines, 0, 0) }) else {
        return false;
    };
    unsafe {
        CGEventSetLocation(event.0, at);
        CGEventPost(TO_SESSION, event.0);
    }
    true
}

/// Macs slow down apps nobody looks at, and then a short tap would be missed. The Mac itself may still go to sleep.
pub fn stay_quick() {
    const ON_REQUEST: u64 = 0x00EF_FFFF;
    const FOR_A_PERSON: u32 = 0x21;
    unsafe extern "C" {
        fn pthread_set_qos_class_self_np(class: u32, less: i32) -> i32;
    }
    objc2::rc::autoreleasepool(|_| unsafe {
        pthread_set_qos_class_self_np(FOR_A_PERSON, 0);
        let info: Option<Retained<AnyObject>> = msg_send![class!(NSProcessInfo), processInfo];
        let why = objc2_foundation::NSString::from_str("Waits for the right Option key");
        let Some(info) = info else { return };
        let activity: Option<Retained<AnyObject>> =
            msg_send![&*info, beginActivityWithOptions: ON_REQUEST, reason: &*why];
        // It ends when this is let go of, so it never is
        std::mem::forget(activity);
    })
}

/// How long nobody touched the keyboard, the mouse or the trackpad, in seconds.
pub fn idle() -> f64 {
    const ANYTHING: u32 = u32::MAX;
    unsafe { CGEventSourceSecondsSinceLastEventType(HARDWARE, ANYTHING) }
}

/// The number of a key and its flag
pub type Modifier = (u16, u64);
pub const RIGHT_OPTION: Modifier = (61, 0x40);
pub const LEFT_OPTION: Modifier = (58, 0x20);

/// If this key is down. It asks for that one key and learns nothing about any other.
pub fn is_down((key, flag): Modifier) -> bool {
    unsafe { CGEventSourceKeyState(HARDWARE, key) || CGEventSourceFlagsState(HARDWARE) & flag != 0 }
}

/// Presses the key like a hand would, for tests.
#[cfg(test)]
pub fn hold((key, flag): Modifier, is_down: bool) {
    const FLAGS_CHANGED: u32 = 12;
    const TO_HARDWARE: u32 = 0;
    unsafe extern "C" {
        fn CGEventSourceCreate(state: i32) -> Ref;
        fn CGEventSetType(event: Ref, kind: u32);
    }
    unsafe {
        let source = Cf::made(CGEventSourceCreate(HARDWARE)).unwrap();
        let event = Cf::made(CGEventCreateKeyboardEvent(source.0, key, is_down)).unwrap();
        CGEventSetType(event.0, FLAGS_CHANGED);
        CGEventSetFlags(event.0, if is_down { 0x80100 | flag } else { 0x100 });
        CGEventPost(TO_HARDWARE, event.0);
    }
}

/// How often the mouse was clicked so far.
pub fn count_of_clicks() -> u32 {
    const DOWN: [u32; 2] = [1, 3];
    DOWN.iter().map(|kind| unsafe { CGEventSourceCounterForEventType(HARDWARE, *kind) }).sum()
}

/// How often any key was pressed so far. Which ones is not part of it.
pub fn count_of_keys() -> u32 {
    const KEY_DOWN: u32 = 10;
    unsafe { CGEventSourceCounterForEventType(HARDWARE, KEY_DOWN) }
}

pub fn is_locked() -> bool {
    let session = Cf::made(unsafe { CGSessionCopyCurrentDictionary() });
    session.is_none_or(|s| s.get("CGSSessionScreenIsLocked").and_then(|l| l.as_bool()).unwrap_or(false))
}

pub fn is_screen_on() -> bool {
    unsafe { CGDisplayIsAsleep(CGMainDisplayID()) == 0 }
}

/// Films, calls and slides keep the screen on.
pub fn is_watching() -> bool {
    let mut status = null();
    unsafe { IOPMCopyAssertionsStatus(&mut status) };
    let on = |key: &str, of: &Cf| of.get(key).and_then(|v| v.as_number()).is_some_and(|n| n > 0.0);
    Cf::made(status).is_some_and(|s| on("PreventUserIdleDisplaySleep", &s) || on("NoDisplaySleepAssertion", &s))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Display {
    pub number: u32,
    pub is_built_in: bool,
    /// From the top left corner of the main one
    pub area: Rect,
    /// Without the menu bar and the dock
    pub room: Rect,
}

/// All screens, the main one first.
pub fn displays() -> Vec<Display> {
    objc2::rc::autoreleasepool(|_| unsafe {
        let screens: Option<Retained<AnyObject>> = msg_send![class!(NSScreen), screens];
        let Some(screens) = screens else { return Vec::new() };
        let count: usize = msg_send![&*screens, count];
        let mut found = Vec::new();
        let mut height = 0.0;
        for i in 0..count {
            let screen: Retained<AnyObject> = msg_send![&*screens, objectAtIndex: i];
            let area: objc2_foundation::NSRect = msg_send![&*screen, frame];
            let room: objc2_foundation::NSRect = msg_send![&*screen, visibleFrame];
            if i == 0 {
                height = area.size.height;
            }
            // Here the system counts from the bottom, and everywhere else from the top
            let turn = |r: objc2_foundation::NSRect| Rect {
                origin: Point { x: r.origin.x, y: height - r.origin.y - r.size.height },
                size: Size { width: r.size.width, height: r.size.height },
            };
            let about: Retained<AnyObject> = msg_send![&*screen, deviceDescription];
            let about = Cf::lent(Retained::as_ptr(&about) as Ref);
            let number = about.and_then(|a| a.get("NSScreenNumber")?.as_number()).unwrap_or(0.0) as u32;
            let is_built_in = CGDisplayIsBuiltin(number) != 0;
            found.push(Display { number, is_built_in, area: turn(area), room: turn(room) });
        }
        found
    })
}

/// Shows a window over everything without making this app the active one, also over apps that fill the screen.
pub fn show_over_all(window: *mut c_void) {
    const EVERY_SPACE: usize = 1;
    const STAYS: usize = 1 << 4;
    const NOT_IN_CYCLE: usize = 1 << 6;
    const BESIDE_FULL_SCREEN: usize = 1 << 8;
    const LIKE_STATUS: isize = 25;
    let window = window as *mut AnyObject;
    if window.is_null() {
        return;
    }
    unsafe {
        let behaviour = EVERY_SPACE | STAYS | NOT_IN_CYCLE | BESIDE_FULL_SCREEN;
        let _: () = msg_send![window, setCollectionBehavior: behaviour];
        let _: () = msg_send![window, setLevel: LIKE_STATUS];
        let _: () = msg_send![window, orderFrontRegardless];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_come_back_the_same() {
        assert_eq!(Cf::text("Größe 🏸 ok").as_text().unwrap(), "Größe 🏸 ok");
        assert_eq!(Cf::text("").as_text().unwrap(), "");
        let list = Cf::list(&[Cf::text("a"), Cf::text("b")]);
        assert_eq!(list.as_list().iter().filter_map(Cf::as_text).collect::<Vec<_>>(), ["a", "b"]);
        assert!(list.as_text().is_none() && list.get("a").is_none() && list.as_number().is_none());
        assert!(Cf::text("a") == Cf::text("a") && Cf::text("a") != Cf::text("b"));
    }

    #[test]
    fn the_computer_can_be_asked() {
        assert!(idle() >= 0.0);
        stay_quick();
        assert!(Element::app(1).get("AXNothing").is_none());
        let _ = (is_down(RIGHT_OPTION), count_of_clicks(), count_of_keys(), is_locked(), is_watching(), is_screen_on());
        let _ = (on_screen(), everywhere(), front(), cursor(), may_read_windows(), may_see_screen());
        for display in displays() {
            assert!(display.area.size.width >= display.room.size.width, "{display:?}");
        }
    }
}
