//! A size request goes to the originating RDP ActiveX control on its own
//! STA. It can change only that connection, never a Windows console display.
use super::*;
use crate::{
    ipc::WorkstationMedia,
    workstation::supervisor::service::{self, Envelope},
};
use std::sync::Mutex;

pub(in crate::workstation) type DisplayPipe = Arc<Mutex<DisplayServer>>;
pub(in crate::workstation) struct DisplayServer {
    pipe: WorkstationMedia,
    last: Option<(u64, u64)>,
}
impl DisplayServer {
    pub(in crate::workstation) fn attach(id: &str, pid: u32) -> Result<DisplayPipe> {
        Ok(Arc::new(Mutex::new(Self {
            pipe: WorkstationMedia::client(id, pid)?,
            last: None,
        })))
    }
}
impl Owner {
    pub(super) fn service_display(&mut self) -> Result<()> {
        let Some(pipe) = self.display.clone() else {
            return Ok(());
        };
        let mut server = pipe
            .lock()
            .map_err(|_| anyhow::anyhow!("display control unavailable"))?;
        let Some(bytes) = server.pipe.try_receive()? else {
            return Ok(());
        };
        let Envelope {
            generation,
            sequence,
            body: (session, width, height, scale),
        }: Envelope<(u32, u32, u32, u16)> = serde_json::from_slice(&bytes)?;
        ensure!(
            generation != 0
                && sequence != 0
                && server
                    .last
                    .is_none_or(|(g, n)| g == generation && n < sequence)
        );
        server.last = Some((generation, sequence));
        let pair = self.check()?;
        ensure!(pair.child == session && session > 1 && session != pair.parent);
        let control = &self
            .connection
            .as_ref()
            .context("missing control")?
            .rdp
            .control;
        let applied = resize(control, width, height, scale).is_ok();
        ensure!(self.check()? == pair);
        service::write(
            &server.pipe,
            &Envelope {
                generation,
                sequence,
                body: applied,
            },
        )
    }
}

fn resize(control: &IDispatch, width: u32, height: u32, scale: u16) -> Result<()> {
    ensure!(
        (640..=8192).contains(&width)
            && (480..=4320).contains(&height)
            && width >= height
            && (100..=500).contains(&scale)
    );
    let name = wide("UpdateSessionDisplaySettings");
    let mut id = 0;
    // SAFETY: one live NUL-terminated name and one output DISPID.
    unsafe {
        control.GetIDsOfNames(&GUID::zeroed(), &PCWSTR(name.as_ptr()), 1, 0x0400, &mut id)?;
    }
    // IMsRdpClient9 takes seven unsigned longs, in reverse order for
    // IDispatch. Give the virtual panel a nominal 96 dpi physical size.
    let mm = |pixels: u32| (pixels * 254 + 480) / 960;
    let mut values = [
        100,
        u32::from(scale),
        0,
        mm(height),
        mm(width),
        height,
        width,
    ]
    .map(|n| {
        let mut v = VARIANT::default();
        // SAFETY: only the VT_UI4 member is initialized or read.
        unsafe {
            let inner = &mut *v.Anonymous.Anonymous;
            inner.vt = VT_UI4;
            inner.Anonymous.ulVal = n;
        }
        v
    });
    let args = DISPPARAMS {
        rgvarg: values.as_mut_ptr(),
        cArgs: 7,
        ..Default::default()
    };
    // SAFETY: the variants contain only values and stay live for Invoke.
    unsafe {
        control.Invoke(
            id,
            &GUID::zeroed(),
            0x0400,
            DISPATCH_METHOD,
            &args,
            None,
            None,
            None,
        )?;
    }
    Ok(())
}
