//! Only async-signal-safe system calls and bounded stack storage after a fault.
//! Record the module and file offset without unwinding or taking the loader lock.
use super::{CRASHED, PATH};
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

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
// dyld invokes the add callback for existing images too. Each slot is published once,
// never reused or freed. A signal may interrupt either callback at any instruction.
struct Image {
    start: usize,
    size: usize,
    name: Box<[u8]>,
    loaded: AtomicBool,
}

const LIMIT: usize = 2048;
static IMAGES: [OnceLock<Image>; LIMIT] = [const { OnceLock::new() }; LIMIT];
static NEXT: AtomicUsize = AtomicUsize::new(0);

unsafe extern "C" {
    fn _dyld_register_func_for_add_image(callback: extern "C" fn(*const Header, isize));
    fn _dyld_register_func_for_remove_image(callback: extern "C" fn(*const Header, isize));
}

extern "C" fn added(header: *const Header, _: isize) {
    let Some(slot) = IMAGES.get(NEXT.fetch_add(1, Ordering::Relaxed)) else {
        return;
    };
    // SAFETY: dyld keeps the image loaded throughout this callback. Copy the name now.
    unsafe {
        let mut info: libc::Dl_info = std::mem::zeroed();
        if libc::dladdr(header.cast(), &mut info) == 0 || info.dli_fname.is_null() {
            return;
        }
        let path = std::ffi::CStr::from_ptr(info.dli_fname).to_bytes();
        let name = path.rsplit(|&b| b == b'/').next().unwrap_or_default();
        if name.is_empty()
            || name.len() > 255
            || !name
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(b))
        {
            return;
        }
        let _ = slot.set(Image {
            start: header as usize,
            size: code_size(header),
            name: name.into(),
            loaded: AtomicBool::new(true),
        });
    }
}

extern "C" fn removed(header: *const Header, _: isize) {
    for image in IMAGES.iter().filter_map(OnceLock::get) {
        if image.start == header as usize {
            image.loaded.store(false, Ordering::Release);
        }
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
fn record_place(fd: i32, ip: usize, images: &[OnceLock<Image>]) {
    for image in images.iter().filter_map(OnceLock::get) {
        let Some(mut offset) = ip.checked_sub(image.start) else {
            continue;
        };
        if offset >= image.size || !image.loaded.load(Ordering::Acquire) {
            continue;
        }
        let mut hex = [0; size_of::<usize>() * 2];
        for digit in hex.iter_mut().rev() {
            *digit = b"0123456789abcdef"[offset & 15];
            offset >>= 4;
        }
        write(fd, &image.name);
        write(fd, b" ");
        write(fd, &hex);
        write(fd, b"\n");
        return;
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
                record_place(fd, ip, &IMAGES);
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
    static REGISTERED: OnceLock<()> = OnceLock::new();
    REGISTERED.get_or_init(|| {
        // SAFETY: these callbacks live for the lifetime of the process.
        unsafe {
            _dyld_register_func_for_remove_image(removed);
            _dyld_register_func_for_add_image(added);
        }
    });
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

#[test]
fn interrupted_image_changes_do_not_block_or_attribute_a_reused_address() {
    use std::{
        io::{Read, Seek},
        os::fd::AsRawFd,
    };
    let mut log = tempfile::tempfile().unwrap();
    let images = [OnceLock::new(), OnceLock::new()];
    for (i, name) in ["old", "new"].into_iter().enumerate() {
        let image = images[i].get_or_init(|| {
            record_place(log.as_raw_fd(), 0x103, &images);
            Image {
                start: 0x100,
                size: 8,
                name: name.as_bytes().into(),
                loaded: AtomicBool::new(true),
            }
        });
        record_place(log.as_raw_fd(), 0x103, &images);
        image.loaded.store(false, Ordering::Release);
    }
    log.rewind().unwrap();
    let mut text = String::new();
    log.read_to_string(&mut text).unwrap();
    assert_eq!(text, "old 0000000000000003\nnew 0000000000000003\n");
}
