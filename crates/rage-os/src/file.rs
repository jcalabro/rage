use core::ffi::CStr;

use carbyne_sys::os::fs::{self, OpenFlags, ResolveMode};

use crate::close;

/// The longest path accepted, including the final zero byte.
const PATH_BYTES: usize = 1025;

pub(crate) fn open(path: &[u8], flags: OpenFlags) -> Option<carbyne_sys::Fd> {
    let mut name = [0_u8; PATH_BYTES];
    name.get_mut(..path.len())?.copy_from_slice(path);
    let name = CStr::from_bytes_until_nul(&name).ok()?;
    // A zero byte inside the path would open some other file.
    if name.to_bytes().len() != path.len() {
        return None;
    }
    fs::open_at(None, name, flags, ResolveMode::NONE, 0o644).ok()
}

/// Reads a file into `buffer` and returns the part that was filled. Fails if the file cannot be
/// read. A file larger than the buffer is cut.
pub fn read_file<'a>(path: &[u8], buffer: &'a mut [u8]) -> Option<&'a [u8]> {
    let file = open(path, OpenFlags::READ)?;
    let mut len = 0;
    let result = loop {
        let room = buffer.get_mut(len..).unwrap_or_default();
        if room.is_empty() {
            break true;
        }
        match fs::read(file, room) {
            Ok(0) => break true,
            Ok(got) => len += got,
            Err(_) => break false,
        }
    };
    close(file);
    result.then(|| buffer.get(..len).unwrap_or_default())
}

/// The size of a file.
#[must_use]
pub fn file_bytes(path: &[u8]) -> Option<usize> {
    let file = open(path, OpenFlags::READ)?;
    let size = fs::fstat(file).ok().map(|s| s.size);
    close(file);
    usize::try_from(size?).ok()
}

/// Adds text to the end of a file, creating it if needed. Returns whether all of it was written.
#[must_use]
pub fn append_file(path: &[u8], mut text: &[u8]) -> bool {
    let flags = OpenFlags::WRITE
        .union(OpenFlags::CREATE)
        .union(OpenFlags::APPEND);
    let Some(file) = open(path, flags) else {
        return false;
    };
    while !text.is_empty() {
        match fs::write(file, text) {
            Ok(sent @ 1..) => text = text.get(sent..).unwrap_or_default(),
            Ok(0) | Err(_) => break,
        }
    }
    close(file);
    text.is_empty()
}
