//! Reads a picture whose bytes come from a program that is not trusted.
//!
//! It is a PNG, JPEG, GIF or WebP by what the bytes are: what is said of them is not looked at. An
//! SVG is not drawn: it is a program for drawing, which takes as long as it likes. How many pixels
//! there are is in the head, and is looked at before any is decoded: a few bytes can stand for
//! thousands of millions. Of one that moves there is the first picture.
//!
//! All of it takes long, and is done away from the window's thread.

use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use base64::{Engine, prelude::BASE64_STANDARD};
use gpui::RenderImage;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

/// How many pixels a side it may have, and in all: the screenshot of a screen of 6016 by 3384
/// has 20 million.
const MAX_SIDE: u32 = 16_384;
const MAX_PIXELS: u64 = 32_000_000;

const BROKEN: &str = "it is broken";

/// Its width and height as it is seen, in pixels, or why it is not shown.
pub(crate) fn size_of(base64: &str) -> Result<[u32; 2], String> {
    guarded(|| Ok(open(&bytes_of(base64)?)?.2))
}

/// The picture, no larger than `most`: only what is drawn is kept.
pub(crate) fn decode(base64: &str, most: [u32; 2]) -> Result<Arc<RenderImage>, String> {
    guarded(|| {
        let bytes = bytes_of(base64)?;
        let (decoder, turned, size) = open(&bytes)?;
        let is_on_its_side = decoder.dimensions() != (size[0], size[1]);
        let most = if is_on_its_side {
            [most[1], most[0]]
        } else {
            most
        };
        let mut pixels = DynamicImage::from_decoder(decoder).map_err(|_| BROKEN)?;
        // Before there is a copy of it in any other way.
        if pixels.width() > most[0] || pixels.height() > most[1] {
            pixels = pixels.thumbnail(most[0], most[1]);
        }
        pixels.apply_orientation(turned);
        let mut pixels = pixels.into_rgba8();
        // GPUI wants blue first.
        pixels.pixels_mut().for_each(|it| it.0.swap(0, 2));
        Ok(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
    })
}

/// A decoder that panics would end the application: on another thread nothing stops that.
fn guarded<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Err(BROKEN.into()))
}

fn bytes_of(base64: &str) -> Result<Vec<u8>, String> {
    BASE64_STANDARD.decode(base64).map_err(|_| BROKEN.into())
}

