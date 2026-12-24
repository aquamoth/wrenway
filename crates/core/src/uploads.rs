//! An image of one's own as a device's or an access group's icon (#225): what an upload is made into
//! before it is kept. Pure: bytes in, a PNG out. A floor plan is decoded here too
//! ([`crate::floor_plans`]).
//!
//! The core never keeps or serves what was uploaded. It decodes it (a PNG, a JPEG or a WebP, told by
//! its bytes, never by what the client says it is) and keeps a PNG it encoded itself from the pixels
//! alone: turned upright as its Exif says, cropped square about its middle, and made [`SIDE`] pixels
//! a side when it is larger (never larger when it is smaller). Nothing else the upload carried
//! (metadata, a location, text, a colour profile, a script) reaches the PNG kept, which holds only
//! its header, its pixels and its end. It is named by the SHA-256 of that PNG ([`hash_of`]), which
//! a spec names as `upload:<hash>` (`state/icons.rs`).
//!
//! **A decompression bomb** (a small file that decodes into a huge image) is refused before it is
//! decoded: only its header is read first, and one of more than [`MOST_PIXELS`] is refused as it is.
//! The decoder is then held to a memory limit of its own as well.

use std::io::Cursor;

use image::{DynamicImage, ImageDecoder, ImageError, ImageFormat, ImageReader, Limits, imageops::FilterType};

/// The most bytes an upload may have: 1 MB.
pub const MOST_BYTES: usize = 1024 * 1024;

/// The most pixels an upload may have: 16 megapixels (4096 × 4096, or a phone's 12-megapixel photo).
pub const MOST_PIXELS: u64 = 16 * 1024 * 1024;

/// The side of the PNG kept, at most.
pub const SIDE: u32 = 256;

/// The most memory a decoder may take: an image of [`MOST_PIXELS`] at four bytes a pixel, and room
/// for its work.
const MOST_MEMORY: u64 = 4 * MOST_PIXELS + 32 * 1024 * 1024;

/// What an upload was made into: the PNG kept, and its name.
#[derive(Clone, PartialEq, Eq)]
pub struct Kept {
    /// The SHA-256 of `png`, in lowercase hex.
    pub hash: String,
    pub png: Vec<u8>,
}

impl std::fmt::Debug for Kept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Kept")
            .field("hash", &self.hash)
            .field("png", &format_args!("{} bytes", self.png.len()))
            .finish()
    }
}

/// Why an upload isn't kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    #[error("it is too large")]
    TooLarge,
    #[error("it is no PNG, JPEG or WebP image")]
    NotAnImage,
    #[error("it doesn't decode")]
    Unreadable,
    #[error("it has more than 16 megapixels")]
    TooManyPixels,
}

/// The PNG kept for the upload `bytes`, or why it can't be kept.
pub fn keep(bytes: &[u8]) -> Result<Kept, Refused> {
    let (_, picture) = decoded(bytes, MOST_BYTES)?;
    let side = SIDE.min(picture.width()).min(picture.height());
    let square = picture.resize_to_fill(side, side, FilterType::Lanczos3).into_rgba8();
    let png = encoded(&square);
    Ok(Kept { hash: hash_of(&png), png })
}

/// The picture in the upload `bytes`, of at most `most` bytes, upright, and what it came as: a PNG, a JPEG
/// or a WebP. Or why it isn't taken.
pub(crate) fn decoded(bytes: &[u8], most: usize) -> Result<(ImageFormat, DynamicImage), Refused> {
    if bytes.len() > most {
        return Err(Refused::TooLarge);
    }
    let format = match image::guess_format(bytes) {
        Ok(format @ (ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP)) => format,
        _ => return Err(Refused::NotAnImage),
    };
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    // The header alone is read here; the limits come once its size is known to be within them.
    reader.no_limits();
    let mut decoder = reader.into_decoder().map_err(refused)?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 {
        return Err(Refused::Unreadable);
    }
    if u64::from(width) * u64::from(height) > MOST_PIXELS {
        return Err(Refused::TooManyPixels);
    }
    let mut limits = Limits::default();
    limits.max_alloc = Some(MOST_MEMORY);
    decoder.set_limits(limits).map_err(refused)?;
    // A photo stands as its camera held it; an orientation that can't be read leaves it as stored.
    let orientation = decoder.orientation().ok();
    let mut picture = DynamicImage::from_decoder(decoder).map_err(refused)?;
    if let Some(orientation) = orientation {
        picture.apply_orientation(orientation);
    }
    Ok((format, picture))
}

/// Why a decoder said no: the limits, or anything else, which is a file that doesn't decode.
fn refused(error: ImageError) -> Refused {
    match error {
        ImageError::Limits(_) => Refused::TooManyPixels,
        _ => Refused::Unreadable,
    }
}

/// `picture` as a PNG of its pixels alone: no metadata, no colour profile.
fn encoded(picture: &image::RgbaImage) -> Vec<u8> {
    use image::{
        ImageEncoder,
        codecs::png::{CompressionType, FilterType, PngEncoder},
    };
    let mut png = Vec::new();
    PngEncoder::new_with_quality(&mut png, CompressionType::Best, FilterType::Adaptive)
        .write_image(picture.as_raw(), picture.width(), picture.height(), image::ExtendedColorType::Rgba8)
        .expect("an image in memory encodes");
    png
}

