// Copyright (c) 2026 RamazanKara (https://github.com/RamazanKara/Rubylight)
// SPDX-License-Identifier: MIT

//! The device behind one XInput pad (#224): a function driver of its own beside the VHF
//! gamepad, in a WUDFHost of its own per pad.
//!
//! Programs come in through one of two interfaces. The host's is there from the start and lets
//! only SYSTEM and administrators in. The XInput interface appears once the host has said whose
//! pad this is. What a request may do and what it gets is decided in
//! `rubylight_vgamepad_proto::xinput::pad`; this file moves requests in and out and keeps the
//! parked ones.

mod caller;

use std::sync::{Arc, Mutex};

use rubylight_vgamepad_proto::guid_fields;
use rubylight_vgamepad_proto::xinput::pad::{Answer, MAX_REPLY, Opener, Side, XinputPad};
use rubylight_vgamepad_proto::xinput::{HARDWARE_ID, HOST_INTERFACE_GUID, Refusal, pad, wire};
use wdk_sys::{
    GUID, NTSTATUS, PWDFDEVICE_INIT, ULONG, UNICODE_STRING, WDF_FILEOBJECT_CONFIG,
    WDF_IO_QUEUE_CONFIG, WDF_NO_OBJECT_ATTRIBUTES, WDFDEVICE, WDFFILEOBJECT, WDFOBJECT, WDFQUEUE,
    WDFREQUEST, call_unsafe_wdf_function_binding,
};

use crate::entry::wdf_object_attributes_init;
use crate::wdf::Request;
use crate::{STATUS_SUCCESS, nt_success};

const STATUS_CANCELLED: NTSTATUS = 0xC000_0120u32 as i32;
/// `DevicePropertyHardwareID`, a list of strings.
const HARDWARE_ID_PROPERTY: i32 = 1;
/// What the host's interface adds to the device's name, so an open says which side it is.
const HOST_REFERENCE: &str = "host";

struct PadDevice {
    pad: Mutex<XinputPad>,
    /// Parked waits: a `WDFQUEUE` that dispatches nothing by itself.
    waits: usize,
    /// Held from the decision to park a wait until it is in the queue, and while the queue is
    /// emptied. A change in between then finds the wait. Taken before `pad`; a cancelled wait
    /// takes only `pad`, since WDF may report it from inside the forward.
    parking: Mutex<()>,
}

static PADS: Mutex<Vec<(usize, Arc<PadDevice>)>> = Mutex::new(Vec::new());

fn lookup(device: WDFDEVICE) -> Option<Arc<PadDevice>> {
    let pads = PADS.lock().unwrap();
    let found = pads.iter().find(|(known, _)| *known == device as usize);
    found.map(|(_, pad)| Arc::clone(pad))
}

fn guid(uuid: u128) -> GUID {
    let (data1, data2, data3, data4) = guid_fields(uuid);
    GUID {
        Data1: data1,
        Data2: data2,
        Data3: data3,
        Data4: data4,
    }
}

/// Whether Windows adds an XInput pad, and not the VHF gamepad's root device.
pub fn is_pad(device_init: PWDFDEVICE_INIT) -> bool {
    let mut ids = [0u16; 256];
    let mut len: ULONG = 0;
    // SAFETY: `device_init` is live during `EvtDriverDeviceAdd`; `ids` has the passed size in
    // bytes and `len` receives the size used.
    let status = unsafe {
        call_unsafe_wdf_function_binding!(
            WdfFdoInitQueryProperty,
            device_init,
            HARDWARE_ID_PROPERTY,
            core::mem::size_of_val(&ids) as ULONG,
            ids.as_mut_ptr().cast(),
            &mut len
        )
    };
    nt_success(status)
        && ids
            .split(|&unit| unit == 0)
            .any(|id| String::from_utf16_lossy(id).eq_ignore_ascii_case(HARDWARE_ID))
}

