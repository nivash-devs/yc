//! The microphone on a Mac.
use super::{Ending, LONGEST, PIECE, RATE, is_no_tap, loudness};
use anyhow::{Result, bail};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::NSString;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[repr(C)]
struct Format {
    rate: f64,
    id: u32,
    flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels: u32,
    bits: u32,
    reserved: u32,
}

#[repr(C)]
struct Buffer {
    room: u32,
    sound: *mut c_void,
    size: u32,
    user: *mut c_void,
    packets_room: u32,
    packets: *mut c_void,
    packet_count: u32,
}

type OnSound = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut Buffer, *const c_void, u32, *const c_void);

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioQueueNewInput(
        format: *const Format,
        on_sound: OnSound,
        user: *mut c_void,
        run_loop: *const c_void,
        mode: *const c_void,
        flags: u32,
        queue: *mut *mut c_void,
    ) -> i32;
    fn AudioQueueAllocateBuffer(queue: *mut c_void, size: u32, buffer: *mut *mut Buffer) -> i32;
    fn AudioQueueEnqueueBuffer(queue: *mut c_void, buffer: *mut Buffer, count: u32, packets: *const c_void) -> i32;
    fn AudioQueueStart(queue: *mut c_void, at: *const c_void) -> i32;
    fn AudioQueueStop(queue: *mut c_void, at_once: u8) -> i32;
    fn AudioQueueDispose(queue: *mut c_void, at_once: u8) -> i32;
}

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {}

const NOT_ASKED: isize = 0;
const YES: isize = 3;

pub fn may_listen() -> bool {
    permission() == YES
}

/// Lets the system ask, which it does once when the microphone is used. False if the user said no before.
pub fn ask_to_listen() -> bool {
    if permission() != NOT_ASKED {
        return may_listen();
    }
    // Longer than a tap, or it would not even start
    std::thread::spawn(|| {
        let on = AtomicBool::new(true);
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(super::PRESS * 3);
                on.store(false, Ordering::SeqCst);
            });
            let _ = record(&on, |_| ());
        });
    });
    true
}

fn permission() -> isize {
    let sound: Retained<NSString> = NSString::from_str("soun");
    let device: &AnyObject = class!(AVCaptureDevice).as_ref();
    unsafe { msg_send![device, authorizationStatusForMediaType: &*sound] }
}

struct Heard {
    sound: Mutex<Vec<i16>>,
    is_on: AtomicBool,
}

unsafe extern "C" fn on_sound(
    heard: *mut c_void,
    queue: *mut c_void,
    buffer: *mut Buffer,
    _: *const c_void,
    _: u32,
    _: *const c_void,
) {
    let heard = unsafe { &*(heard as *const Heard) };
    let got = unsafe {
        let buffer = &*buffer;
        std::slice::from_raw_parts(buffer.sound as *const i16, buffer.size as usize / 2)
    };
    heard.sound.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(got);
    if heard.is_on.load(Ordering::SeqCst) {
        unsafe { AudioQueueEnqueueBuffer(queue, buffer, 0, null()) };
    }
}

/// Records for as long as `listening` stays true. `level` gets how loud it is, from 0 to 1.
pub fn record(listening: &AtomicBool, mut level: impl FnMut(f32)) -> Result<Vec<i16>> {
    let allowed = permission();
    if ![NOT_ASKED, YES].contains(&allowed) {
        bail!("Allow Entopia to use the microphone in your Mac's settings, then try again");
    }
    let format = Format {
        rate: RATE as f64,
        id: u32::from_be_bytes(*b"lpcm"),
        // Whole numbers with a sign, without gaps
        flags: 4 | 8,
        bytes_per_packet: 2,
        frames_per_packet: 1,
        bytes_per_frame: 2,
        channels: 1,
        bits: 16,
        reserved: 0,
    };
    let since = Instant::now();
    let heard = Heard { sound: Mutex::default(), is_on: AtomicBool::new(true) };
    let mut queue = null_mut();
    unsafe {
        let user = &heard as *const Heard as *mut c_void;
        if AudioQueueNewInput(&format, on_sound, user, null(), null(), 0, &mut queue) != 0 {
            bail!("I can't use the microphone. Check that one is connected");
        }
        for _ in 0..8 {
            let mut buffer = null_mut();
            if AudioQueueAllocateBuffer(queue, PIECE as u32 * 2, &mut buffer) == 0 {
                AudioQueueEnqueueBuffer(queue, buffer, 0, null());
            }
        }
        if !is_no_tap(listening, since) {
            AudioQueueDispose(queue, 1);
            return Ok(Vec::new());
        }
        // The first time the system asks the user here
        if AudioQueueStart(queue, null()) != 0 {
            AudioQueueDispose(queue, 1);
            bail!("I can't use the microphone. Check that one is connected and that your Mac lets Entopia use it");
        }
    }
    let start = Instant::now();
    let mut ending = Ending::default();
    let mut told = 0;
    while !ending.is_over(listening.load(Ordering::SeqCst)) && start.elapsed() < LONGEST {
        std::thread::sleep(Duration::from_millis(20));
        let sound = heard.sound.lock().unwrap_or_else(|e| e.into_inner());
        for piece in sound[told..].chunks_exact(PIECE) {
            ending.levels.push(loudness(piece));
            level(loudness(piece));
            told += PIECE;
        }
    }
    heard.is_on.store(false, Ordering::SeqCst);
    unsafe {
        // Waits until the last piece was handed over, so nothing touches `heard` after this
        AudioQueueStop(queue, 1);
        AudioQueueDispose(queue, 1);
    }
    if allowed == NOT_ASKED && permission() != YES {
        bail!("Allow the microphone when your Mac asks, then hold right Option again");
    }
    Ok(heard.sound.into_inner().unwrap_or_else(|e| e.into_inner()))
}
