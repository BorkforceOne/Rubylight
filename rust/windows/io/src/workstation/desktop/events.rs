//! Listen for the RDP control's own disconnect reason. The control raises it
//! once and offers no property for it. This only observes for the host log.
use super::*;
use windows::{
    Win32::{
        Foundation::E_NOTIMPL,
        System::Com::{
            EXCEPINFO, IConnectionPoint, IConnectionPointContainer, IDispatch_Impl, IDispatch_Vtbl,
            ITypeInfo,
        },
    },
    core::implement,
};

/// `IMsTscAxEvents`, a dispatch-only interface:
/// <https://learn.microsoft.com/windows/win32/termserv/imstscaxevents-interface>.
#[interface("336D5562-EFA8-482E-8CB3-C5C0FC7A7DB6")]
unsafe trait IMsTscAxEvents: IDispatch {}

/// `OnDisconnected(long discReason)`.
const ON_DISCONNECTED: i32 = 4;

#[implement(IMsTscAxEvents)]
struct Sink(Arc<OnceLock<i32>>);

impl IMsTscAxEvents_Impl for Sink_Impl {}

impl IDispatch_Impl for Sink_Impl {
    fn GetTypeInfoCount(&self) -> windows::core::Result<u32> {
        Ok(0)
    }
    fn GetTypeInfo(&self, _: u32, _: u32) -> windows::core::Result<ITypeInfo> {
        Err(E_NOTIMPL.into())
    }
    fn GetIDsOfNames(
        &self,
        _: *const GUID,
        _: *const PCWSTR,
        _: u32,
        _: u32,
        _: *mut i32,
    ) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Invoke(
        &self,
        id: i32,
        _: *const GUID,
        _: u32,
        _: DISPATCH_FLAGS,
        parameters: *const DISPPARAMS,
        _: *mut VARIANT,
        _: *mut EXCEPINFO,
        _: *mut u32,
    ) -> windows::core::Result<()> {
        if id != ON_DISCONNECTED {
            return Ok(());
        }
        // SAFETY: the control keeps its parameters live for this call. The
        // first argument is read only if one exists and is tagged VT_I4.
        unsafe {
            if let Some(parameters) = parameters.as_ref()
                && parameters.cArgs == 1
                && let Some(value) = parameters.rgvarg.as_ref()
                && value.Anonymous.Anonymous.vt == VT_I4
            {
                let _ = self.0.set(value.Anonymous.Anonymous.Anonymous.lVal);
            }
        }
        Ok(())
    }
}

pub(super) struct Events {
    point: IConnectionPoint,
    cookie: u32,
    reason: Arc<OnceLock<i32>>,
}

impl Events {
    pub(super) fn listen(control: &IDispatch) -> Result<Self> {
        let reason = Arc::new(OnceLock::new());
        let sink: IMsTscAxEvents = Sink(Arc::clone(&reason)).into();
        let sink: IUnknown = sink.cast()?;
        let container: IConnectionPointContainer = control.cast()?;
        // SAFETY: the control and sink are live on this STA. The connection
        // point holds its own sink reference until `Unadvise`.
        unsafe {
            let point = container.FindConnectionPoint(&IMsTscAxEvents::IID)?;
            let cookie = point.Advise(&sink)?;
            Ok(Self {
                point,
                cookie,
                reason,
            })
        }
    }

    pub(super) fn disconnected(&self) -> Option<i32> {
        self.reason.get().copied()
    }
}

impl Drop for Events {
    fn drop(&mut self) {
        // SAFETY: the cookie came from this connection point and is used once.
        let _ = unsafe { self.point.Unadvise(self.cookie) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_disconnect_event_sets_the_reason_once() {
        let reason = Arc::new(OnceLock::new());
        let sink: IMsTscAxEvents = Sink(Arc::clone(&reason)).into();
        let sink: IDispatch = sink.cast().unwrap();
        let raise = |id: i32, value: &Variant| {
            let parameters = DISPPARAMS {
                rgvarg: (&value.0 as *const VARIANT).cast_mut(),
                cArgs: 1,
                ..Default::default()
            };
            // SAFETY: the parameters point at live locals for the whole call.
            unsafe {
                sink.Invoke(
                    id,
                    &GUID::zeroed(),
                    0,
                    DISPATCH_METHOD,
                    &parameters,
                    None,
                    None,
                    None,
                )
            }
            .unwrap();
        };
        raise(22, &Variant::int(-5));
        raise(ON_DISCONNECTED, &Variant::text("2055"));
        assert_eq!(reason.get(), None);
        raise(ON_DISCONNECTED, &Variant::int(2055));
        raise(ON_DISCONNECTED, &Variant::int(1));
        assert_eq!(reason.get(), Some(&2055));
    }
}
