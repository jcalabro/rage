use carbyne_alloc::{HugePagePolicy, MapConfig, MapError, MemoryMap, PrefaultPolicy};
use carbyne_runtime::thread::ThreadStack;

use crate::read_file;

/// Memory that costs nothing until it is touched.
pub fn lazy_map(bytes: usize, page_size: usize, huge: bool) -> Result<MemoryMap, MapError> {
    let config = MapConfig {
        prefault: PrefaultPolicy::Lazy,
        huge_pages: if huge {
            HugePagePolicy::Transparent
        } else {
            HugePagePolicy::None
        },
        ..MapConfig::for_page_size(page_size)
    };
    MemoryMap::with_config(bytes, config)
}

/// A thread stack whose pages appear as they are used.
#[must_use]
pub fn lazy_stack(bytes: usize, page_size: usize) -> Option<ThreadStack> {
    ThreadStack::from_memory_map(lazy_map(bytes, page_size, false).ok()?).ok()
}

/// How much memory the system could still give us, if it says.
#[must_use]
pub fn available_bytes() -> Option<usize> {
    let mut text = [0_u8; 1024];
    let text = read_file(b"/proc/meminfo", &mut text)?;
    let line = text
        .split(|b| *b == b'\n')
        .find_map(|line| line.strip_prefix(b"MemAvailable:"))?;
    let kilobytes = line
        .trim_ascii_start()
        .split(|b| *b == b' ')
        .next()
        .and_then(|digits| str::from_utf8(digits).ok()?.parse::<usize>().ok())?;
    kilobytes.checked_mul(1024)
}
