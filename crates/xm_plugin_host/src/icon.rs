//! The icons of a plugin, read and drawn as it is loaded (decision-40).

use std::{fs, io::Cursor, path::Path};

use image::{DynamicImage, ImageDecoder, codecs::png::PngDecoder};
use resvg::{tiny_skia, usvg};
use xm_plugin_api::Manifest;

use crate::PluginError;

/// The largest an icon's file may be, in bytes.
const MAX_ICON_FILE: u64 = 256 * 1024;

/// How many pixels a side an SVG is drawn at.
const DRAWN_SIZE: u32 = 64;

/// How many pixels a side a PNG may have.
const PNG_SIZES: std::ops::RangeInclusive<u32> = 16..=256;

/// A square picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconImage {
    /// Pixels a side.
    pub size: u32,
    /// Four bytes a pixel (red, green, blue, alpha, the colours not multiplied by the
    /// alpha), by rows from the top left.
    pub rgba: Vec<u8>,
}

/// The icon of a plugin, for each kind of theme. The same one twice if the plugin has only
/// one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginIcon {
    pub light: IconImage,
    pub dark: IconImage,
}

impl PluginIcon {
    /// The icon `manifest` names, for a plugin in `folder`. `None` if it names none.
    pub(crate) fn load(manifest: &Manifest, folder: &Path) -> Result<Option<Self>, PluginError> {
        let Some(icon) = &manifest.icon else {
            return Ok(None);
        };
        Self::read(folder, icon, manifest.icon_dark.as_deref()).map(Some)
    }

    /// The icons `manifest` gives its languages, by the language's id (decision-68).
    pub(crate) fn of_languages(
        manifest: &Manifest,
        folder: &Path,
    ) -> Result<Vec<(String, Self)>, PluginError> {
        let with_icon = manifest
            .languages
            .iter()
            .filter_map(|language| Some((language, language.icon.as_ref()?)));
        let read = with_icon.map(|(language, icon)| {
            let icon = Self::read(folder, icon, language.icon_dark.as_deref())?;
            Ok((language.id.clone(), icon))
        });
        read.collect()
    }

    /// The icons `manifest` gives its agents, by the agent's id (decision-122).
    pub(crate) fn of_agents(
        manifest: &Manifest,
        folder: &Path,
    ) -> Result<Vec<(String, Self)>, PluginError> {
        let with_icon = manifest
            .agents
            .iter()
            .filter_map(|agent| Some((agent, agent.icon.as_ref()?)));
        let read = with_icon.map(|(agent, icon)| {
            let icon = Self::read(folder, icon, agent.icon_dark.as_deref())?;
            Ok((agent.id.clone(), icon))
        });
        read.collect()
    }

    /// The picture in the file `icon` of `folder`, and the one for dark themes in `dark`.
    fn read(folder: &Path, icon: &Path, dark: Option<&Path>) -> Result<Self, PluginError> {
        let read = |file: &Path| {
            let path = folder.join(file);
            read_icon(&path).map_err(|reason| PluginError::Icon { path, reason })
        };
        let light = read(icon)?;
        let dark = match dark {
            Some(dark) => read(dark)?,
            None => light.clone(),
        };
        Ok(Self { light, dark })
    }
}

#[allow(
    clippy::disallowed_methods,
    reason = "the icons of a plugin are in its folder, on this machine"
)]
fn read_icon(path: &Path) -> Result<IconImage, String> {
    let size = fs::metadata(path).map_err(|error| error.to_string())?.len();
    if size > MAX_ICON_FILE {
        let limit = MAX_ICON_FILE / 1024;
        return Err(format!(
            "it is {} KB; the limit is {limit} KB",
            size.div_ceil(1024)
        ));
    }
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    // The manifest only takes these two.
    match path.extension().is_some_and(|extension| extension == "png") {
        true => decode_png(&bytes),
        false => draw_svg(&bytes),
    }
}

