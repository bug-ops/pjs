//! Allocator that over-aligns every block for SIMD loads and stores.

use std::alloc::{AllocError, Allocator, Global, Layout};
use std::ptr::NonNull;

/// Forwards to [`Global`] with every layout widened to at least `align` bytes.
///
/// `Vec<u8, SimdAligned>` therefore keeps its buffer aligned to `align` across
/// growth, shrinking and drop, while the process-wide `#[global_allocator]` (mimalloc
/// when the `mimalloc` feature is on) still serves the memory. Blocks are exactly the
/// requested size, so `Vec::capacity` equals the capacity that was asked for.
#[derive(Debug, Clone, Copy)]
pub(super) struct SimdAligned {
    align: usize,
}

impl SimdAligned {
    /// `align` must be a power of two; a different value makes every allocation fail
    pub(super) const fn new(align: usize) -> Self {
        Self { align }
    }

    pub(super) const fn align(self) -> usize {
        self.align
    }

    fn widen(self, layout: Layout) -> Result<Layout, AllocError> {
        layout.align_to(self.align).map_err(|_| AllocError)
    }

    /// Re-derive the layout that `allocate` handed to [`Global`] for `layout`
    ///
    /// # Safety
    /// `layout` must be one an earlier successful `allocate` of `self` received.
    unsafe fn widen_allocated(self, layout: Layout) -> Layout {
        // SAFETY: `allocate` accepted this layout, so rounding its size up to the
        // widened alignment already succeeded and the alignment is a power of two.
        unsafe { Layout::from_size_align_unchecked(layout.size(), layout.align().max(self.align)) }
    }
}

