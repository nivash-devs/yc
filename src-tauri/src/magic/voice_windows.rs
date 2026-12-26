//! The microphone on Windows.
use super::{Ending, LONGEST, PIECE, RATE, is_no_tap, loudness};
use anyhow::{Result, bail};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::{
    CALLBACK_NULL, HWAVEIN, WAVE_FORMAT_PCM, WAVE_MAPPER, WAVEFORMATEX, WAVEHDR, waveInAddBuffer, waveInClose,
    waveInOpen, waveInPrepareHeader, waveInReset, waveInStart, waveInUnprepareHeader,
};

const DONE: u32 = 1;
const FORMAT: WAVEFORMATEX = WAVEFORMATEX {
    wFormatTag: WAVE_FORMAT_PCM as u16,
    nChannels: 1,
    nSamplesPerSec: RATE,
    nAvgBytesPerSec: RATE * 2,
    nBlockAlign: 2,
    wBitsPerSample: 16,
    cbSize: 0,
};

/// The first time takes half a second longer, so that is over before anyone wants to talk. It hears nothing.
pub fn warm_up() {
    unsafe {
        let mut mic = HWAVEIN::default();
        if waveInOpen(Some(&mut mic), WAVE_MAPPER, &FORMAT, None, None, CALLBACK_NULL) == 0 {
            waveInClose(mic);
        }
    }
}

/// Records for as long as `listening` stays true. `level` gets how loud it is, from 0 to 1.
pub fn record(listening: &AtomicBool, mut level: impl FnMut(f32)) -> Result<Vec<i16>> {
    let since = Instant::now();
    let mut heard = Vec::new();
    let mut sound = vec![[0i16; PIECE]; 8];
    let mut heads = [WAVEHDR::default(); 8];
    let size = size_of::<WAVEHDR>() as u32;
    unsafe {
        let mut mic = HWAVEIN::default();
        if waveInOpen(Some(&mut mic), WAVE_MAPPER, &FORMAT, None, None, CALLBACK_NULL) != 0 {
            bail!("I can't use the microphone. Check that one is connected and that Windows lets apps use it");
        }
        if !is_no_tap(listening, since) {
            waveInClose(mic);
            return Ok(heard);
        }
        for (head, sound) in heads.iter_mut().zip(&mut sound) {
            head.lpData = windows::core::PSTR(sound.as_mut_ptr() as _);
            head.dwBufferLength = PIECE as u32 * 2;
            waveInPrepareHeader(mic, head, size);
            waveInAddBuffer(mic, head, size);
        }
        waveInStart(mic);
        let start = Instant::now();
        let mut ending = Ending::default();
        let mut next = 0;
        while !ending.is_over(listening.load(Ordering::SeqCst)) && start.elapsed() < LONGEST {
            // Windows fills them in turn
            while flags(&heads[next]) & DONE != 0 {
                let got = &sound[next][..heads[next].dwBytesRecorded as usize / 2];
                ending.levels.push(loudness(got));
                level(loudness(got));
                heard.extend_from_slice(got);
                heads[next].dwFlags &= !DONE;
                heads[next].dwBytesRecorded = 0;
                waveInAddBuffer(mic, &mut heads[next], size);
                next = (next + 1) % heads.len();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // Gives back the rest, also a piece that is not full yet
        waveInReset(mic);
        for i in (next..heads.len()).chain(0..next) {
            heard.extend_from_slice(&sound[i][..(heads[i].dwBytesRecorded as usize / 2).min(PIECE)]);
            waveInUnprepareHeader(mic, &mut heads[i], size);
        }
        waveInClose(mic);
    }
    Ok(heard)
}

/// Windows changes it at any time.
fn flags(head: &WAVEHDR) -> u32 {
    unsafe { std::ptr::addr_of!(head.dwFlags).read_volatile() }
}
