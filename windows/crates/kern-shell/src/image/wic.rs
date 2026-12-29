//! Windows Imaging Component. Select a Windows codec from the file
//! signature and give it only the bytes already admitted by the local
//! image store. No filename, URL or extension is passed to a decoder.
use super::{DecodedImage, ImageError, Target};
use std::path::Path;
use windows::core::{w, Interface, GUID};
use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICBmpDecoder, CLSID_WICGifDecoder, CLSID_WICImagingFactory, CLSID_WICJpegDecoder,
    CLSID_WICTiffDecoder, GUID_WICPixelFormat32bppRGBA, IWICBitmapDecoder, IWICBitmapFrameDecode,
    IWICBitmapSource, IWICImagingFactory, WICBitmapInterpolationModeFant,
    WICBitmapTransformFlipHorizontal, WICBitmapTransformFlipVertical, WICBitmapTransformOptions,
    WICBitmapTransformRotate180, WICBitmapTransformRotate270, WICBitmapTransformRotate90,
    WICConvertBitmapSource, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::{
    PropVariantClear, PropVariantToUInt16, PROPVARIANT,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};

fn codec(bytes: &[u8]) -> Result<GUID, ImageError> {
    Ok(match bytes {
        [0xff, 0xd8, 0xff, ..] => CLSID_WICJpegDecoder,
        [b'B', b'M', ..] => CLSID_WICBmpDecoder,
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => CLSID_WICGifDecoder,
        [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => CLSID_WICTiffDecoder,
        _ => return Err(ImageError::UnsupportedFormat),
    })
}

fn invalid(e: windows::core::Error) -> ImageError {
    ImageError::Decode(e.to_string())
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: local to decode. All WIC handles have been released and
        // exactly one successful initialization is balanced here.
        unsafe { CoUninitialize() }
    }
}

/// WIC keeps camera orientation in metadata. Missing and malformed tags
/// are common, so the ordinary top-left orientation is the default.
fn orientation(frame: &IWICBitmapFrameDecode, codec: GUID) -> Option<WICBitmapTransformOptions> {
    let query = if codec == CLSID_WICJpegDecoder {
        w!("/app1/ifd/{ushort=274}")
    } else if codec == CLSID_WICTiffDecoder {
        w!("/ifd/{ushort=274}")
    } else {
        return None;
    };
    // SAFETY: the query string is static. Release the initialized variant
    // after reading it regardless of its type or the conversion result.
    let value = unsafe {
        let reader = frame.GetMetadataQueryReader().ok()?;
        let mut data = PROPVARIANT::default();
        let orientation = reader
            .GetMetadataByName(query, &mut data)
            .and_then(|()| PropVariantToUInt16(&data));
        let _ = PropVariantClear(&mut data);
        orientation.ok()?
    };
    match value {
        2 => Some(WICBitmapTransformFlipHorizontal),
        3 => Some(WICBitmapTransformRotate180),
        4 => Some(WICBitmapTransformFlipVertical),
        5 => Some(WICBitmapTransformOptions(
            WICBitmapTransformRotate90.0 | WICBitmapTransformFlipHorizontal.0,
        )),
        6 => Some(WICBitmapTransformRotate90),
        7 => Some(WICBitmapTransformOptions(
            WICBitmapTransformRotate270.0 | WICBitmapTransformFlipHorizontal.0,
        )),
        8 => Some(WICBitmapTransformRotate270),
        _ => None,
    }
}

