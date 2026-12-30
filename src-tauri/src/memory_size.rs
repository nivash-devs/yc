//! How much memory the computer has, in bytes.

#[cfg(windows)]
pub fn total() -> Option<u64> {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut state = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut state) }.ok()?;
    Some(state.ullTotalPhys)
}

#[cfg(not(windows))]
pub fn total() -> Option<u64> {
    let said = std::process::Command::new("/usr/sbin/sysctl").args(["-n", "hw.memsize"]).output().ok()?;
    String::from_utf8(said.stdout).ok()?.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_memory_is_known() {
        assert!(super::total().is_some_and(|bytes| bytes > 1_000_000_000));
    }
}
