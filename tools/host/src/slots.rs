//! The host's hold on the slots of the shim's frame ring (2.0.4).
//!
//! The ring's textures belong to the game's process. A slot the host is using is marked in the shared block (`ovrshim/ipc.h`
//! `slotBusyMask`) and the shim never draws into a marked slot. Who does what:
//!
//! - **C++ (`nvenc/hostlib`) has the mechanisms**, the ones that need the block's layout or the GPU. `nvh_ipc_take_frame` reads the newest
//!   frame and marks its slot in the same step (the mark has to be set before the read is validated, so the two cannot be separated);
//!   `nvh_ipc_slot_busy` clears a mark; `nvh_gpu_marker` / `nvh_gpu_marker_reached` say whether the GPU has executed what was queued
//!   before a point (frame generation's copy of a slot). The library knows nothing of leases, and keeps no list of slots.
//! - **This module owns every slot's lifetime.** A [`SlotLease`] is the host's hold on one slot, made once for each frame taken. The slot
//!   goes back to the shim when the lease is released or dropped, whatever path the frame takes: encoded, superseded in the intake queue,
//!   replaced in the encoder's mailbox, discarded on an error, or left over when the pipeline stops. No other code clears a mark.
//!
//! Until 2.0.4 the pipeline cleared the marks by hand at each of those places (and, for a while on the 2.0.4 branch, the C++ generator
//! cleared some): the rule was a convention across two languages, and a new exit path could forget it.
use crate::nvh;
use alvr_common::parking_lot::Mutex;
use std::{
    ffi::c_void,
    sync::{
        atomic::{AtomicU32, AtomicUsize, Ordering},
        Arc,
    },
};

pub(crate) struct Slots {
    /// the shim's IPC block (0 = none, or closed: the leases still alive then give nothing back, the block may be gone)
    ipc: AtomicUsize,
    /// leases alive per slot. One at most while the shim keeps to the mask (it never publishes into a marked slot); counted so that a
    /// second lease on a slot, should one ever exist, keeps the mark until the last one goes
    held: Vec<AtomicU32>,
    /// frame generation: slots whose history copy the GPU has not executed yet, each with the marker queued behind its copy
    /// (`release_when_read`). The one list of that fact: the C++ side only answers for a marker.
    reading: Mutex<Vec<(SlotLease, i32)>>,
}

/// The host's hold on one ring slot. Not `Clone`: one frame, one hold. Dropping it gives the slot back.
pub(crate) struct SlotLease {
    slots: Arc<Slots>,
    slot: u32,
    live: bool,
}

impl Slots {
    pub fn new(ipc: usize) -> Arc<Self> {
        // the ring's size is the block's layout: asked, not repeated here (no shim: no ring, and nothing is ever leased)
        let count = if ipc == 0 { 0 } else { (unsafe { nvh::nvh_ipc_slots() }).max(0) as usize };
        Self::with_slots(ipc, count)
    }

    fn with_slots(ipc: usize, count: usize) -> Arc<Self> {
        Arc::new(Self { ipc: AtomicUsize::new(ipc), held: (0..count).map(|_| AtomicU32::new(0)).collect(), reading: Mutex::new(Vec::new()) })
    }

    /// The hold on the slot of a frame `nvh_ipc_take_frame` has just returned (the mark is already set, by that call).
    pub fn lease(self: &Arc<Self>, slot: u32) -> SlotLease {
        if let Some(n) = self.held.get(slot as usize) {
            n.fetch_add(1, Ordering::AcqRel);
        }
        SlotLease { slots: Arc::clone(self), slot, live: true }
    }

    fn give_back(&self, slot: u32) {
        let Some(n) = self.held.get(slot as usize) else { return };
        if n.fetch_sub(1, Ordering::AcqRel) == 1 {
            let ipc = self.ipc.load(Ordering::Acquire);
            if ipc != 0 {
                unsafe { nvh::nvh_ipc_slot_busy(ipc as *mut c_void, slot, 0) };
            }
        }
    }

    /// Frame generation has queued its copy of the slot (`nvh_fg_ingest`): the hold lasts until the GPU has executed it, which `marker`
    /// (`nvh_gpu_marker`, queued behind the copy) tells. The copy is only queued when the ingest returns; released then, the shim could
    /// draw the next frame into a texture not read yet. A marker below 0 (none could be made) counts as reached at the next ask.
    pub fn release_when_read(&self, lease: SlotLease, marker: i32) {
        self.reading.lock().push((lease, marker));
    }

    /// Gives back the slots whose copy the GPU has executed; returns how many are still being read. `flush`: submit the device's queued
    /// commands first (for a caller with no encode coming, whose copy would otherwise sit in the queue). The encoder thread only (the
    /// encoder device's immediate context).
    pub fn release_read(&self, nvh_handle: *mut c_void, flush: bool) -> usize {
        let mut reading = self.reading.lock();
        reading.retain(|(_, marker)| *marker >= 0 && !nvh_handle.is_null() && unsafe { nvh::nvh_gpu_marker_reached(nvh_handle, *marker, flush as i32) } == 0);
        reading.len()
    }

    /// The pipeline has stopped: what is still being read goes back now, and from here on nothing touches the block (the host closes it
    /// next; a lease dropped later gives nothing back).
    pub fn close(&self) {
        self.reading.lock().clear();
        self.ipc.store(0, Ordering::Release);
    }

    #[cfg(test)]
    fn held(&self, slot: u32) -> u32 {
        self.held[slot as usize].load(Ordering::Acquire)
    }
}

impl SlotLease {
    /// Gives the slot back now (once: the drop that follows does nothing). For the one place that releases at a chosen moment, the
    /// encoder after its encode has returned; everywhere else the drop is the release.
    pub fn release(&mut self) {
        if self.live {
            self.live = false;
            self.slots.give_back(self.slot);
        }
    }
}

impl Drop for SlotLease {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // no IPC block (0): the counts are the test, nothing is called on the C++ side

    #[test]
    fn a_dropped_lease_gives_the_slot_back_once() {
        let s = Slots::with_slots(0, 6);
        let lease = s.lease(3);
        assert_eq!(s.held(3), 1);
        drop(lease);
        assert_eq!(s.held(3), 0);
        let mut lease = s.lease(3);
        lease.release();
        lease.release();
        assert_eq!(s.held(3), 0);
        drop(lease); // released already: the drop gives nothing back a second time
        assert_eq!(s.held(3), 0);
    }

    #[test]
    fn a_slot_leased_twice_is_held_until_the_last_lease_goes() {
        let s = Slots::with_slots(0, 6);
        let (a, b) = (s.lease(2), s.lease(2));
        drop(a);
        assert_eq!(s.held(2), 1);
        drop(b);
        assert_eq!(s.held(2), 0);
    }

    #[test]
    fn a_slot_being_read_is_held_until_the_read_is_reported_done() {
        let s = Slots::with_slots(0, 6);
        s.release_when_read(s.lease(4), 0);
        assert_eq!(s.held(4), 1);
        assert_eq!(s.release_read(std::ptr::null_mut(), false), 0); // no encoder: nothing can still be reading
        assert_eq!(s.held(4), 0);
    }

    #[test]
    fn close_gives_back_what_is_being_read_and_a_slot_out_of_range_is_ignored() {
        let s = Slots::with_slots(0, 6);
        s.release_when_read(s.lease(1), -1);
        s.close();
        assert_eq!(s.held(1), 0);
        drop(s.lease(99));
    }
}