/// `EvtDriverDeviceAdd` for an XInput pad.
pub fn device_add(mut device_init: PWDFDEVICE_INIT) -> NTSTATUS {
    let mut files = WDF_FILEOBJECT_CONFIG {
        Size: core::mem::size_of::<WDF_FILEOBJECT_CONFIG>() as ULONG,
        EvtDeviceFileCreate: Some(evt_file_create),
        EvtFileCleanup: Some(evt_file_cleanup),
        AutoForwardCleanupClose: wdk_sys::_WDF_TRI_STATE::WdfUseDefault,
        FileObjectClass: wdk_sys::_WDF_FILEOBJECT_CLASS::WdfFileObjectWdfCannotUseFsContexts,
        ..Default::default()
    };
    let mut attributes = wdf_object_attributes_init();
    attributes.ExecutionLevel = wdk_sys::_WDF_EXECUTION_LEVEL::WdfExecutionLevelPassive;
    attributes.SynchronizationScope =
        wdk_sys::_WDF_SYNCHRONIZATION_SCOPE::WdfSynchronizationScopeNone;
    // SAFETY: `device_init` is live, and both locals are initialized.
    unsafe {
        call_unsafe_wdf_function_binding!(
            WdfDeviceInitSetFileObjectConfig,
            device_init,
            &mut files,
            &mut attributes
        )
    };

    attributes.EvtCleanupCallback = Some(evt_device_cleanup);
    let mut device: WDFDEVICE = core::ptr::null_mut();
    // SAFETY: WDF takes `device_init` over on success; `device` receives the handle.
    let status = unsafe {
        call_unsafe_wdf_function_binding!(
            WdfDeviceCreate,
            &mut device_init,
            &mut attributes,
            &mut device
        )
    };
    if !nt_success(status) {
        dbglog!("XInput pad: WdfDeviceCreate failed: {status:#x}");
        return status;
    }

    let mut parked = WDF_IO_QUEUE_CONFIG {
        Size: core::mem::size_of::<WDF_IO_QUEUE_CONFIG>() as ULONG,
        DispatchType: wdk_sys::_WDF_IO_QUEUE_DISPATCH_TYPE::WdfIoQueueDispatchManual,
        PowerManaged: wdk_sys::_WDF_TRI_STATE::WdfFalse,
        EvtIoCanceledOnQueue: Some(evt_wait_cancelled),
        ..Default::default()
    };
    let mut waits: WDFQUEUE = core::ptr::null_mut();
    // SAFETY: `device` was just created; `parked` is initialized and `waits` receives the queue.
    let status = unsafe {
        call_unsafe_wdf_function_binding!(
            WdfIoQueueCreate,
            device,
            &mut parked,
            WDF_NO_OBJECT_ATTRIBUTES,
            &mut waits
        )
    };
    if !nt_success(status) {
        dbglog!("XInput pad: the queue for waits failed: {status:#x}");
        return status;
    }
    PADS.lock().unwrap().push((
        device as usize,
        Arc::new(PadDevice {
            pad: Mutex::new(XinputPad::new()),
            waits: waits as usize,
            parking: Mutex::new(()),
        }),
    ));

    let mut requests = WDF_IO_QUEUE_CONFIG {
        Size: core::mem::size_of::<WDF_IO_QUEUE_CONFIG>() as ULONG,
        DispatchType: wdk_sys::_WDF_IO_QUEUE_DISPATCH_TYPE::WdfIoQueueDispatchParallel,
        PowerManaged: wdk_sys::_WDF_TRI_STATE::WdfFalse,
        DefaultQueue: wdk_sys::TRUE as u8,
        EvtIoDeviceControl: Some(evt_io_device_control),
        ..Default::default()
    };
    requests.Settings.Parallel.NumberOfPresentedRequests = ULONG::MAX;
    let mut queue: WDFQUEUE = core::ptr::null_mut();
    // SAFETY: as above.
    let status = unsafe {
        call_unsafe_wdf_function_binding!(
            WdfIoQueueCreate,
            device,
            &mut requests,
            WDF_NO_OBJECT_ATTRIBUTES,
            &mut queue
        )
    };
    if !nt_success(status) {
        dbglog!("XInput pad: the request queue failed: {status:#x}");
        return status;
    }

    let mut reference: Vec<u16> = HOST_REFERENCE.encode_utf16().collect();
    let bytes = (reference.len() * 2) as u16;
    let name = UNICODE_STRING {
        Length: bytes,
        MaximumLength: bytes,
        Buffer: reference.as_mut_ptr(),
    };
    // SAFETY: `device` is live; WDF copies the GUID and the string, which outlive the call.
    let status = unsafe {
        call_unsafe_wdf_function_binding!(
            WdfDeviceCreateDeviceInterface,
            device,
            &guid(HOST_INTERFACE_GUID),
            &name
        )
    };
    dbglog!("XInput pad: device added -> {status:#x}");
    status
}