fn decode_png(bytes: &[u8]) -> Result<IconImage, String> {
    let not_png = |error| format!("it is not a PNG image: {error}");
    let decoder = PngDecoder::new(Cursor::new(bytes)).map_err(not_png)?;
    // Looked at before the pixels are read: a small file can hold a huge image.
    let (width, height) = decoder.dimensions();
    if width != height {
        return Err(format!(
            "it is {width} x {height} pixels; it must be square"
        ));
    }
    if !PNG_SIZES.contains(&width) {
        let (least, most) = (PNG_SIZES.start(), PNG_SIZES.end());
        return Err(format!(
            "it is {width} pixels a side; it must be {least} to {most}"
        ));
    }
    let image = DynamicImage::from_decoder(decoder).map_err(not_png)?;
    Ok(IconImage {
        size: width,
        rgba: image.into_rgba8().into_raw(),
    })
}

fn draw_svg(bytes: &[u8]) -> Result<IconImage, String> {
    let mut options = usvg::Options::default();
    // An image of another file is left out: an icon does not reach the disk.
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    let tree = usvg::Tree::from_data(bytes, &options)
        .map_err(|error| format!("it is not an SVG image: {error}"))?;
    let (width, height) = (tree.size().width(), tree.size().height());
    if (width - height).abs() > 0.01 * width {
        return Err(format!("it is {width} x {height}; it must be square"));
    }
    let mut pixels = tiny_skia::Pixmap::new(DRAWN_SIZE, DRAWN_SIZE).expect("the size is not zero");
    let side = DRAWN_SIZE as f32;
    let scale = tiny_skia::Transform::from_scale(side / width, side / height);
    resvg::render(&tree, scale, &mut pixels.as_mut());
    let rgba = pixels.pixels().iter().flat_map(|pixel| {
        let colour = pixel.demultiply();
        [colour.red(), colour.green(), colour.blue(), colour.alpha()]
    });
    Ok(IconImage {
        size: DRAWN_SIZE,
        rgba: rgba.collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn svg(attributes: &str, content: &str) -> Vec<u8> {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" {attributes}>{content}</svg>"#).into()
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let colour = image::Rgba([200, 100, 50, 128]);
        let mut bytes = Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(width, height, colour)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    fn pixel(icon: &IconImage, x: u32, y: u32) -> &[u8] {
        let at = (y * icon.size + x) as usize * 4;
        &icon.rgba[at..at + 4]
    }

    #[test]
    fn an_svg_is_drawn_at_one_size_with_its_colours() {
        let left = r##"<rect width="12" height="24" fill="#c86432" fill-opacity="0.5"/>"##;
        for attributes in [
            r#"viewBox="0 0 24 24""#,
            r#"width="24" height="24""#,
            r#"width="480" height="480" viewBox="0 0 24 24""#,
        ] {
            let icon = draw_svg(&svg(attributes, left)).unwrap();
            assert_eq!((icon.size, icon.rgba.len()), (64, 64 * 64 * 4));
            let drawn = pixel(&icon, 10, 32);
            for (channel, expected) in drawn.iter().zip([200u8, 100, 50, 128]) {
                assert!(channel.abs_diff(expected) <= 2, "{drawn:?}");
            }
            assert_eq!(pixel(&icon, 50, 32), [0, 0, 0, 0]);
        }
    }

    #[test]
    fn a_png_is_taken_as_it_is() {
        let icon = decode_png(&png(32, 32)).unwrap();
        assert_eq!((icon.size, icon.rgba.len()), (32, 32 * 32 * 4));
        assert_eq!(pixel(&icon, 31, 31), [200, 100, 50, 128]);
    }

    #[test]
    fn what_is_not_a_square_image_is_refused_with_the_reason() {
        let wide = draw_svg(&svg(r#"viewBox="0 0 24 12""#, "")).unwrap_err();
        assert_eq!(wide, "it is 24 x 12; it must be square");
        let wide = decode_png(&png(32, 16)).unwrap_err();
        assert_eq!(wide, "it is 32 x 16 pixels; it must be square");
        let large = decode_png(&png(300, 300)).unwrap_err();
        assert_eq!(large, "it is 300 pixels a side; it must be 16 to 256");

        assert!(draw_svg(b"hello").unwrap_err().contains("not an SVG"));
        assert!(decode_png(b"hello").unwrap_err().contains("not a PNG"));
        let mut cut = png(32, 32);
        cut.truncate(60);
        assert!(decode_png(&cut).unwrap_err().contains("not a PNG"));
    }
}
