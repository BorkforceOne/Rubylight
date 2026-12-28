//! A single encoder may request a converted generation after its first RGB picture.

use super::*;

impl<T> Latest<T> {
    /// Make at most one attempt per connection. A later change of reader,
    /// capture device, or processing requirements returns to RGB for the
    /// rest of this connection instead of cycling between generations.
    pub(in crate::stream) fn offer_direct_rgb(
        &self,
        consumer: &Arc<Consumer>,
        conversion: impl FnOnce() -> Option<DirectRgb>,
    ) {
        if consumer.direct_attempt.is_completed() || !self.direct_available.load(Ordering::Acquire)
        {
            return;
        }
        // A visible pointer or panel can make early frames ineligible.
        // Do not spend the attempt until the encoder can use a conversion.
        let Some(request) = conversion() else { return };
        consumer.direct_attempt.call_once(|| {
            let mut state = self.state.lock().unwrap();
            if state.image.is_none()
                || state.recovery.active()
                || state.generation != consumer.released.load(Ordering::Acquire)
            {
                return;
            }
            // Same order as subscribe. A join either prevents or revokes
            // this request before the new reader can claim a picture.
            let readers = self.changed.lock().unwrap();
            let mut live = readers.iter().filter(|r| r.strong_count() > 0);
            if live
                .next()
                .is_some_and(|r| r.as_ptr() == Arc::as_ptr(consumer))
                && live.next().is_none()
            {
                state.direct = Some(request);
            }
        });
    }

    pub(in crate::stream) fn direct_rgb(&self) -> Option<DirectRgb> {
        self.state.lock().unwrap().direct
    }

    pub(in crate::stream) fn require_rgb(&self) {
        self.state.lock().unwrap().direct = None;
    }

    /// A driver publish can race a second viewer or a feature turning on.
    /// Compare the generation's immutable tag under the publication lock.
    pub(in crate::stream) fn publish_direct(
        &self,
        image: Arc<T>,
        captured: Instant,
        focus: Option<bool>,
        desktop_updated: bool,
        conversion: DirectRgb,
    ) -> Result<bool> {
        self.publish(image, captured, focus, desktop_updated, |state| {
            state.direct == Some(conversion)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conversion() -> DirectRgb {
        let mut values = [0; 20];
        values[..4].copy_from_slice(&[1920, 1080, 1920, 1080]);
        values[9..=10].fill(1f32.to_bits());
        DirectRgb::new(values).unwrap()
    }

    #[test]
    fn a_join_revokes_the_only_reader_before_the_next_publication() -> Result<()> {
        let latest = Latest::new();
        let owner = latest.subscribe(Weak::new())?;
        latest.publish_captured(Arc::new(1), Instant::now())?;
        let color = conversion();
        latest.offer_direct_rgb(&owner, || panic!("RGB diagnostics still pending"));
        latest.direct_available.store(true, Ordering::Release);
        latest.offer_direct_rgb(&owner, || None);
        assert_eq!(latest.direct_rgb(), None);
        latest.offer_direct_rgb(&owner, || Some(color));
        assert!(latest.publish_direct(Arc::new(2), Instant::now(), None, true, color)?);
        let guest = latest.subscribe(Weak::new())?;
        assert_eq!(latest.direct_rgb(), None);
        assert!(!latest.publish_direct(Arc::new(3), Instant::now(), None, true, color)?);
        latest.publish_captured(Arc::new(4), Instant::now())?;
        latest.offer_direct_rgb(&guest, || Some(color));
        assert_eq!(latest.direct_rgb(), None);
        drop(guest);
        latest.offer_direct_rgb(&owner, || panic!("a second ring change"));
        assert_eq!(*latest.current()?.unwrap(), 4);
        Ok(())
    }

    #[test]
    fn capture_recovery_never_inherits_a_conversion() -> Result<()> {
        let latest = Latest::new();
        let owner = latest.subscribe(Weak::new())?;
        latest.publish_captured(Arc::new(1), Instant::now())?;
        latest.direct_available.store(true, Ordering::Release);
        latest.offer_direct_rgb(&owner, || Some(conversion()));
        assert!(latest.direct_rgb().is_some());
        latest.begin_recovery()?;
        assert_eq!(latest.direct_rgb(), None);
        assert!(!latest.publish_direct(Arc::new(2), Instant::now(), None, true, conversion())?);
        assert!(latest.needs_release(&owner));
        Ok(())
    }
}
