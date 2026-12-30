//! Reuse a DirectWrite glyph run across scrolls only when its exact input
//! pixels match. This preserves ClearType blending over highlights, card
//! fills, overhangs from neighboring glyphs and other nonuniform backgrounds.
//!
//! The first draw records DirectWrite's ink bounds. A second draw captures
//! the pixels before and after. Later draws can move by whole pixels in y.
//! Horizontal placement and all glyph data must still agree exactly.

use super::*;
use std::ptr::NonNull;
use windows::core::Interface;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::DirectWrite::{IDWriteFontFace, DWRITE_GLYPH_OFFSET};
use windows_sys::Win32::Graphics::Gdi::{
    GdiFlush, GetCurrentObject, GetObjectW, DIBSECTION, OBJ_BITMAP,
};

const SLOTS: usize = 512;
const MAX_GLYPHS: usize = 256;
const PIXEL_BUDGET: usize = 2 * 1024 * 1024 / size_of::<u32>();
const MAX_AREA: usize = 64 * 1024;

pub(super) struct Cache {
    surface: Surface,
    entries: Box<[Option<Box<Entry>>]>,
    pixels: usize,
    evict: usize,
    #[cfg(test)]
    pub(super) hits: usize,
}

/// The only surface we inspect is the target's own 32-bit top-down DIB.
/// No HBITMAP or storage ever escapes this target. Size changes always
/// replace the target, never resize or reselect its bitmap in place.
struct Surface {
    _owner: IDWriteBitmapRenderTarget,
    bits: NonNull<u32>,
    width: i32,
    height: i32,
}

impl Surface {
    fn new(target: &IDWriteBitmapRenderTarget, width: i32, height: i32) -> Option<Self> {
        let mut section = DIBSECTION::default();
        let size = size_of::<DIBSECTION>() as i32;
        // SAFETY: both objects are owned by the live render target. The
        // output buffer is the requested size and is only read on success.
        unsafe {
            let dc = target.GetMemoryDC().0;
            let bitmap = GetCurrentObject(dc, OBJ_BITMAP as u32);
            if bitmap.is_null()
                || GetObjectW(bitmap, size, std::ptr::from_mut(&mut section).cast()) != size
            {
                return None;
            }
        }
        let bm = section.dsBm;
        let bits = NonNull::new(bm.bmBits.cast::<u32>())?;
        if width <= 0
            || height <= 0
            || !bits.as_ptr().is_aligned()
            || bm.bmWidth != width
            || bm.bmHeight != height
            || bm.bmBitsPixel != 32
            || bm.bmPlanes != 1
            || bm.bmWidthBytes != width.checked_mul(4)?
            || (height as usize).checked_mul(bm.bmWidthBytes as usize)? > isize::MAX as usize
        {
            return None;
        }
        Some(Self {
            _owner: target.clone(),
            bits,
            width,
            height,
        })
    }

    fn area(&self, bounds: RECT) -> Option<usize> {
        if bounds.left < 0
            || bounds.right > self.width
            || bounds.top < 0
            || bounds.bottom > self.height
            || bounds.left >= bounds.right
            || bounds.top >= bounds.bottom
        {
            return None;
        }
        let count = (bounds.right - bounds.left) as usize * (bounds.bottom - bounds.top) as usize;
        (count <= MAX_AREA).then_some(count)
    }

    /// End all pending GDI work on the owning GUI thread before CPU
    /// access. Keep the borrow inside the callback and release it before
    /// the next GDI or DirectWrite call.
    fn region(&mut self, bounds: RECT) -> Option<Region<'_>> {
        let area = self.area(bounds)?;
        // SAFETY: the rectangle lies inside this densely packed bitmap.
        // The exclusive borrow of the surface covers the full row span.
        // There are no other accesses to this target during the borrow.
        unsafe {
            if GdiFlush() == 0 {
                return None;
            }
            let stride = self.width as usize;
            let start = bounds.top as usize * stride;
            let end = bounds.bottom as usize * stride;
            let lines = std::slice::from_raw_parts_mut(self.bits.as_ptr().add(start), end - start);
            Some(Region {
                lines,
                stride,
                range: bounds.left as usize..bounds.right as usize,
                area,
            })
        }
    }

    fn capture(&mut self, bounds: RECT, data: &mut Vec<u32>) -> bool {
        let Some(region) = self.region(bounds) else {
            return false;
        };
        for row in region.rows() {
            data.extend_from_slice(row);
        }
        true
    }
}

