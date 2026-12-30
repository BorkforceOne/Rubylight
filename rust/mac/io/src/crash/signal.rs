//! Only async-signal-safe system calls and bounded stack storage after a fault.
//! Record the module and file offset without unwinding or taking the loader lock.
use super::{CRASHED, PATH};
use std::sync::atomic::{AtomicPtr, Ordering};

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

/// The start of dyld's record of what is loaded, `dyld_all_image_infos`.
#[repr(C)]
struct AllImages {
    version: u32,
    count: u32,
    images: *const Image,
}
/// `mach_header_64`.
#[repr(C)]
struct Header {
    magic: u32,
    cpu: [i32; 2],
    kind: u32,
    commands: u32,
    commands_size: u32,
    flags: u32,
    reserved: u32,
}
#[repr(C)]
struct Image {
    header: *const Header,
    path: *const libc::c_char,
    modified: usize,
}
#[repr(C)]
#[derive(Default)]
struct DyldInfo {
    address: u64,
    size: u64,
    format: i32,
}
unsafe extern "C" {
    static mach_task_self_: libc::mach_port_t;
    fn task_info(task: libc::mach_port_t, flavor: u32, out: *mut i32, count: *mut u32) -> i32;
}
static IMAGES: AtomicPtr<AllImages> = AtomicPtr::new(std::ptr::null_mut());

/// Finds dyld's record while asking is still safe. It stays where it is for the process' life.
fn find_images() {
    const TASK_DYLD_INFO: u32 = 17;
    let mut info = DyldInfo::default();
    // The kernel counts the structure without its padding.
    let mut count = 5;
    // SAFETY: the out-pointers are live and the count is what fits.
    let result = unsafe {
        task_info(
            mach_task_self_,
            TASK_DYLD_INFO,
            (&raw mut info).cast(),
            &mut count,
        )
    };
    if result == 0 {
        IMAGES.store(info.address as *mut AllImages, Ordering::Release);
    }
}

/// How many bytes the code of a loaded image covers from its header on.
///
/// # Safety
/// `header` is the header of a loaded 64-bit image.
unsafe fn code_size(header: *const Header) -> usize {
    // SAFETY: the load commands follow the header and each names its size.
    unsafe {
        let mut at = header.add(1).cast::<u8>();
        for _ in 0..(*header).commands {
            let command = at.cast::<libc::load_command>();
            if (*command).cmd == libc::LC_SEGMENT_64 {
                let segment = at.cast::<libc::segment_command_64>();
                if (&(*segment).segname)[..7] == b"__TEXT\0".map(|b| b as libc::c_char) {
                    return (*segment).vmsize as usize;
                }
            }
            at = at.add((*command).cmdsize as usize);
        }
    }
    0
}

/// Writes the name of the image that contains the interrupted instruction and the offset in it.
/// Paths and absolute addresses never go into the report.
fn record_place(fd: i32, ip: usize) {
    let all = IMAGES.load(Ordering::Acquire);
    if all.is_null() {
        return;
    }
    // SAFETY: dyld's record is live. Its list is null while dyld changes it, and there is no
    // lock to take that the interrupted thread could not hold itself.
    unsafe {
        let images = (&raw const (*all).images).read_volatile();
        if images.is_null() {
            return;
        }
        for index in 0..(*all).count as usize {
            let image = &*images.add(index);
            let start = image.header as usize;
            if image.path.is_null()
                || start == 0
                || ip < start
                || ip - start >= code_size(image.header)
            {
                continue;
            }
            let path = std::ffi::CStr::from_ptr(image.path).to_bytes();
            let name = path.rsplit(|&b| b == b'/').next().unwrap_or_default();
            if name.is_empty()
                || name.len() > 255
                || !name
                    .iter()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(b))
            {
                return;
            }
            let mut offset = ip - start;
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
                let state = (*context.cast::<libc::ucontext_t>()).uc_mcontext;
                #[cfg(target_arch = "aarch64")]
                let ip = (*state).__ss.__pc as usize;
                #[cfg(target_arch = "x86_64")]
                let ip = (*state).__ss.__rip as usize;
                record_place(fd, ip);
                libc::close(fd);
            }
        }
    }
    // SAFETY: both calls are async-signal-safe. SA_RESETHAND leaves SIGTRAP and SIGILL alone here,
    // so the default action is put back by hand. Keep the system's normal crash report and exit
    // status, even on a signal raised by software.
    unsafe {
        libc::signal(signal, libc::SIG_DFL);
        libc::raise(signal);
    }
}

pub(super) fn watch(signals: &[i32]) -> std::io::Result<()> {
    find_images();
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