/// The name of `png`: its SHA-256, in lowercase hex.
pub fn hash_of(png: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, png).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether `text` is a hash as an image is named by: 64 lowercase hex digits.
pub fn is_hash(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Whether `png`, as a configuration file holds it, is an image the core keeps under `hash`: a PNG of
/// that hash, square and at most [`SIDE`] pixels a side. A restore keeps only those, so that a file
/// written by hand serves nothing else.
pub fn is_kept_as(png: &[u8], hash: &str) -> bool {
    if hash_of(png) != hash || image::guess_format(png).ok() != Some(ImageFormat::Png) {
        return false;
    }
    let mut reader = ImageReader::with_format(Cursor::new(png), ImageFormat::Png);
    reader.no_limits();
    let Ok(decoder) = reader.into_decoder() else { return false };
    let (width, height) = decoder.dimensions();
    width == height && (1..=SIDE).contains(&width) && DynamicImage::from_decoder(decoder).is_ok()
}

#[cfg(test)]
mod tests {
    use image::{Rgba, RgbaImage};

    use super::*;

    fn image(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
        let picture = RgbaImage::from_fn(width, height, |x, y| Rgba([x as u8, y as u8, 0, 255]));
        let mut bytes = Cursor::new(Vec::new());
        match format {
            ImageFormat::Jpeg => DynamicImage::ImageRgba8(picture).to_rgb8().write_to(&mut bytes, format),
            _ => picture.write_to(&mut bytes, format),
        }
        .unwrap();
        bytes.into_inner()
    }

    /// A GIF of one pixel: an image, but not of a kind the router takes.
    const GIF: &[u8] =
        b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff!\xf9\x04\x01\0\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";

    fn side_of(kept: &Kept) -> (u32, u32) {
        let picture = image::load_from_memory_with_format(&kept.png, ImageFormat::Png).unwrap();
        (picture.width(), picture.height())
    }

    #[test]
    fn a_png_a_jpeg_and_a_webp_are_kept_as_a_square_png_of_at_most_256_pixels() {
        for (format, (width, height), side) in [
            (ImageFormat::Png, (600, 400), 256),
            (ImageFormat::Jpeg, (300, 1000), 256),
            (ImageFormat::WebP, (64, 48), 48),
            (ImageFormat::Png, (1, 1), 1),
        ] {
            let kept = keep(&image(width, height, format)).unwrap();
            assert_eq!(side_of(&kept), (side, side), "{format:?} {width}x{height}");
            assert_eq!(kept.hash, hash_of(&kept.png));
            assert!(is_hash(&kept.hash));
            assert!(is_kept_as(&kept.png, &kept.hash));
        }
    }

    #[test]
    fn the_same_upload_is_kept_as_the_same_png() {
        let upload = image(300, 200, ImageFormat::Jpeg);
        assert_eq!(keep(&upload).unwrap(), keep(&upload).unwrap());
    }

    #[test]
    fn a_photo_stands_as_its_exif_says_it_was_held() {
        // An image whose Exif says to turn it a quarter clockwise: it is kept turned, so its left
        // column (red) becomes its top row.
        let mut picture = RgbaImage::from_pixel(20, 20, Rgba([0, 0, 255, 255]));
        for y in 0..20 {
            for x in 0..4 {
                picture.put_pixel(x, y, Rgba([255, 0, 0, 255]));
            }
        }
        let mut png = Vec::new();
        let mut encoder = image::codecs::png::PngEncoder::new(&mut png);
        // Exif, big-endian, one entry: Orientation (0x0112) is 6, turned 90° clockwise.
        let exif = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0".to_vec();
        image::ImageEncoder::set_exif_metadata(&mut encoder, exif).unwrap();
        image::ImageEncoder::write_image(encoder, picture.as_raw(), 20, 20, image::ExtendedColorType::Rgba8).unwrap();

        let kept = keep(&png).unwrap();

        let upright = image::load_from_memory(&kept.png).unwrap().into_rgba8();
        assert_eq!(upright.dimensions(), (20, 20));
        assert_eq!(upright.get_pixel(10, 0), &Rgba([255, 0, 0, 255]), "the left column is the top row");
        assert_eq!(upright.get_pixel(10, 19), &Rgba([0, 0, 255, 255]));
    }

    #[test]
    fn what_is_too_large_no_image_cut_short_or_too_many_pixels_is_refused() {
        let whole = image(100, 100, ImageFormat::Png);
        assert_eq!(keep(&vec![0; MOST_BYTES + 1]), Err(Refused::TooLarge));
        assert_eq!(keep(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"), Err(Refused::NotAnImage));
        assert_eq!(keep(GIF), Err(Refused::NotAnImage));
        assert_eq!(keep(b""), Err(Refused::NotAnImage));
        assert_eq!(keep(&whole[..whole.len() - 20]), Err(Refused::Unreadable));
        assert_eq!(keep(&whole[..8]), Err(Refused::Unreadable));
        let jpeg = image(100, 100, ImageFormat::Jpeg);
        assert_eq!(keep(&jpeg[..40]), Err(Refused::Unreadable));
    }

    #[test]
    fn a_png_with_another_hash_or_shape_is_not_one_the_core_keeps() {
        let kept = keep(&image(30, 30, ImageFormat::Png)).unwrap();
        assert!(!is_kept_as(&kept.png, &"0".repeat(64)));
        let wide = image(30, 20, ImageFormat::Png);
        assert!(!is_kept_as(&wide, &hash_of(&wide)));
        let large = image(300, 300, ImageFormat::Png);
        assert!(!is_kept_as(&large, &hash_of(&large)));
        let jpeg = image(30, 30, ImageFormat::Jpeg);
        assert!(!is_kept_as(&jpeg, &hash_of(&jpeg)));
    }
}