/// Reads the head: what decodes the rest, how that is to be turned, and its size after that.
fn open(bytes: &[u8]) -> Result<(impl ImageDecoder, Orientation, [u32; 2]), String> {
    #[cfg(test)]
    assert!(bytes != b"panics");
    let format = match image::guess_format(bytes) {
        Ok(ImageFormat::Png) => ImageFormat::Png,
        Ok(ImageFormat::Jpeg) => ImageFormat::Jpeg,
        Ok(ImageFormat::Gif) => ImageFormat::Gif,
        Ok(ImageFormat::WebP) => ImageFormat::WebP,
        _ => return Err("it is not a PNG, JPEG, GIF or WebP".into()),
    };
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    // What the largest needs, with 16 bits for each of four channels, and not the 512 MB of the
    // library: a colour profile, or a frame larger than its GIF, can be thousands of times what
    // it was sent as. The groups of a WebP are not counted: some 1.4 GB for half a second.
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_PIXELS * 8);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|_| BROKEN)?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 {
        return Err(BROKEN.into());
    }
    if width.max(height) > MAX_SIDE || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(format!(
            "it has {width} x {height} pixels, which are too many"
        ));
    }
    let turned = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let size = match turned {
        Orientation::Rotate90
        | Orientation::Rotate270
        | Orientation::Rotate90FlipH
        | Orientation::Rotate270FlipH => [height, width],
        _ => [width, height],
    };
    Ok((decoder, turned, size))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A picture of one colour, in base64.
    pub(crate) fn encoded(size: [u32; 2], format: ImageFormat) -> String {
        let mut bytes = Cursor::new(Vec::new());
        let colour = image::Rgb([255, 128, 0]);
        let pixels = image::RgbImage::from_pixel(size[0], size[1], colour);
        pixels.write_to(&mut bytes, format).unwrap();
        BASE64_STANDARD.encode(bytes.into_inner())
    }

    /// The head of a PNG that says it has this size, and nothing after it.
    pub(crate) fn head_of(size: [u32; 2]) -> String {
        let chunk = |name: &[u8], data: &[u8]| {
            let named = [name, data].concat();
            let sum = named.iter().fold(u32::MAX, |sum, byte| {
                (0..8).fold(sum ^ u32::from(*byte), |sum, _| {
                    (sum >> 1) ^ (0xEDB8_8320 * (sum & 1))
                })
            });
            let length = (data.len() as u32).to_be_bytes();
            [&length[..], &named, &(!sum).to_be_bytes()].concat()
        };
        let [width, height] = size.map(u32::to_be_bytes);
        let head = [&width[..], &height, &[8, 6, 0, 0, 0]].concat();
        let all = [
            b"\x89PNG\r\n\x1a\n".to_vec(),
            chunk(b"IHDR", &head),
            chunk(b"IDAT", &[0x78, 1]),
        ];
        BASE64_STANDARD.encode(all.concat())
    }

    fn pixels_of(image: &RenderImage) -> [i32; 2] {
        [image.size(0).width.0, image.size(0).height.0]
    }

    #[test]
    fn four_kinds_are_read_by_what_their_bytes_are() {
        for format in [
            ImageFormat::Png,
            ImageFormat::Jpeg,
            ImageFormat::Gif,
            ImageFormat::WebP,
        ] {
            let data = encoded([40, 20], format);
            assert_eq!(size_of(&data), Ok([40, 20]), "{format:?}");
            let image = decode(&data, [100, 100]).unwrap();
            assert_eq!(pixels_of(&image), [40, 20], "not made larger");
            // Blue first. A JPEG is not exact.
            let pixel = &image.as_bytes(0).unwrap()[..4];
            for (channel, expected) in pixel.iter().zip([0u8, 128, 255, 255]) {
                assert!(channel.abs_diff(expected) <= 3, "{format:?} {pixel:?}");
            }
        }
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"4\"/>";
        let unknown = Err("it is not a PNG, JPEG, GIF or WebP".to_owned());
        for other in [svg.as_bytes(), b"BM\0\0", b"II*\0", b"hello", b""] {
            assert_eq!(size_of(&BASE64_STANDARD.encode(other)), unknown);
        }
    }

    #[test]
    fn a_few_bytes_do_not_stand_for_a_great_many_pixels() {
        let many = |size: [u32; 2]| {
            let why = size_of(&head_of(size)).unwrap_err();
            let [width, height] = size;
            assert_eq!(
                why,
                format!("it has {width} x {height} pixels, which are too many")
            );
            assert_eq!(decode(&head_of(size), [10, 10]).err(), Some(why));
        };
        many([50_000, 50_000]);
        many([MAX_SIDE + 1, 1]);
        many([1, MAX_SIDE + 1]);
        many([8000, 4001]);
        assert_eq!(size_of(&head_of([8000, 4000])), Ok([8000, 4000]));
    }

    #[test]
    fn a_broken_one_is_said_and_ends_nothing() {
        let broken = Some(BROKEN.to_owned());
        let png = encoded([40, 20], ImageFormat::Png);
        assert_eq!(size_of("not base64").err(), broken);
        assert_eq!(size_of(&png[..24]).err(), broken);
        assert_eq!(decode(&head_of([40, 20]), [10, 10]).err(), broken);
        assert_eq!(size_of(&BASE64_STANDARD.encode("panics")).err(), broken);
        assert_eq!(
            decode(&BASE64_STANDARD.encode("panics"), [1, 1]).err(),
            broken
        );
    }

    #[test]
    fn it_is_as_large_as_there_is_room_for_and_turned_as_it_says() {
        let png = encoded([400, 100], ImageFormat::Png);
        assert_eq!(pixels_of(&decode(&png, [200, 200]).unwrap()), [200, 50]);
        assert_eq!(pixels_of(&decode(&png, [900, 20]).unwrap()), [80, 20]);
        // A photo of a phone that was held upright: its pixels are on their side.
        let jpeg = BASE64_STANDARD.decode(encoded([400, 100], ImageFormat::Jpeg));
        let turned = [
            &b"\xff\xe1\x00\x22Exif\0\0II*\0\x08\0\0\0"[..],
            b"\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0",
        ];
        let turned = turned.concat();
        let jpeg = jpeg.unwrap();
        let jpeg = [&jpeg[..2], &turned[..], &jpeg[2..]].concat();
        let jpeg = BASE64_STANDARD.encode(jpeg);
        assert_eq!(size_of(&jpeg), Ok([100, 400]));
        assert_eq!(pixels_of(&decode(&jpeg, [200, 200]).unwrap()), [50, 200]);
        assert_eq!(pixels_of(&decode(&jpeg, [900, 20]).unwrap()), [5, 20]);
    }
}