struct Region<'a> {
    lines: &'a mut [u32],
    stride: usize,
    range: std::ops::Range<usize>,
    area: usize,
}

impl Region<'_> {
    fn rows(&self) -> impl Iterator<Item = &[u32]> {
        self.lines
            .chunks_exact(self.stride)
            .map(|r| &r[self.range.clone()])
    }

    fn reuse(&mut self, data: &[u32]) -> bool {
        let Some(n) = data.len().checked_sub(self.area) else {
            return false;
        };
        let (before, after) = data.split_at(n);
        let width = self.range.len();
        // Match every background pixel before overwriting any of them.
        let valid = if n == width {
            self.rows().all(|row| row == before)
        } else {
            n == self.area && self.rows().eq(before.chunks_exact(width))
        };
        if !valid {
            return false;
        }
        for (row, patch) in self
            .lines
            .chunks_exact_mut(self.stride)
            .zip(after.chunks_exact(width))
        {
            row[self.range.clone()].copy_from_slice(patch);
        }
        true
    }

    fn record_background(&self, data: &mut Vec<u32>) {
        // Plain backgrounds and vertical selection edges repeat the same
        // scan line. Keep it once. Preserve the full background otherwise.
        let first = &self.lines[self.range.clone()];
        data.clear();
        if self.rows().skip(1).all(|row| row == first) {
            data.reserve_exact(self.area + first.len());
            data.extend_from_slice(first);
        } else {
            data.reserve_exact(self.area * 2);
            for row in self.rows() {
                data.extend_from_slice(row);
            }
        }
    }
}

struct Glyphs<'a> {
    face: &'a IDWriteFontFace,
    indices: &'a [u16],
    advances: &'a [f32],
    offsets: &'a [DWRITE_GLYPH_OFFSET],
    key: Key,
    y: i32,
}

#[derive(Clone, Copy, PartialEq)]
struct Key {
    x: f32,
    subpixel_y: f32,
    em: f32,
    sideways: BOOL,
    bidi: u32,
    mode: DWRITE_MEASURING_MODE,
    color: COLORREF,
}

impl<'a> Glyphs<'a> {
    /// The glyph arrays must remain live for this renderer callback.
    unsafe fn new(
        run: &'a DWRITE_GLYPH_RUN,
        x: f32,
        y: f32,
        mode: DWRITE_MEASURING_MODE,
        color: COLORREF,
    ) -> Option<Self> {
        let n = run.glyphCount as usize;
        if !(1..=MAX_GLYPHS).contains(&n)
            || run.glyphIndices.is_null()
            || run.glyphAdvances.is_null()
            || !x.is_finite()
            || !y.is_finite()
            || y.abs() > 1_000_000.
        {
            return None;
        }
        let offsets = if run.glyphOffsets.is_null() {
            &[][..]
        } else {
            // SAFETY: each supplied array contains glyphCount entries.
            unsafe { std::slice::from_raw_parts(run.glyphOffsets, n) }
        };
        Some(Self {
            face: run.fontFace.as_ref()?,
            // SAFETY: the callback supplies both non-null arrays for n glyphs.
            indices: unsafe { std::slice::from_raw_parts(run.glyphIndices, n) },
            advances: unsafe { std::slice::from_raw_parts(run.glyphAdvances, n) },
            offsets,
            key: Key {
                x,
                subpixel_y: y.fract(),
                em: run.fontEmSize,
                sideways: run.isSideways,
                bidi: run.bidiLevel,
                mode,
                color,
            },
            y: y as i32,
        })
    }

    fn slot(&self) -> usize {
        // Only a lookup hint. A collision replaces the slot after a real draw.
        let mut h = self.key.x.to_bits() ^ self.key.color.0;
        for &i in self.indices {
            h = h.rotate_left(5) ^ u32::from(i);
        }
        (h.wrapping_mul(0x9e3779b9) >> (32 - SLOTS.ilog2())) as usize
    }
}

