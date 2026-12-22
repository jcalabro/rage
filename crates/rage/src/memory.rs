use carbyne_alloc::{HugePagePolicy, MapConfig, MapError, MemoryMap, PrefaultPolicy};
use carbyne_runtime::thread::ThreadStack;
use carbyne_sys::os::fs::{self, OpenFlags, ResolveMode};

/// Memory that costs nothing until it is touched.
pub(crate) fn lazy_map(bytes: usize, page_size: usize, huge: bool) -> Result<MemoryMap, MapError> {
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
pub(crate) fn lazy_stack(bytes: usize, page_size: usize) -> Option<ThreadStack> {
    ThreadStack::from_memory_map(lazy_map(bytes, page_size, false).ok()?).ok()
}

/// How much memory the system could still give us, if it says.
pub(crate) fn available_bytes() -> Option<usize> {
    let file = fs::open_at(
        None,
        c"/proc/meminfo",
        OpenFlags::READ,
        ResolveMode::NONE,
        0,
    )
    .ok()?;
    let mut text = [0_u8; 1024];
    let got = fs::read(file, &mut text);
    match fs::close(file) {
        Ok(()) | Err(_) => {}
    }
    let text = text.get(..got.ok()?)?;
    let line = text
        .split(|b| *b == b'\n')
        .find_map(|line| line.strip_prefix(b"MemAvailable:"))?;
    let kilobytes = line
        .trim_ascii_start()
        .split(|b| *b == b' ')
        .next()
        .and_then(rage_uci::parse_int)?;
    usize::try_from(kilobytes).ok()?.checked_mul(1024)
}