/// Shows the pad to games. An interface made this late has to be switched on as well.
fn show(device: WDFDEVICE) -> NTSTATUS {
    let xinput = guid(wire::INTERFACE_GUID);
    // SAFETY: `device` is live in the callback this runs in; the GUID outlives the call.
    let status = unsafe {
        call_unsafe_wdf_function_binding!(
            WdfDeviceCreateDeviceInterface,
            device,
            &xinput,
            core::ptr::null()
        )
    };
    if nt_success(status) {
        set_shown(device, true);
    }
    status
}

fn set_shown(device: WDFDEVICE, shown: bool) {
    // SAFETY: as in `show`; the interface has no reference string.
    unsafe {
        call_unsafe_wdf_function_binding!(
            WdfDeviceSetDeviceInterfaceState,
            device,
            &guid(wire::INTERFACE_GUID),
            core::ptr::null(),
            u8::from(shown)
        )
    };
}

impl PadDevice {
    /// Answers every parked wait with the pad as it is now.
    fn answer_waits(&self) {
        let _parking = self.parking.lock().unwrap();
        loop {
            let mut raw: WDFREQUEST = core::ptr::null_mut();
            // SAFETY: the queue lives as long as the device, whose callback this runs in.
            let status = unsafe {
                call_unsafe_wdf_function_binding!(
                    WdfIoQueueRetrieveNextRequest,
                    self.waits as WDFQUEUE,
                    &mut raw
                )
            };
            if !nt_success(status) || raw.is_null() {
                return;
            }
            // SAFETY: the queue handed the request over; it is ours to complete.
            let request = unsafe { Request::new(raw) };
            let mut reply = [0; MAX_REPLY];
            let handle = request.file_object_key();
            let answer = self.pad.lock().unwrap().wait_reply(handle, &mut reply);
            match answer {
                Answer::Refused(refusal) => request.complete(refusal.ntstatus()),
                Answer::Done(len) => finish(request, &reply[..len]),
                _ => request.complete(STATUS_SUCCESS),
            }
        }
    }

    /// Puts a wait aside. The caller holds `parking`.
    fn park(&self, raw: WDFREQUEST, handle: pad::Handle) {
        // SAFETY: `raw` is the callback's own request, and the queue belongs to the same device.
        let status = unsafe {
            call_unsafe_wdf_function_binding!(
                WdfRequestForwardToIoQueue,
                raw,
                self.waits as WDFQUEUE
            )
        };
        if !nt_success(status) {
            self.pad.lock().unwrap().wait_ended(handle);
            // SAFETY: a refused forward leaves the request with us.
            unsafe { Request::new(raw) }.complete(status);
        }
    }
}

fn finish(request: Request, reply: &[u8]) {
    if reply.is_empty() {
        request.complete(STATUS_SUCCESS);
        return;
    }
    match request.copy_to_output(reply) {
        Ok(written) => request.complete_with_info(STATUS_SUCCESS, written),
        Err(status) => request.complete(status),
    }
}

/// Which interface was opened. Any other name on the device is no way in.
fn side(file: WDFFILEOBJECT) -> Option<Side> {
    // SAFETY: `file` is the file being created; WDF keeps its name while it exists.
    let name = unsafe { call_unsafe_wdf_function_binding!(WdfFileObjectGetFileName, file) };
    // SAFETY: WDF returns null or a valid string structure.
    let name = match unsafe { name.as_ref() } {
        Some(name) if !name.Buffer.is_null() => {
            // SAFETY: `Length` counts the readable bytes at `Buffer`.
            unsafe { core::slice::from_raw_parts(name.Buffer, usize::from(name.Length) / 2) }
        }
        _ => &[],
    };
    let name = String::from_utf16_lossy(name);
    match name.trim_start_matches('\\') {
        "" => Some(Side::Reader),
        name if name.eq_ignore_ascii_case(HOST_REFERENCE) => Some(Side::Host),
        _ => None,
    }
}

fn requestor(request: WDFREQUEST) -> u32 {
    // SAFETY: `request` is the live request of the running callback.
    unsafe { call_unsafe_wdf_function_binding!(WdfRequestGetRequestorProcessId, request) }
}