struct Entry {
    face: IDWriteFontFace,
    key: Key,
    indices: Box<[u16]>,
    advances: Box<[f32]>,
    offsets: Box<[DWRITE_GLYPH_OFFSET]>,
    bounds: RECT,
    y: i32,
    patch: Vec<u32>,
}

impl Entry {
    fn matches(&self, glyphs: &Glyphs<'_>) -> bool {
        self.key == glyphs.key
            && self.face.as_raw() == glyphs.face.as_raw()
            && *self.indices == *glyphs.indices
            && *self.advances == *glyphs.advances
            && *self.offsets == *glyphs.offsets
    }

    fn translated(&self, y: i32) -> Option<RECT> {
        let delta = y - self.y;
        Some(RECT {
            top: self.bounds.top.checked_add(delta)?,
            bottom: self.bounds.bottom.checked_add(delta)?,
            ..self.bounds
        })
    }
}

impl Cache {
    pub(super) fn new(
        target: &IDWriteBitmapRenderTarget,
        width: i32,
        height: i32,
    ) -> Option<Rc<RefCell<Self>>> {
        Some(Rc::new(RefCell::new(Self {
            surface: Surface::new(target, width, height)?,
            entries: (0..SLOTS).map(|_| None).collect(),
            pixels: 0,
            evict: 0,
            #[cfg(test)]
            hits: 0,
        })))
    }

    fn store(&mut self, slot: usize, entry: Box<Entry>) {
        let cost = entry.patch.capacity();
        if cost > PIXEL_BUDGET {
            return;
        }
        while self.pixels + cost > PIXEL_BUDGET {
            if let Some(old) = &mut self.entries[self.evict] {
                self.pixels -= old.patch.capacity();
                old.patch = Vec::new();
            }
            self.evict = (self.evict + 1) % SLOTS;
        }
        self.pixels += cost;
        self.entries[slot] = Some(entry);
    }

    /// The glyph run and arrays must be valid for this callback. The caller
    /// supplies the real DrawGlyphRun for a miss, optionally requesting its
    /// pixel bounds. DirectWrite may return ink outside the target.
    pub(super) unsafe fn draw(
        &mut self,
        run: &DWRITE_GLYPH_RUN,
        x: f32,
        y: f32,
        mode: DWRITE_MEASURING_MODE,
        color: COLORREF,
        draw: impl FnOnce(Option<*mut RECT>) -> windows::core::Result<()>,
    ) -> windows::core::Result<()> {
        let Some(glyphs) = (unsafe { Glyphs::new(run, x, y, mode, color) }) else {
            return draw(None);
        };
        let slot = glyphs.slot();
        let mut bounds = RECT::default();
        if let Some(mut entry) = self.entries[slot].take() {
            self.pixels -= entry.patch.capacity();
            if entry.matches(&glyphs) {
                if let Some(rect) = entry.translated(glyphs.y) {
                    if let Some(mut region) = self.surface.region(rect) {
                        if region.reuse(&entry.patch) {
                            #[cfg(test)]
                            {
                                self.hits += 1;
                            }
                            self.store(slot, entry);
                            return Ok(());
                        }
                        region.record_background(&mut entry.patch);
                        draw(Some(&mut bounds))?;
                        if bounds != rect || !self.surface.capture(rect, &mut entry.patch) {
                            entry.patch.clear();
                        }
                        self.store(slot, entry);
                        return Ok(());
                    }
                }
                // Wait for an unclipped placement of the same run.
                self.store(slot, entry);
                return draw(None);
            }
        }
        draw(Some(&mut bounds))?;
        if self.surface.area(bounds).is_some() {
            self.store(
                slot,
                Box::new(Entry {
                    face: glyphs.face.clone(),
                    key: glyphs.key,
                    indices: glyphs.indices.into(),
                    advances: glyphs.advances.into(),
                    offsets: glyphs.offsets.into(),
                    bounds,
                    y: glyphs.y,
                    patch: Vec::new(),
                }),
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
