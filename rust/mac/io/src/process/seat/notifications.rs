//! Console-user notifications without an AppKit application or a main run loop.

use super::{Event, Owned, Ref};
use dispatch2::{DispatchQueue, DispatchQueueAttr};
use objc2_core_foundation::{CFArray, CFString};
use std::{
    ptr,
    sync::{Arc, mpsc::Sender},
};

#[repr(C)]
struct Context {
    version: isize,
    info: Ref,
    retain: extern "C" fn(Ref) -> Ref,
    release: extern "C" fn(Ref),
    description: Option<extern "C" fn(Ref) -> Ref>,
}

#[link(name = "SystemConfiguration", kind = "framework")]
unsafe extern "C" {
    fn SCDynamicStoreCreate(
        allocator: Ref,
        name: &CFString,
        callback: extern "C" fn(Ref, Ref, Ref),
        context: &mut Context,
    ) -> Ref;
    fn SCDynamicStoreKeyCreateConsoleUser(allocator: Ref) -> Ref;
    fn SCDynamicStoreSetNotificationKeys(store: Ref, keys: &CFArray<CFString>, patterns: Ref)
    -> u8;
    fn SCDynamicStoreSetDispatchQueue(store: Ref, queue: Ref) -> u8;
}

extern "C" fn retain(info: Ref) -> Ref {
    // SAFETY: The caller holds a reference to the Arc supplied in subscribe.
    unsafe { Arc::increment_strong_count(info.cast::<Sender<Event>>()) };
    info
}

extern "C" fn release(info: Ref) {
    // SAFETY: SystemConfiguration balances each retain with one release.
    unsafe { Arc::decrement_strong_count(info.cast::<Sender<Event>>()) };
}

extern "C" fn changed(_: Ref, _: Ref, info: Ref) {
    // SAFETY: The store retains the context throughout callback delivery.
    let sender = unsafe { &*info.cast::<Sender<Event>>() };
    let _ = sender.send(Event::Changed);
}

pub(super) struct Subscription(Owned);

impl Drop for Subscription {
    fn drop(&mut self) {
        // SAFETY: A null queue cancels delivery before the store is released.
        unsafe { SCDynamicStoreSetDispatchQueue(self.0.0, ptr::null()) };
    }
}

pub(super) fn subscribe(sender: Sender<Event>) -> Option<Subscription> {
    let sender = Arc::new(sender);
    let mut context = Context {
        version: 0,
        info: Arc::as_ptr(&sender).cast(),
        retain,
        release,
        description: None,
    };
    let name = CFString::from_static_str("Rubylight login");
    let queue = DispatchQueue::new("org.rubylight.login", DispatchQueueAttr::SERIAL);
    // SAFETY: The store copies the context and retains its info and the queue.
    // The create calls return owned CF objects and the key is a CFString.
    unsafe {
        let store = Owned::new(SCDynamicStoreCreate(
            ptr::null(),
            &name,
            changed,
            &mut context,
        ))?;
        let key = Owned::new(SCDynamicStoreKeyCreateConsoleUser(ptr::null()))?;
        let keys = CFArray::from_objects(&[&*key.0.cast::<CFString>()]);
        if SCDynamicStoreSetNotificationKeys(store.0, &keys, ptr::null()) == 0
            || SCDynamicStoreSetDispatchQueue(store.0, ptr::from_ref(&*queue).cast()) == 0
        {
            return None;
        }
        Some(Subscription(store))
    }
}
