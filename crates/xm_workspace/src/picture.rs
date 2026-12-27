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
use image::codecs::jpeg::JpegEncoder;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

/// Those that are drawn.
const KINDS: [ImageFormat; 4] = [
    ImageFormat::Png,
    ImageFormat::Jpeg,
    ImageFormat::Gif,
    ImageFormat::WebP,
];

/// Those that the user can give: some programs copy a TIFF.
const OF_USER: [ImageFormat; 5] = [
    ImageFormat::Png,
    ImageFormat::Jpeg,
    ImageFormat::Gif,
    ImageFormat::WebP,
    ImageFormat::Tiff,
];

/// How many pixels a side it may have, and in all: the screenshot of a screen of 6016 by 3384
/// has 20 million.
const MAX_SIDE: u32 = 16_384;
const MAX_PIXELS: u64 = 32_000_000;

/// How large one of the user's is sent at most, in pixels a side and in bytes. Larger ones are
/// made smaller by who runs the model, or refused, the more so when there are many in a chat.
pub(crate) const SENT_SIDE: u32 = 2000;
const SENT_BYTES: usize = 3_750_000;

const BROKEN: &str = "it is broken";
const UNKNOWN: &str = "it is not a PNG, JPEG, GIF or WebP";

/// Its width and height as it is seen, in pixels, or why it is not shown.
pub(crate) fn size_of(base64: &str) -> Result<[u32; 2], String> {
    guarded(|| Ok(open(&bytes_of(base64)?, &KINDS)?.2))
}

/// The picture, no larger than `most`: only what is drawn is kept.
pub(crate) fn decode(base64: &str, most: [u32; 2]) -> Result<Arc<RenderImage>, String> {
    guarded(|| {
        let (pixels, _) = pixels_of(&bytes_of(base64)?, &KINDS, most)?;
        let mut pixels = pixels.into_rgba8();
        // GPUI wants blue first.
        pixels.pixels_mut().for_each(|it| it.0.swap(0, 2));
        Ok(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
    })
}

/// One of the user's as it is sent, in base64, and whether it was made smaller. It is always
/// written anew, with what is seen of it and nothing else: a photo says where it was taken, with
/// what and when. A photo is a JPEG again, and so is what is too large as a PNG.
pub(crate) fn to_send(bytes: &[u8]) -> Result<(String, bool), String> {
    guarded(|| {
        let (pixels, size) = pixels_of(bytes, &OF_USER, [SENT_SIDE; 2])?;
        let mut written = Vec::new();
        let is_photo = image::guess_format(bytes).ok() == Some(ImageFormat::Jpeg);
        if !is_photo {
            let eight_bits = match pixels.color().has_alpha() {
                true => {
                    let mut pixels = pixels.to_rgba8();
                    empty_unseen(&mut pixels);
                    DynamicImage::from(pixels)
                }
                false => pixels.to_rgb8().into(),
            };
            let png = eight_bits.write_to(&mut Cursor::new(&mut written), ImageFormat::Png);
            png.map_err(|_| BROKEN)?;
        }
        if is_photo || written.len() > SENT_BYTES {
            written.clear();
            // On white, as it would have been seen in most places.
            let mut pixels = pixels.into_rgba8();
            for pixel in pixels.pixels_mut() {
                let alpha = u32::from(pixel.0[3]);
                let on_white = |it: u8| ((u32::from(it) * alpha + 255 * (255 - alpha)) / 255) as u8;
                pixel.0 = pixel.0.map(on_white);
            }
            let pixels = DynamicImage::from(pixels).into_rgb8();
            let jpeg = JpegEncoder::new_with_quality(&mut written, 85).encode_image(&pixels);
            jpeg.map_err(|_| BROKEN)?;
        }
        if written.len() > SENT_BYTES {
            return Err("it is too large".into());
        }
        let is_smaller = size.iter().any(|it| *it > SENT_SIDE);
        Ok((BASE64_STANDARD.encode(written), is_smaller))
    })
}

/// Decodes it, no larger than `most`, as it is to be seen. With the size it has.
fn pixels_of(
    bytes: &[u8],
    kinds: &[ImageFormat],
    most: [u32; 2],
) -> Result<(DynamicImage, [u32; 2]), String> {
    let (decoder, turned, size) = open(bytes, kinds)?;
    let is_on_its_side = decoder.dimensions() != (size[0], size[1]);
    let most = match is_on_its_side {
        true => [most[1], most[0]],
        false => most,
    };
    let mut pixels = DynamicImage::from_decoder(decoder).map_err(|_| BROKEN)?;
    // Before there is a copy of it in any other way.
    if pixels.width() > most[0] || pixels.height() > most[1] {
        let has_alpha = pixels.color().has_alpha();
        if has_alpha {
            let mut seen = pixels.into_rgba8();
            weigh(&mut seen, false);
            pixels = seen.into();
        }
        pixels = pixels.thumbnail(most[0], most[1]);
        if let Some(seen) = pixels.as_mut_rgba8().filter(|_| has_alpha) {
            weigh(seen, true);
        }
    }
    pixels.apply_orientation(turned);
    Ok((pixels, size))
}

/// Has each colour count for as much as it is seen, or takes that `back`. Without it, what is made
/// of some pixels has the colour of one that was cut out, or is darker for it.
fn weigh(pixels: &mut image::RgbaImage, back: bool) {
    for pixel in pixels.pixels_mut().filter(|it| it.0[3] < 255) {
        let alpha = u32::from(pixel.0[3]);
        for colour in &mut pixel.0[..3] {
            let its = u32::from(*colour);
            let its = match back {
                false => (its * alpha + 127) / 255,
                true => (its * 255).checked_div(alpha).unwrap_or(0).min(255),
            };
            *colour = its as u8;
        }
    }
}

/// Where nothing is seen there can be what was cut out.
fn empty_unseen(pixels: &mut image::RgbaImage) {
    let unseen = pixels.pixels_mut().filter(|it| it.0[3] == 0);
    unseen.for_each(|it| it.0 = [0; 4]);
}

/// Whether a file that starts with this can be one of the user's: the rest need not be read
/// otherwise.
pub(crate) fn may_be_one(start: &[u8]) -> Result<(), String> {
    let format = image::guess_format(start).ok();
    let is_one = format.is_some_and(|it| OF_USER.contains(&it));
    is_one.then_some(()).ok_or(UNKNOWN.into())
}

/// A decoder that panics would end the application: on another thread nothing stops that.
fn guarded<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Err(BROKEN.into()))
}