pub(super) fn decode(
    path: &Path,
    bytes: &[u8],
    target: Target,
) -> Result<DecodedImage, ImageError> {
    let id = codec(bytes)?;
    if bytes.len() as u64 > super::MAX_IMAGE_FILE_BYTES {
        return Err(ImageError::TooLarge);
    }
    // SAFETY: the calling thread already owns its apartment in the host.
    // Standalone callers also get a balanced initialization. The stream
    // borrows bytes for at most this call. The codec sees a fixed slice and
    // writes only to the checked, tightly packed destination below.
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _apartment = if init == RPC_E_CHANGED_MODE {
            None
        } else {
            init.ok().map_err(invalid)?;
            Some(Apartment)
        };
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(invalid)?;
        let stream = factory.CreateStream().map_err(invalid)?;
        stream.InitializeFromMemory(bytes).map_err(invalid)?;
        let decoder: IWICBitmapDecoder =
            CoCreateInstance(&id, None, CLSCTX_INPROC_SERVER).map_err(invalid)?;
        decoder
            .Initialize(&stream, WICDecodeMetadataCacheOnDemand)
            .map_err(invalid)?;
        let frame = decoder.GetFrame(0).map_err(invalid)?;
        let (mut width, mut height) = (0, 0);
        frame.GetSize(&mut width, &mut height).map_err(invalid)?;
        if width == 0 || height == 0 {
            return Err(ImageError::Decode("empty image".into()));
        }
        target.validate(width, height, bytes.len())?;
        let mut source: IWICBitmapSource = frame.cast().map_err(invalid)?;
        let rotation = orientation(&frame, id);
        let turn = rotation.is_some_and(|r| r.0 & WICBitmapTransformRotate90.0 != 0);
        let (w, h) = target.size(width, height, turn);
        if (width, height) != (w, h) {
            let scaled = factory.CreateBitmapScaler().map_err(invalid)?;
            scaled
                .Initialize(&source, w, h, WICBitmapInterpolationModeFant)
                .map_err(invalid)?;
            source = scaled.cast().map_err(invalid)?;
        }
        if let Some(rotation) = rotation {
            let oriented = factory.CreateBitmapFlipRotator().map_err(invalid)?;
            oriented.Initialize(&source, rotation).map_err(invalid)?;
            source = oriented.cast().map_err(invalid)?;
        }
        let converted =
            WICConvertBitmapSource(&GUID_WICPixelFormat32bppRGBA, &source).map_err(invalid)?;
        converted
            .GetSize(&mut width, &mut height)
            .map_err(invalid)?;
        if (width, height) != (w, h) && (width, height) != (h, w) {
            return Err(ImageError::Decode("unexpected frame size".into()));
        }
        let mut rgba = vec![0; (width * height * 4) as usize];
        converted
            .CopyPixels(std::ptr::null(), width * 4, &mut rgba)
            .map_err(invalid)?;
        Ok(DecodedImage {
            path: path.to_owned(),
            width,
            height,
            rgba,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid_bmp(width: u32) -> Vec<u8> {
        let row = (width * 3).next_multiple_of(4);
        let mut bytes = vec![0; 54 + row as usize];
        bytes[..2].copy_from_slice(b"BM");
        for (index, value) in [
            (2, 54 + row),
            (10, 54),
            (14, 40),
            (18, width),
            (22, 1),
            (26, 1 | (24 << 16)),
            (34, row),
        ] {
            bytes[index..index + 4].copy_from_slice(&value.to_le_bytes());
        }
        for pixel in bytes[54..].chunks_exact_mut(3) {
            pixel.copy_from_slice(&[7, 25, 239]);
        }
        bytes
    }

    #[test]
    fn windows_codec_reads_bounded_memory_and_preserves_rgb_order() {
        let p = Path::new("no-such-file.other");
        for width in [2, 4097] {
            let image = decode(p, &solid_bmp(width), Target::Original).unwrap();
            assert_eq!((image.width, image.height), (width.min(4096), 1));
            assert_eq!(image.path, p);
            assert_eq!(&image.rgba[..4], &[239, 25, 7, 255]);
        }
        assert_eq!(
            decode(p, b"<svg/>", Target::Original),
            Err(ImageError::UnsupportedFormat)
        );
        for bytes in [
            b"GIF89a".as_slice(),
            b"BM",
            b"II*\0",
            b"MM\0*",
            b"\xff\xd8\xff",
        ] {
            assert!(matches!(
                decode(p, bytes, Target::Original),
                Err(ImageError::Decode(_))
            ));
        }
    }
}
