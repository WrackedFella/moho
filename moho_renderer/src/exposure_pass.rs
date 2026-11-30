//! Luminance histogram pass and its non-blocking readback.

/// Staging buffers the histogram is read back through.
pub(crate) const READBACK_SLOTS: usize = 3;

/// Bookkeeping for the readback staging slots: each is free, in flight (copied into, not
/// yet mapped) or ready (mapped, holding a histogram).
pub(crate) struct ReadbackRing;

impl ReadbackRing {
    /// A ring with every slot free.
    pub(crate) fn new() -> Self {
        todo!("all slots free")
    }

    /// Takes a free slot to copy this frame's histogram into and marks it in flight;
    /// `None` when every slot is busy, so the frame skips the copy instead of stalling.
    pub(crate) fn acquire(&mut self) -> Option<usize> {
        todo!("claim a free slot")
    }

    /// Marks an in-flight `slot` as mapped and ready to read.
    pub(crate) fn mark_ready(&mut self, slot: usize) {
        let _ = slot;
        todo!("in flight -> ready")
    }

    /// Hands back the ready slot acquired most recently, and frees it along with every
    /// older ready slot; `None` when none is ready.
    pub(crate) fn take_newest(&mut self) -> Option<usize> {
        todo!("newest ready slot")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_skips_when_every_slot_is_in_flight() {
        let mut ring = ReadbackRing::new();
        let claimed: Vec<_> = (0..READBACK_SLOTS).map(|_| ring.acquire()).collect();

        let fourth = ring.acquire();

        assert!(claimed.iter().all(Option::is_some), "{claimed:?}");
        let mut slots: Vec<_> = claimed.into_iter().flatten().collect();
        slots.sort_unstable();
        slots.dedup();
        assert_eq!(
            slots.len(),
            READBACK_SLOTS,
            "each acquire gets its own slot"
        );
        assert_eq!(fourth, None, "no free slot: skip the copy");
        assert_eq!(ring.take_newest(), None, "in flight is not ready");
    }

    #[test]
    fn ring_hands_back_the_newest_ready_slot() {
        let mut ring = ReadbackRing::new();
        let oldest = ring.acquire().expect("free slot");
        let newer = ring.acquire().expect("free slot");
        let in_flight = ring.acquire().expect("free slot");
        ring.mark_ready(oldest);
        ring.mark_ready(newer);

        let taken = ring.take_newest();

        assert_eq!(taken, Some(newer));
        assert_eq!(
            ring.take_newest(),
            None,
            "nothing stale is handed back twice"
        );
        let freed: Vec<_> = (0..2).filter_map(|_| ring.acquire()).collect();
        assert_eq!(freed.len(), 2, "both ready slots are free again");
        assert!(!freed.contains(&in_flight), "the in-flight slot stays busy");
        assert_eq!(ring.acquire(), None);
    }
}
