//! MIT-SHM framebuffer capture and in-memory image encoding.
//!
//! `ShmGetImage` writes the root window straight into the shared-memory segment
//! attached by [`X11Handle`], so a full-HD frame is available without spawning
//! `import`/`scrot` and without copying pixels over the X socket.

use x11rb::protocol::shm::ConnectionExt as _;
use x11rb::protocol::xproto::ImageFormat;

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType as PngCompression, FilterType as PngFilter, PngEncoder};
use image::{ImageEncoder, RgbaImage};

use crate::config::{CaptureFormat, Resolution};
use crate::error::{Error, Result};
use crate::x11::conn::{PixelLayout, X11Handle};

/// One captured frame, normalised to RGBA.
#[derive(Debug, Clone)]
pub struct CapturedFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Lowercase hex-encoded BLAKE3 of `rgba`, used for frame-diffing.
    pub hash: String,
}

/// Capture the whole root window.
pub fn capture(handle: &X11Handle) -> Result<CapturedFrame> {
    let conn = handle.connection();
    let width = handle.width;
    let height = handle.height;

    let reply = conn
        .shm_get_image(
            handle.root,
            0,
            0,
            width,
            height,
            !0u32,
            ImageFormat::Z_PIXMAP.into(),
            handle.shm_segment(),
            0,
        )?
        .reply()?;

    let size = (reply.size as usize).min(handle.shm_size());
    let raw = unsafe { std::slice::from_raw_parts(handle.shm_ptr(), size) };
    let rgba = convert_to_rgba(raw, width as u32, height as u32, handle.pixel_layout())?;
    let hash = blake3::hash(&rgba).to_hex().to_string();

    Ok(CapturedFrame {
        width: width as u32,
        height: height as u32,
        rgba,
        hash,
    })
}

/// Encode a frame as JPEG or PNG, optionally downscaling it first.
pub fn encode(
    frame: &CapturedFrame,
    format: CaptureFormat,
    quality: u8,
    scale: f32,
) -> Result<(Vec<u8>, &'static str)> {
    let scale = if scale <= 0.0 { 1.0 } else { scale };

    let (width, height, rgba) = if (scale - 1.0).abs() > f32::EPSILON {
        let new_width = ((frame.width as f32 * scale).round() as u32).max(1);
        let new_height = ((frame.height as f32 * scale).round() as u32).max(1);
        let image = RgbaImage::from_raw(frame.width, frame.height, frame.rgba.clone())
            .ok_or_else(|| Error::internal("captured frame has an invalid RGBA buffer"))?;
        let resized = image::imageops::resize(
            &image,
            new_width,
            new_height,
            image::imageops::FilterType::Triangle,
        );
        (new_width, new_height, resized.into_raw())
    } else {
        (frame.width, frame.height, frame.rgba.clone())
    };

    let image = RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| Error::internal("rescaled frame has an invalid RGBA buffer"))?;

    let mut out = Vec::with_capacity(width as usize * height as usize / 2);
    match format {
        CaptureFormat::Jpeg => {
            let mut encoder = JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100));
            encoder.write_image(
                image.as_raw(),
                width,
                height,
                image::ExtendedColorType::Rgba8,
            )?;
        }
        CaptureFormat::Png => {
            let encoder = PngEncoder::new_with_quality(
                &mut out,
                PngCompression::Fast,
                PngFilter::Adaptive,
            );
            encoder.write_image(
                image.as_raw(),
                width,
                height,
                image::ExtendedColorType::Rgba8,
            )?;
        }
    }

    Ok((out, format.mime_type()))
}

/// Convert a raw ZPixmap buffer to RGBA8 using the root visual's masks.
pub fn convert_to_rgba(
    raw: &[u8],
    width: u32,
    height: u32,
    layout: PixelLayout,
) -> Result<Vec<u8>> {
    let bytes_per_pixel = (layout.bits_per_pixel as usize).div_ceil(8);
    if bytes_per_pixel == 0 || bytes_per_pixel > 4 {
        return Err(Error::internal(format!(
            "unsupported bits_per_pixel: {}",
            layout.bits_per_pixel
        )));
    }

    let expected = width as usize * height as usize * bytes_per_pixel;
    if raw.len() < expected {
        return Err(Error::internal(format!(
            "short framebuffer read: got {} bytes, expected {expected}",
            raw.len()
        )));
    }

    let mut out = Vec::with_capacity(width as usize * height as usize * 4);
    for pixel in raw[..expected].chunks_exact(bytes_per_pixel) {
        let value: u32 = match bytes_per_pixel {
            4 => u32::from_le_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]),
            2 => u16::from_le_bytes([pixel[0], pixel[1]]) as u32,
            1 => pixel[0] as u32,
            _ => {
                return Err(Error::internal(format!(
                    "unsupported bytes_per_pixel: {bytes_per_pixel}"
                )))
            }
        };

        let r = scale_channel((value & layout.red_mask) >> layout.red_shift, layout.red_mask);
        let g = scale_channel(
            (value & layout.green_mask) >> layout.green_shift,
            layout.green_mask,
        );
        let b = scale_channel(
            (value & layout.blue_mask) >> layout.blue_shift,
            layout.blue_mask,
        );
        out.extend_from_slice(&[r, g, b, 0xff]);
    }

    Ok(out)
}

fn scale_channel(value: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }
    let bits = mask.count_ones();
    if bits == 0 {
        return 0;
    }
    if bits >= 32 {
        return (value >> (bits - 8).min(24)) as u8;
    }
    let max = (1u32 << bits) - 1;
    if max == 0 {
        return 0;
    }
    ((u64::from(value.min(max)) * 255) / u64::from(max)) as u8
}

/// Resolve a requested resolution against the configured maximum.
pub fn clamp_resolution(requested: Option<Resolution>, max: Resolution) -> Resolution {
    match requested {
        Some(res) if res.width > 0 && res.height > 0 => Resolution {
            width: res.width.min(max.width),
            height: res.height.min(max.height),
            depth: if matches!(res.depth, 15 | 16 | 24 | 32) {
                res.depth
            } else {
                max.depth
            },
        },
        _ => max,
    }
}

/// Convert X11 `ZPixmap` data at 24/32-bit depth into RGBA (helper re-export).
pub fn zpixmap_to_rgba(raw: &[u8], width: u32, height: u32) -> Result<Vec<u8>> {
    let layout = PixelLayout {
        bits_per_pixel: 32,
        red_mask: 0x00ff_0000,
        green_mask: 0x0000_ff00,
        blue_mask: 0x0000_00ff,
        red_shift: 16,
        green_shift: 8,
        blue_shift: 0,
    };
    convert_to_rgba(raw, width, height, layout)
}
