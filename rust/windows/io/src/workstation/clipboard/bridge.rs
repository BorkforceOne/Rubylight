//! Clipboard I/O exclusively inside the verified worker. Authorization is
//! challenged over the private pipe while the clipboard is locked.
use super::ClipboardPrivacyWatch;
use crate::workstation::identity::WorkerIdentity;
use anyhow::{Result, ensure};
use windows::{
    Win32::{
        Foundation::{
            ERROR_SUCCESS, GetLastError, GlobalFree, HANDLE, HGLOBAL, HWND, SetLastError,
        },
        System::{DataExchange::*, Memory::*},
        UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
        },
    },
    core::w,
};
const TEXT: u32 = 13;
const MAX_TEXT: usize = 8192;

struct Lock;
impl Lock {
    fn open(owner: HWND) -> Result<Self> {
        // SAFETY: this message-only owner was created on the bound child
        // thread. Never wait for a busy clipboard under an old revision.
        unsafe { OpenClipboard(Some(owner))? };
        Ok(Self)
    }
}
// Both the sequence and the format list must be sampled under OpenClipboard.
// A zero return from EnumClipboardFormats can also mean an API failure.
fn fresh_empty(sequence: u32, first_format: u32, success: bool) -> bool {
    sequence == 0 && first_format == 0 && success
}
impl Lock {
    fn initialize_child(&self, worker: &WorkerIdentity) -> Result<()> {
        worker.require_supervised_child()?;
        // SAFETY: this lock excludes writers, and the supervised worker is
        // still on its pinned child desktop. Never reset a populated board.
        unsafe {
            SetLastError(ERROR_SUCCESS);
            let format = EnumClipboardFormats(0);
            let success = GetLastError() == ERROR_SUCCESS;
            ensure!(
                fresh_empty(crate::clipboard::sequence(), format, success),
                "child clipboard changed or unavailable"
            );
            EmptyClipboard()?;
            SetLastError(ERROR_SUCCESS);
            ensure!(EnumClipboardFormats(0) == 0 && GetLastError() == ERROR_SUCCESS);
        }
        Ok(())
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        // SAFETY: this guard balances one successful OpenClipboard.
        unsafe {
            let _ = CloseClipboard();
        }
    }
}
/// Allocate all formats before replacing the worker's previous clipboard.
struct Pending {
    format: u32,
    allocation: Option<HGLOBAL>,
}
impl Pending {
    fn new(format: u32, bytes: &[u8]) -> Result<Self> {
        ensure!(format != 0 && !bytes.is_empty());
        // SAFETY: only this pending item owns the fresh movable allocation.
        unsafe {
            let mem = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len())?;
            let item = Self {
                format,
                allocation: Some(mem),
            };
            let target = GlobalLock(mem).cast::<u8>();
            ensure!(!target.is_null());
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), target, bytes.len());
            let _ = GlobalUnlock(mem);
            Ok(item)
        }
    }
    fn publish(mut self, _lock: &Lock) -> Result<()> {
        let mem = self
            .allocation
            .ok_or_else(|| anyhow::anyhow!("clipboard allocation missing"))?;
        // SAFETY: SetClipboardData takes ownership only on success.
        unsafe {
            SetClipboardData(self.format, Some(HANDLE(mem.0)))?;
        }
        self.allocation = None;
        Ok(())
    }
}
impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(mem) = self.allocation.take() {
            // SAFETY: only allocations not transferred to Windows remain.
            unsafe {
                let _ = GlobalFree(Some(mem));
            }
        }
    }
}