// SAFETY: every method forwards to `Global` with a layout derived only from the caller's
// layout and `self.align`, identically on allocate, grow, shrink and deallocate, so a block
// is always freed with the layout it was allocated with. `Global` upholds the trait's
// contract (zero-sized layouts included, returning a dangling pointer aligned to the layout).
unsafe impl Allocator for SimdAligned {
    fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        Global.allocate(self.widen(layout)?)
    }

    fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        Global.allocate_zeroed(self.widen(layout)?)
    }

    unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
        // SAFETY: the caller guarantees `layout` is the one `ptr` was allocated with.
        let layout = unsafe { self.widen_allocated(layout) };
        // SAFETY: `ptr` was allocated by `self`, hence by `Global` with the widened layout.
        unsafe { Global.deallocate(ptr, layout) }
    }

    unsafe fn grow(
        &self,
        ptr: NonNull<u8>,
        old_layout: Layout,
        new_layout: Layout,
    ) -> Result<NonNull<[u8]>, AllocError> {
        let new_layout = self.widen(new_layout)?;
        // SAFETY: the caller guarantees `old_layout` is the one `ptr` was allocated with.
        let old_layout = unsafe { self.widen_allocated(old_layout) };
        // SAFETY: `ptr` is a block of `self`, hence of `Global` fitting the widened
        // `old_layout`; the size relation to `new_layout` is the caller's and widening keeps it.
        unsafe { Global.grow(ptr, old_layout, new_layout) }
    }

    unsafe fn grow_zeroed(
        &self,
        ptr: NonNull<u8>,
        old_layout: Layout,
        new_layout: Layout,
    ) -> Result<NonNull<[u8]>, AllocError> {
        let new_layout = self.widen(new_layout)?;
        // SAFETY: the caller guarantees `old_layout` is the one `ptr` was allocated with.
        let old_layout = unsafe { self.widen_allocated(old_layout) };
        // SAFETY: `ptr` is a block of `self`, hence of `Global` fitting the widened
        // `old_layout`; the size relation to `new_layout` is the caller's and widening keeps it.
        unsafe { Global.grow_zeroed(ptr, old_layout, new_layout) }
    }

    unsafe fn shrink(
        &self,
        ptr: NonNull<u8>,
        old_layout: Layout,
        new_layout: Layout,
    ) -> Result<NonNull<[u8]>, AllocError> {
        let new_layout = self.widen(new_layout)?;
        // SAFETY: the caller guarantees `old_layout` is the one `ptr` was allocated with.
        let old_layout = unsafe { self.widen_allocated(old_layout) };
        // SAFETY: `ptr` is a block of `self`, hence of `Global` fitting the widened
        // `old_layout`; the size relation to `new_layout` is the caller's and widening keeps it.
        unsafe { Global.shrink(ptr, old_layout, new_layout) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALIGNMENTS: [usize; 6] = [8, 16, 32, 64, 128, 4096];

    fn layout(size: usize, align: usize) -> Layout {
        Layout::from_size_align(size, align).unwrap()
    }

    #[test]
    fn allocate_honours_alignment_and_exact_size() {
        for align in ALIGNMENTS {
            let alloc = SimdAligned::new(align);
            let block = alloc.allocate(layout(100, 1)).unwrap();
            assert_eq!(block.len(), 100);
            assert!(block.cast::<u8>().as_ptr().addr().is_multiple_of(align));
            // SAFETY: `block` was allocated by `alloc` with this layout.
            unsafe { alloc.deallocate(block.cast(), layout(100, 1)) };
        }
    }

    #[test]
    fn grow_and_shrink_keep_alignment_and_contents() {
        for align in ALIGNMENTS {
            let alloc = SimdAligned::new(align);
            let block = alloc.allocate(layout(64, 1)).unwrap().cast::<u8>();
            // SAFETY: the block is 64 bytes long.
            unsafe { block.as_ptr().write_bytes(0xAB, 64) };

            // SAFETY: `block` came from `alloc` with `layout(64, 1)`; 4096 >= 64.
            let grown = unsafe { alloc.grow(block, layout(64, 1), layout(4096, 1)) }
                .unwrap()
                .cast::<u8>();
            assert!(grown.as_ptr().addr().is_multiple_of(align));
            // SAFETY: the first 64 bytes of the grown block were copied from the old one.
            let head = unsafe { std::slice::from_raw_parts(grown.as_ptr(), 64) };
            assert!(head.iter().all(|&b| b == 0xAB));

            // SAFETY: `grown` is a 4096-byte block of `alloc`; 32 <= 4096.
            let shrunk = unsafe { alloc.shrink(grown, layout(4096, 1), layout(32, 1)) }
                .unwrap()
                .cast::<u8>();
            assert!(shrunk.as_ptr().addr().is_multiple_of(align));
            // SAFETY: the first 32 bytes survive a shrink.
            let head = unsafe { std::slice::from_raw_parts(shrunk.as_ptr(), 32) };
            assert!(head.iter().all(|&b| b == 0xAB));

            // SAFETY: `shrunk` is a 32-byte block of `alloc`.
            unsafe { alloc.deallocate(shrunk, layout(32, 1)) };
        }
    }

    #[test]
    fn zero_sized_layout_yields_aligned_dangling_pointer() {
        for align in ALIGNMENTS {
            let alloc = SimdAligned::new(align);
            let block = alloc.allocate(layout(0, 1)).unwrap();
            assert_eq!(block.len(), 0);
            assert!(block.cast::<u8>().as_ptr().addr().is_multiple_of(align));
            // SAFETY: `block` was allocated by `alloc` with this layout.
            unsafe { alloc.deallocate(block.cast(), layout(0, 1)) };
        }
    }

    #[test]
    fn layout_alignment_above_allocator_alignment_is_kept() {
        let alloc = SimdAligned::new(16);
        let block = alloc.allocate(layout(256, 128)).unwrap();
        assert!(block.cast::<u8>().as_ptr().addr().is_multiple_of(128));
        // SAFETY: `block` was allocated by `alloc` with this layout.
        unsafe { alloc.deallocate(block.cast(), layout(256, 128)) };
    }

    #[test]
    fn non_power_of_two_alignment_fails_to_allocate() {
        assert!(SimdAligned::new(48).allocate(layout(64, 1)).is_err());
    }

    #[test]
    fn vec_growth_stays_aligned() {
        for align in ALIGNMENTS {
            let mut bytes = Vec::new_in(SimdAligned::new(align));
            for round in 0..2048_usize {
                bytes.push(round as u8);
                assert!(bytes.as_ptr().addr().is_multiple_of(align));
            }
            bytes.shrink_to_fit();
            assert!(bytes.as_ptr().addr().is_multiple_of(align));
            assert_eq!(bytes.len(), 2048);
        }
    }
}
