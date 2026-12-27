//! Bounded cache of opaque, display-sized BGRX rows for the native DC.
//! The source image remains owned by the image store. A new decode at
//! the same path always has its own identity.
use super::DecodedImage;
use crate::paint::Color;
use std::collections::VecDeque;
use std::rc::{Rc, Weak};

const LIMIT: usize = 32 * 1024 * 1024;
const COUNT: usize = 64;

struct Entry {
    image: Weak<DecodedImage>,
    size: (u32, u32),
    background: Color,
    bits: Rc<Vec<u8>>,
}

#[derive(Default)]
pub(crate) struct RasterCache {
    entries: VecDeque<Entry>,
    stored: usize,
}

impl RasterCache {
    /// The caller clamps the bitmap to the decoded dimensions. Never
    /// allocate an enlarged image just to draw it into a bigger cell.
    pub(crate) fn pixels(
        &mut self,
        image: &Rc<DecodedImage>,
        size: (u32, u32),
        background: Color,
    ) -> Option<Rc<Vec<u8>>> {
        if size.0 == 0
            || size.1 == 0
            || size.0 > image.width
            || size.1 > image.height
            || image.width > super::MAX_IMAGE_DIMENSION
            || image.height > super::MAX_IMAGE_DIMENSION
            || image.rgba.len() != (image.width * image.height * 4) as usize
        {
            return None;
        }
        let source = Rc::downgrade(image);
        if let Some(at) = self
            .entries
            .iter()
            .rposition(|e| e.size == size && e.background == background && e.image.ptr_eq(&source))
        {
            let hit = self.entries.remove(at)?;
            let bits = hit.bits.clone();
            self.entries.push_back(hit);
            return Some(bits);
        }
        // Do not retain dead decodes or a long series of intermediate
        // sizes during a resize. Keep the active size of each photo.
        self.entries.retain(|e| {
            if e.image.strong_count() == 0 || e.image.ptr_eq(&source) {
                self.stored -= e.bits.len();
                false
            } else {
                true
            }
        });
        let count = (size.0 * size.1 * 4) as usize;
        while self.stored + count > LIMIT || self.entries.len() >= COUNT {
            let Some(oldest) = self.entries.pop_front() else {
                break;
            };
            self.stored -= oldest.bits.len();
        }
        let bits = Rc::new(composite(image, size, background));
        if count <= LIMIT {
            self.stored += count;
            self.entries.push_back(Entry {
                image: source,
                size,
                background,
                bits: bits.clone(),
            });
        }
        Some(bits)
    }
}

/// Box filter a straight-alpha source and composite at the same time.
/// Exact integer coverage avoids color fringes at transparent edges and
/// avoids allocating a second full-resolution image while downscaling.
fn composite(image: &DecodedImage, (width, height): (u32, u32), bg: Color) -> Vec<u8> {
    let mut out = Vec::with_capacity((width * height * 4) as usize);
    let (w, h) = (image.width, image.height);
    if width == w && height == h {
        for px in image.rgba.chunks_exact(4) {
            let a = u32::from(px[3]);
            let blend = |channel: u8, base: u8| {
                ((u32::from(channel) * a + u32::from(base) * (255 - a) + 127) / 255) as u8
            };
            out.extend_from_slice(&[
                blend(px[2], bg.b),
                blend(px[1], bg.g),
                blend(px[0], bg.r),
                0,
            ]);
        }
        return out;
    }
    let denom = u64::from(w * h) * 255;
    for dy in 0..height {
        let top = dy * h;
        let bottom = top + h;
        let rows = top / height..bottom.div_ceil(height);
        for dx in 0..width {
            let left = dx * w;
            let right = left + w;
            let cols = left / width..right.div_ceil(width);
            let (mut r, mut g, mut b, mut a) = (0_u64, 0_u64, 0_u64, 0_u64);
            for y in rows.clone() {
                let cy = bottom.min((y + 1) * height) - top.max(y * height);
                for x in cols.clone() {
                    let cx = right.min((x + 1) * width) - left.max(x * width);
                    let i = ((y * w + x) * 4) as usize;
                    let pixel = &image.rgba[i..i + 4];
                    let weight = u64::from(cx * cy) * u64::from(pixel[3]);
                    a += weight;
                    r += u64::from(pixel[0]) * weight;
                    g += u64::from(pixel[1]) * weight;
                    b += u64::from(pixel[2]) * weight;
                }
            }
            let blend = |value: u64, base: u8| {
                ((value + u64::from(base) * (denom - a) + denom / 2) / denom) as u8
            };
            out.extend_from_slice(&[blend(b, bg.b), blend(g, bg.g), blend(r, bg.r), 0]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn strip(rgba: Vec<u8>) -> Rc<DecodedImage> {
        Rc::new(DecodedImage {
            path: "test.png".into(),
            width: (rgba.len() / 4) as u32,
            height: 1,
            rgba,
        })
    }
    #[test]
    fn area_filter_is_fractional_premultiplied_and_has_no_transparent_fringes() {
        let image = strip(vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255]);
        assert_eq!(
            composite(&image, (2, 1), Color::WHITE),
            [0, 85, 170, 0, 170, 85, 0, 0]
        );
        let image = strip(vec![255, 0, 0, 255, 0, 0, 255, 0]);
        assert_eq!(composite(&image, (1, 1), Color::BLACK), [0, 0, 128, 0]);
        assert_eq!(
            composite(&image, (2, 1), Color::WHITE),
            [0, 0, 255, 0, 255, 255, 255, 0]
        );
        let image = DecodedImage {
            width: 1,
            height: 2,
            ..(*image).clone()
        };
        assert_eq!(composite(&image, (1, 1), Color::WHITE), [128, 128, 255, 0]);
    }
    #[test]
    fn cached_pixels_follow_identity_dimensions_palette_and_lifetime() {
        let mut cache = RasterCache::default();
        let src = strip(vec![1, 2, 3, 0, 4, 5, 6, 255]);
        let first = cache.pixels(&src, (2, 1), Color::WHITE).unwrap();
        let second = cache.pixels(&src, (2, 1), Color::WHITE).unwrap();
        assert!(Rc::ptr_eq(&first, &second));
        assert_eq!(cache.stored, 8);
        let third = cache.pixels(&src, (2, 1), Color::BLACK).unwrap();
        assert_ne!(third, first);
        let small = cache.pixels(&src, (1, 1), Color::BLACK).unwrap();
        assert_eq!(cache.stored, 4);
        assert_eq!(cache.entries.len(), 1);
        let other = Rc::new((*src).clone());
        assert!(!Rc::ptr_eq(
            &small,
            &cache.pixels(&other, (1, 1), Color::BLACK).unwrap()
        ));
        drop(other);
        assert!(cache.pixels(&src, (3, 1), Color::BLACK).is_none());
        assert!(cache.pixels(&src, (2, 1), Color::BLACK).is_some());
        assert_eq!(cache.stored, 8);
        assert_eq!(Rc::strong_count(&src), 1);
    }
    #[test]
    fn thumbnail_count_stays_bounded() {
        let thumbnails: Vec<_> = (0..COUNT + 10).map(|_| strip(vec![0; 4])).collect();
        let mut cache = RasterCache::default();
        for image in &thumbnails {
            cache.pixels(image, (1, 1), Color::BLACK).unwrap();
        }
        assert_eq!(cache.entries.len(), COUNT);
        assert_eq!(cache.stored, COUNT * 4);
    }
}
