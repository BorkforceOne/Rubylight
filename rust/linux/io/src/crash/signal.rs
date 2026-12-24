//! Only async-signal-safe system calls and bounded stack storage after a fault.
//! Record the module and file offset without unwinding or taking the loader lock.
use super::{CRASHED, PATH};
use std::sync::atomic::Ordering;

fn write(fd: i32, mut bytes: &[u8]) {
    while !bytes.is_empty() {
        // SAFETY: the bytes live until write returns. A broken report is best effort.
        let n = unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) };
        if n <= 0 {
            return;
        }
        bytes = &bytes[n as usize..];
    }
}

/// Parse the executable map containing the interrupted instruction. Device,
/// inode, paths and absolute addresses never go into the report.
fn place(line: &[u8], ip: usize) -> Option<(&[u8], usize)> {
    let parse = |s: &[u8]| usize::from_str_radix(std::str::from_utf8(s).ok()?, 16).ok();
    let mut fields = line.split(|&b| b == b' ');
    let mut range = fields.next()?.split(|&b| b == b'-');
    let start = parse(range.next()?)?;
    if ip < start || ip >= parse(range.next()?)? || fields.next()?.get(2) != Some(&b'x') {
        return None;
    }
    let offset = parse(fields.next()?)?.checked_add(ip - start)?;
    let path = line.strip_suffix(b" (deleted)").unwrap_or(line);
    let name = path.rsplit(|&b| b == b'/').next()?;
    (path.contains(&b'/')
        && !name.is_empty()
        && name.len() <= 255
        && name
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(b)))
    .then_some((name, offset))
}

fn record_place(fd: i32, maps: i32, ip: usize) {
    let mut line = [0; 1024];
    let mut bytes = [0; 2048];
    let mut len = 0;
    loop {
        // SAFETY: maps is an open descriptor and bytes is writable.
        let n = unsafe { libc::read(maps, bytes.as_mut_ptr().cast(), bytes.len()) };
        if n <= 0 {
            break;
        }
        for &b in &bytes[..n as usize] {
            if b == b'\n' {
                if len < line.len()
                    && let Some((name, mut offset)) = place(&line[..len], ip)
                {
                    let mut hex = [0; size_of::<usize>() * 2];
                    for digit in hex.iter_mut().rev() {
                        *digit = b"0123456789abcdef"[offset & 15];
                        offset >>= 4;
                    }
                    write(fd, name);
                    write(fd, b" ");
                    write(fd, &hex);
                    write(fd, b"\n");
                    return;
                }
                len = 0;
            } else if len < line.len() {
                line[len] = b;
                len += 1;
            }
        }
    }
}

extern "C" fn crashed(signal: i32, _: *mut libc::siginfo_t, context: *mut libc::c_void) {
    if !CRASHED.swap(true, Ordering::SeqCst)
        && let Some(path) = PATH.get()
    {
        // SAFETY: path is a static CString. SA_SIGINFO gives us the kernel's
        // live ucontext for this thread. Descriptors are consumed once.
        unsafe {
            let fd = libc::open(
                path.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600,
            );
            if fd >= 0 {
                write(
                    fd,
                    concat!("Rubylight ", env!("CARGO_PKG_VERSION"), " signal ").as_bytes(),
                );
                write(
                    fd,
                    &[
                        b'0' + (signal / 10) as u8,
                        b'0' + (signal % 10) as u8,
                        b'\n',
                    ],
                );
                #[cfg(target_arch = "x86_64")]
                let ip = (*context.cast::<libc::ucontext_t>()).uc_mcontext.gregs
                    [libc::REG_RIP as usize] as usize;
                #[cfg(target_arch = "aarch64")]
                let ip = (*context.cast::<libc::ucontext_t>()).uc_mcontext.pc as usize;
                #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
                let ip = {
                    let _ = context;
                    0
                };
                if ip != 0 {
                    let maps = libc::open(
                        c"/proc/self/maps".as_ptr(),
                        libc::O_RDONLY | libc::O_CLOEXEC,
                    );
                    if maps >= 0 {
                        record_place(fd, maps, ip);
                        libc::close(maps);
                    }
                }
                libc::close(fd);
            }
        }
    }
    // SAFETY: SA_RESETHAND restored the default action. Keep the system's
    // normal core dump and exit status, even on a signal raised by software.
    unsafe { libc::raise(signal) };
}

pub(super) fn watch(signals: &[i32]) -> std::io::Result<()> {
    // SAFETY: action is filled before the call. The handler lives for the process.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = crashed as *const () as usize;
        action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK | libc::SA_RESETHAND;
        for &signal in signals {
            if libc::sigaction(signal, &action, std::ptr::null_mut()) != 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_interrupted_module_and_relative_offset_leave_the_process() {
        let line = b"c000-e000 r-xp 00001000 00:01 123   /private path/libva.so.2 (deleted)";
        assert_eq!(place(line, 0xc234), Some((&b"libva.so.2"[..], 0x1234)));
        assert_eq!(place(line, 0xe000), None);
        assert_eq!(place(b"c000-e000 rw-p 0 00:00 0 /home/data", 0xc234), None);
    }
}