fn open(device: WDFDEVICE, request: WDFREQUEST, file: WDFFILEOBJECT) -> Result<(), Refusal> {
    let pad = lookup(device).ok_or(Refusal::NotConnected)?;
    let side = side(file).ok_or(Refusal::InvalidParameter)?;
    // Who a reader is matters only when the pad belongs to a session. `open` checks again.
    let private = pad.pad.lock().unwrap().session().is_some();
    let caller = if side == Side::Host || private {
        caller::identify(request)
    } else {
        None
    };
    let opened = pad.pad.lock().unwrap().open(Opener {
        handle: file as usize,
        process: requestor(request),
        side,
        privileged: caller.is_some_and(|caller| caller.privileged),
        session: caller.map(|caller| caller.session),
    });
    opened
}

unsafe extern "C" fn evt_file_create(
    device: WDFDEVICE,
    request: WDFREQUEST,
    file_object: WDFFILEOBJECT,
) {
    let status = match open(device, request, file_object) {
        Ok(()) => STATUS_SUCCESS,
        Err(refusal) => refusal.ntstatus(),
    };
    // SAFETY: `request` is this callback's create request, completed once.
    unsafe { Request::new(request) }.complete(status);
}

unsafe extern "C" fn evt_file_cleanup(file_object: WDFFILEOBJECT) {
    // SAFETY: `file_object` is valid during its cleanup.
    let device = unsafe { call_unsafe_wdf_function_binding!(WdfFileObjectGetDevice, file_object) };
    let Some(pad) = lookup(device) else {
        return;
    };
    let unplugged = pad.pad.lock().unwrap().close(file_object as usize);
    if unplugged {
        dbglog!("XInput pad: the host left");
        set_shown(device, false);
        pad.answer_waits();
    }
}

unsafe extern "C" fn evt_device_cleanup(object: WDFOBJECT) {
    PADS.lock()
        .unwrap()
        .retain(|(device, _)| *device != object as usize);
}

unsafe extern "C" fn evt_wait_cancelled(queue: WDFQUEUE, request: WDFREQUEST) {
    // SAFETY: `queue` is live inside its callback.
    let device = unsafe { call_unsafe_wdf_function_binding!(WdfIoQueueGetDevice, queue) };
    // SAFETY: WDF gives a cancelled request back to be completed here.
    let request = unsafe { Request::new(request) };
    if let Some(pad) = lookup(device) {
        pad.pad
            .lock()
            .unwrap()
            .wait_ended(request.file_object_key());
    }
    request.complete(STATUS_CANCELLED);
}

unsafe extern "C" fn evt_io_device_control(
    queue: WDFQUEUE,
    raw: WDFREQUEST,
    output_len: usize,
    input_len: usize,
    code: ULONG,
) {
    // SAFETY: `queue` is live inside its callback.
    let device = unsafe { call_unsafe_wdf_function_binding!(WdfIoQueueGetDevice, queue) };
    // SAFETY: `raw` is this callback's own, incomplete request.
    let request = unsafe { Request::new(raw) };
    let Some(pad) = lookup(device) else {
        request.complete(Refusal::NotConnected.ntstatus());
        return;
    };
    let handle = request.file_object_key();
    let process = requestor(raw);
    let mut reply = [0; MAX_REPLY];
    let parking = (code == wire::WAIT_FOR_INPUT).then(|| pad.parking.lock().unwrap());
    let mut ask = |input: &[u8]| {
        pad.pad.lock().unwrap().request(
            pad::Request {
                handle,
                process,
                code,
                input,
                output_len,
            },
            &mut reply,
        )
    };
    // WDF has no buffer to give for a request without input.
    let answer = if input_len == 0 {
        Ok(ask(&[]))
    } else {
        request.with_input_bytes(&mut ask)
    };
    match answer {
        Err(status) => request.complete(status),
        Ok(Answer::Refused(refusal)) => request.complete(refusal.ntstatus()),
        Ok(Answer::Done(len)) => finish(request, &reply[..len]),
        Ok(Answer::Park) => pad.park(raw, handle),
        Ok(Answer::Plugged) => {
            let status = show(device);
            dbglog!("XInput pad: plugged in -> {status:#x}");
            request.complete(status);
        }
        Ok(Answer::Changed) => {
            pad.answer_waits();
            request.complete(STATUS_SUCCESS);
        }
    }
    drop(parking);
}