fn bytes_of(base64: &str) -> Result<Vec<u8>, String> {
    BASE64_STANDARD.decode(base64).map_err(|_| BROKEN.into())
}

/// Reads the head: what decodes the rest, how that is to be turned, and its size after that.
fn open<'a>(
    bytes: &'a [u8],
    kinds: &[ImageFormat],
) -> Result<(impl ImageDecoder + use<'a>, Orientation, [u32; 2]), String> {
    #[cfg(test)]
    assert!(bytes != b"panics");
    let format = image::guess_format(bytes).ok();
    let format = format.filter(|it| kinds.contains(it));
    let format = format.ok_or(UNKNOWN)?;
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

    fn sent(bytes: &[u8]) -> (Vec<u8>, bool) {
        let (data, is_smaller) = to_send(bytes).unwrap();
        (BASE64_STANDARD.decode(data).unwrap(), is_smaller)
    }

    fn has(bytes: &[u8], what: &[u8]) -> bool {
        bytes.windows(what.len()).any(|it| it == what)
    }

    #[test]
    fn what_is_sent_has_nothing_that_is_not_seen() {
        let jpeg = BASE64_STANDARD.decode(encoded([400, 100], ImageFormat::Jpeg));
        let jpeg = jpeg.unwrap();
        // It was held upright, and says so where it says more.
        let more = [
            &b"\xff\xe1\x00\x2cExif\0\0II*\0\x08\0\0\0"[..],
            b"\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0at home..\0",
        ];
        let photo = [&jpeg[..2], &more.concat(), &jpeg[2..]].concat();
        assert!(has(&photo, b"at home"));
        let (written, is_smaller) = sent(&photo);
        assert!(!has(&written, b"Exif") && !has(&written, b"at home"));
        assert_eq!(image::guess_format(&written).unwrap(), ImageFormat::Jpeg);
        let again = BASE64_STANDARD.encode(&written);
        assert_eq!((size_of(&again), is_smaller), (Ok([100, 400]), false));

        // What is after a PNG goes too.
        let png = BASE64_STANDARD.decode(encoded([40, 20], ImageFormat::Png));
        let (written, _) = sent(&[&png.unwrap()[..], b"at home"].concat());
        assert_eq!(image::guess_format(&written).unwrap(), ImageFormat::Png);
        assert!(!has(&written, b"at home"));

        // Nor what is under a pixel that is not seen.
        let cut_out = image::RgbaImage::from_fn(2, 1, |x, _| image::Rgba([7, 8, 9, 255 * x as u8]));
        let mut png = Cursor::new(Vec::new());
        cut_out.write_to(&mut png, ImageFormat::Png).unwrap();
        let (written, _) = sent(png.get_ref());
        let written = image::load_from_memory(&written).unwrap().into_rgba8();
        assert_eq!(written.into_raw(), [0, 0, 0, 0, 7, 8, 9, 255]);
        // Nor in the colour of the pixels beside it when it is made smaller.
        let red = |x| {
            if x % 2 == 0 {
                [255, 0, 0, 0]
            } else {
                [0, 0, 200, 255]
            }
        };
        let cut_out = image::RgbaImage::from_fn(4000, 2, |x, _| image::Rgba(red(x)));
        let mut png = Cursor::new(Vec::new());
        cut_out.write_to(&mut png, ImageFormat::Png).unwrap();
        let (written, is_smaller) = sent(png.get_ref());
        let written = image::load_from_memory(&written).unwrap().into_rgba8();
        assert!(is_smaller && written.pixels().all(|it| it.0[0] == 0 && it.0[3] > 0));
        // Which are as bright as they were.
        let is_blue = |it: &image::Rgba<u8>| it.0[2].abs_diff(200) <= 2;
        assert!(written.pixels().all(is_blue));
    }

    #[test]
    fn what_is_sent_is_not_too_large() {
        let png = |size| {
            BASE64_STANDARD
                .decode(encoded(size, ImageFormat::Png))
                .unwrap()
        };
        let size = |it: &[u8]| size_of(&BASE64_STANDARD.encode(it)).unwrap();
        let (written, is_smaller) = sent(&png([4000, 1000]));
        assert_eq!((size(&written), is_smaller), ([2000, 500], true));
        assert_eq!(image::guess_format(&written).unwrap(), ImageFormat::Png);
        let (written, is_smaller) = sent(&png([2000, 10]));
        assert_eq!((size(&written), is_smaller), ([2000, 10], false));

        // As a PNG it would be some 7 MB. What is not there is white.
        let mut random = 7u32;
        let noise = image::RgbaImage::from_fn(1500, 1500, |x, _| {
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let [_, red, green, blue] = random.to_le_bytes();
            image::Rgba([red, green, blue, if x < 100 { 0 } else { 255 }])
        });
        let mut bytes = Cursor::new(Vec::new());
        noise.write_to(&mut bytes, ImageFormat::Png).unwrap();
        assert!(bytes.get_ref().len() > SENT_BYTES);
        let (written, _) = sent(bytes.get_ref());
        assert!(written.len() <= SENT_BYTES, "{}", written.len());
        let written = image::load_from_memory_with_format(&written, ImageFormat::Jpeg);
        let first = written.unwrap().into_rgb8().get_pixel(0, 0).0;
        assert!(first.iter().all(|it| *it > 250), "{first:?}");
    }

    #[test]
    fn what_the_user_gives_has_the_same_limits_and_can_be_a_tiff() {
        let tiff = BASE64_STANDARD.decode(encoded([40, 20], ImageFormat::Tiff));
        let tiff = tiff.unwrap();
        let (written, _) = sent(&tiff);
        assert_eq!(image::guess_format(&written).unwrap(), ImageFormat::Png);
        assert!(
            size_of(&BASE64_STANDARD.encode(&tiff)).is_err(),
            "of an agent"
        );
        let refused = |bytes: &[u8]| to_send(bytes).unwrap_err();
        let huge = BASE64_STANDARD.decode(head_of([50_000, 50_000])).unwrap();
        assert!(refused(&huge).contains("too many"));
        assert_eq!(refused(b"<svg/>"), "it is not a PNG, JPEG, GIF or WebP");
        assert_eq!(refused(b"panics"), BROKEN);
    }
}
