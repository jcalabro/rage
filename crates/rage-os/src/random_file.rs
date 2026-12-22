use core::arch::asm;

use carbyne_sys::Fd;
use carbyne_sys::os::fs::{self, OpenFlags};

use crate::close;
use crate::file::open;

/// A file that any thread can read at any place.
#[derive(Debug, Clone, Copy)]
pub struct RandomFile(Fd);

impl RandomFile {
    /// Opens a file. It stays open until [`RandomFile::close`].
    #[must_use]
    pub fn open(path: &[u8]) -> Option<Self> {
        open(path, OpenFlags::READ).map(Self)
    }

    #[must_use]
    pub fn bytes(self) -> Option<u64> {
        fs::fstat(self.0).ok().map(|s| s.size)
    }

    /// Fills `to` with the bytes at an offset. Fails if there are not that many.
    #[must_use]
    pub fn read(self, mut offset: u64, mut to: &mut [u8]) -> bool {
        while !to.is_empty() {
            let Some(got @ 1..) = read_at(self.0, offset, to) else {
                return false;
            };
            offset += got as u64;
            to = to.get_mut(got..).unwrap_or_default();
        }
        true
    }

    pub fn close(self) {
        close(self.0);
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const PREAD: usize = 17;
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
const PREAD: usize = 67;

/// The system call `pread64`, which carbyne offers on macOS only.
///
/// The alternative without unsafe code is to load whole tables, which with six men are up to a
/// gigabyte each. Mapping the files would be faster but not safer: a file that shrinks while it
/// is mapped kills the process that touches it.
#[expect(unsafe_code, reason = "there is no safe way to make this system call")]
fn read_at(file: Fd, offset: u64, to: &mut [u8]) -> Option<usize> {
    let result: isize;
    // SAFETY: `Fd` is a transparent wrapper of the number, which it does not give out.
    let file: i32 = unsafe { core::mem::transmute(file) };
    #[cfg(target_arch = "x86_64")]
    // SAFETY: the kernel writes at most `to.len()` bytes to `to`, which we have for ourselves.
    // It keeps every register but the ones named here and does not touch our stack.
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") PREAD => result,
            in("rdi") file as isize,
            in("rsi") to.as_mut_ptr(),
            in("rdx") to.len(),
            in("r10") offset,
            lateout("rcx") _,
            lateout("r11") _,
            options(nostack),
        );
    }
    #[cfg(target_arch = "aarch64")]
    // SAFETY: as above.
    unsafe {
        asm!(
            "svc 0",
            in("x8") PREAD,
            inlateout("x0") file as isize => result,
            in("x1") to.as_mut_ptr(),
            in("x2") to.len(),
            in("x3") offset,
            options(nostack),
        );
    }
    usize::try_from(result).ok()
}
