//! Is anybody else using the processors? Timed games on a busy machine measure the machine.

use rage_os::{pause, read_file};

/// Clock ticks that all processors together spent working, and all ticks, since the start of the
/// machine. Reads the first line of `/proc/stat`.
#[must_use]
pub fn ticks(stat: &[u8]) -> Option<(u64, u64)> {
    let line = stat.split(|b| *b == b'\n').next()?;
    let mut words = str::from_utf8(line).ok()?.split_ascii_whitespace();
    if words.next()? != "cpu" {
        return None;
    }
    let (mut all, mut idle) = (0_u64, 0_u64);
    // user, nice, system, idle, waiting for disks, two kinds of interrupts, stolen. What follows
    // is part of the first two already.
    for (place, word) in words.take(8).enumerate() {
        let count = word.parse().ok()?;
        all = all.saturating_add(count);
        if place == 3 || place == 4 {
            idle = idle.saturating_add(count);
        }
    }
    Some((all.saturating_sub(idle), all))
}

/// How many percent of the machine are in use, measured for a moment. Nothing if the system does
/// not tell.
#[must_use]
pub fn percent_busy() -> Option<u64> {
    let look = || ticks(read_file(b"/proc/stat", &mut [0; 512])?);
    let (busy_before, all_before) = look()?;
    pause(400_000_000);
    let (busy, all) = look()?;
    let all = all.checked_sub(all_before).filter(|n| *n > 0)?;
    Some(busy.saturating_sub(busy_before).saturating_mul(100) / all)
}

/// Microseconds during which somebody waited for a processor, since the start of the machine.
/// Reads the text of `/proc/pressure/cpu`.
#[must_use]
pub fn waited(pressure: &[u8]) -> Option<u64> {
    let line = str::from_utf8(pressure).ok()?.lines().next()?;
    let total = line.strip_prefix("some ")?.split("total=").nth(1)?;
    total.trim_end().parse().ok()
}

/// The same for this machine now. Nothing if the system does not tell.
#[must_use]
pub fn waited_so_far() -> Option<u64> {
    waited(read_file(b"/proc/pressure/cpu", &mut [0; 512])?)
}