struct Owner(HWND);
impl Drop for Owner {
    fn drop(&mut self) {
        // SAFETY: this child thread created the message-only owner.
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}
pub struct Bridge {
    owner: Owner,
    last: u32,
}
impl Bridge {
    pub fn new(worker: &WorkerIdentity) -> Result<Self> {
        worker.require_supervised_child()?;
        // SAFETY: static class, no external messages or user content.
        let owner = Owner(unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("Work"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )?
        });
        let mut this = Self { owner, last: 0 };
        if crate::clipboard::sequence() == 0 {
            Lock::open(this.owner.0)?.initialize_child(worker)?;
        }
        this.revision()?;
        worker.recheck()?;
        Ok(this)
    }
    pub fn revision(&mut self) -> Result<(u32, bool)> {
        let now = crate::clipboard::sequence();
        ensure!(now != 0 && now >= self.last, "clipboard sequence reset");
        self.last = now;
        // SAFETY: these are format availability checks only.
        let text = unsafe {
            let private =
                RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
            private != 0
                && IsClipboardFormatAvailable(private).is_err()
                && IsClipboardFormatAvailable(TEXT).is_ok()
        };
        Ok((now, text))
    }
    pub fn copy(
        &mut self,
        expected: u32,
        watch: &ClipboardPrivacyWatch,
        allowed: impl FnOnce() -> bool,
    ) -> Result<String> {
        let _lock = Lock::open(self.owner.0)?;
        watch.recheck()?;
        ensure!(self.revision()? == (expected, true) && allowed() && watch.unchanged());
        // SAFETY: hold the clipboard until the bounded global allocation has
        // been copied and unlocked. Reject unfinished or malformed UTF-16.
        let text = unsafe {
            let h = HGLOBAL(GetClipboardData(TEXT)?.0);
            let size = GlobalSize(h);
            ensure!(size > 0 && size <= 2 * (MAX_TEXT + 1) && size.is_multiple_of(2));
            let ptr = GlobalLock(h).cast::<u16>();
            ensure!(!ptr.is_null());
            let data = std::slice::from_raw_parts(ptr, size / 2);
            let value = data
                .iter()
                .position(|&n| n == 0)
                .map(|end| String::from_utf16(&data[..end]));
            let _ = GlobalUnlock(h);
            value.ok_or_else(|| anyhow::anyhow!("unterminated clipboard"))??
        };
        ensure!(text.len() <= MAX_TEXT && self.revision()? == (expected, true));
        watch.recheck()?;
        Ok(text)
    }
    pub fn paste(
        &mut self,
        expected: u32,
        text: Option<&str>,
        watch: &ClipboardPrivacyWatch,
        allowed: impl FnOnce() -> bool,
    ) -> Result<u32> {
        let value = if let Some(text) = text {
            ensure!(!text.is_empty() && !text.contains('\0') && text.len() <= MAX_TEXT);
            text.encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()
        } else {
            vec![1]
        };
        // SAFETY: static, nul-terminated private Win32 format names.
        let items = unsafe {
            let format = if text.is_some() {
                TEXT
            } else {
                RegisterClipboardFormatW(w!("Rubylight.Work.PendingFiles"))
            };
            [
                Pending::new(
                    RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing")),
                    &[0; 4],
                )?,
                Pending::new(
                    RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory")),
                    &[0; 4],
                )?,
                Pending::new(
                    RegisterClipboardFormatW(w!("CanUploadToCloudClipboard")),
                    &[0; 4],
                )?,
                Pending::new(format, &value)?,
            ]
        };
        let lock = Lock::open(self.owner.0)?;
        watch.recheck()?;
        ensure!(self.revision()?.0 == expected && allowed() && watch.unchanged());
        // SAFETY: the owner window and clipboard guard are live on this thread.
        unsafe {
            EmptyClipboard()?;
        }
        for item in items {
            ensure!(watch.unchanged());
            item.publish(&lock)?;
        }
        drop(lock);
        // SAFETY: reject an intervening replacement after Windows synthesizes formats.
        ensure!(unsafe { GetClipboardOwner()? } == self.owner.0);
        watch.recheck()?;
        let n = self.revision()?.0;
        ensure!(n > expected);
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_provably_empty_fresh_board_can_be_initialized() {
        assert!(fresh_empty(0, 0, true));
        assert!(!fresh_empty(0, TEXT, true));
        assert!(!fresh_empty(0, 0xc123, true));
        assert!(!fresh_empty(0, 0, false));
        assert!(!fresh_empty(1, 0, true));
    }
}
