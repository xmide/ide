//! The pictures of image nodes (decision-41): decoded from what the plugin gave, away from
//! the interface's thread, and kept for as long as their node.

use std::io::Cursor;
use std::sync::{Arc, LazyLock};

use gpui::{
    AnyElement, App, Context, Div, ObjectFit, RenderImage, Task, Window, div, img, prelude::*, px,
};
use image::{DynamicImage, ImageDecoder, ImageReader, RgbaImage};
use resvg::{tiny_skia, usvg};
use xm_theme::ThemeColors;

use crate::{Image, NodeId, NodeKind, TreeView};

/// How many bytes an image may be given in.
const MAX_DATA: usize = 16 * 1024 * 1024;
/// How many pixels a side an image may have, and in all.
const MAX_SIDE: u32 = 8192;
const MAX_PIXELS: u64 = 32_000_000;

/// How many pixels an SVG is drawn with for each point it takes on screen, a side.
const SVG_SCALE: f32 = 2.0;

/// An image ready to draw.
struct Picture {
    image: Arc<RenderImage>,
    /// Its own size, in points.
    width: f32,
    height: f32,
    /// Whether it is drawn for the width it is shown at, and so again for another.
    is_svg: bool,
}

/// What an image node keeps while it exists.
pub(crate) struct ImageState {
    /// What was given last.
    given: Image,
    /// `None` until the first one is decoded. Otherwise the last one decoded, or why it
    /// could not be.
    shown: Option<Result<Picture, String>>,
    decoding: Option<Task<()>>,
}

impl ImageState {
    /// Frees what the window system has of the picture.
    fn forget(self, window: Option<&mut Window>, cx: &mut App) {
        if let Some(Ok(picture)) = self.shown {
            cx.drop_image(picture.image, window);
        }
    }
}

impl TreeView {
    /// Makes `images` match the tree's image nodes: each new or changed one is decoded, and
    /// nothing is left for nodes that are gone.
    pub(crate) fn sync_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted: Vec<(NodeId, Image)> = self
            .tree
            .nodes()
            .filter_map(|node| match &node.kind {
                NodeKind::Image(image) => Some((node.id, image.clone())),
                _ => None,
            })
            .collect();
        let is_wanted = |id: &NodeId| wanted.iter().any(|(wanted, _)| wanted == id);
        let gone: Vec<_> = self.images.extract_if(|id, _| !is_wanted(id)).collect();
        for (_, state) in gone {
            state.forget(Some(window), cx);
        }

        for (id, image) in wanted {
            let state = self.images.entry(id).or_insert_with(|| ImageState {
                given: Image::default(),
                shown: None,
                decoding: None,
            });
            let is_first = state.shown.is_none() && state.decoding.is_none();
            let is_raster = matches!(&state.shown, Some(Ok(picture)) if !picture.is_svg);
            let same = state.given.data == image.data
                && (state.given.width == image.width || is_raster && state.decoding.is_none());
            state.given = image.clone();
            if same && !is_first {
                continue;
            }
            let decoded = cx.background_spawn(async move { decode(&image) });
            state.decoding = Some(cx.spawn_in(window, async move |view, cx| {
                let decoded = decoded.await;
                let _ = view.update_in(cx, |view, window, cx| {
                    let Some(state) = view.images.get_mut(&id) else {
                        return;
                    };
                    let before = state.shown.replace(decoded);
                    state.decoding = None;
                    if let Some(Ok(before)) = before {
                        cx.drop_image(before.image, Some(window));
                    }
                    cx.notify();
                });
            }));
        }
    }

    /// The view is gone, with its pictures.
    pub(crate) fn forget_images(&mut self, cx: &mut App) {
        for (_, state) in self.images.drain() {
            state.forget(None, cx);
        }
    }

    pub(crate) fn render_image(&self, id: NodeId, colors: &ThemeColors) -> AnyElement {
        let place = div()
            .debug_selector(|| format!("ui-node-{id}"))
            .flex_none()
            .max_w_full();
        let Some(state) = self.images.get(&id) else {
            return place.into_any_element();
        };
        match &state.shown {
            None => place.into_any_element(),
            Some(Ok(picture)) => {
                let width = state
                    .given
                    .width
                    .map_or(picture.width, |width| width as f32);
                let mut place = place.w(px(width));
                // Its height follows its width, also when there is no room for all of it.
                place.style().aspect_ratio = Some(picture.width / picture.height);
                let image = img(picture.image.clone()).size_full();
                place
                    .child(image.object_fit(ObjectFit::Fill))
                    .into_any_element()
            }
            Some(Err(reason)) => problem(
                place,
                format!("This image cannot be shown: {reason}."),
                colors,
            ),
        }
    }

    /// The size in points and in pixels of the picture a node shows, or why it shows none.
    #[cfg(test)]
    fn picture(&self, id: NodeId) -> Option<Result<[f32; 4], &str>> {
        let shown = self.images.get(&id)?.shown.as_ref()?;
        Some(shown.as_ref().map_err(String::as_str).map(|picture| {
            let pixels = picture.image.size(0);
            let (width, height) = (pixels.width.0 as f32, pixels.height.0 as f32);
            [picture.width, picture.height, width, height]
        }))
    }
}

/// The box shown in place of what cannot be.
pub(crate) fn problem(place: Div, text: String, colors: &ThemeColors) -> AnyElement {
    place
        .px_2()
        .py_1()
        .rounded(xm_theme::CONTROL_RADIUS)
        .border_1()
        .border_color(colors.border)
        .text_color(colors.text_muted)
        .child(text)
        .into_any_element()
}

fn decode(image: &Image) -> Result<Picture, String> {
    let data = &image.data;
    if data.len() > MAX_DATA {
        let limit = MAX_DATA / 1024 / 1024;
        return Err(format!("it is larger than {limit} MB"));
    }
    let reader = ImageReader::new(Cursor::new(&data[..]));
    let reader = reader.with_guessed_format().map_err(|e| e.to_string())?;
    if reader.format().is_none() {
        return draw_svg(data, image.width);
    }
    let broken = |error| format!("it cannot be read ({error})");
    let mut decoder = reader.into_decoder().map_err(broken)?;
    let (width, height) = decoder.dimensions();
    check_size(width.into(), height.into())?;
    let turned = decoder.orientation().map_err(broken)?;
    let mut pixels = DynamicImage::from_decoder(decoder).map_err(broken)?;
    pixels.apply_orientation(turned);
    let pixels = pixels.into_rgba8();
    let (width, height) = (pixels.width() as f32, pixels.height() as f32);
    Ok(Picture {
        image: render_image(pixels),
        width,
        height,
        is_svg: false,
    })
}

fn check_size(width: f64, height: f64) -> Result<(), String> {
    let side = f64::from(MAX_SIDE);
    if width > side || height > side || width * height > MAX_PIXELS as f64 {
        return Err(format!("{width:.0} x {height:.0} pixels are too many"));
    }
    Ok(())
}

/// Whether it is compressed with gzip, as an SVG may be: what it takes once expanded has no
/// limit, so it is not read.
fn is_compressed(data: &[u8]) -> bool {
    data.starts_with(&[0x1f, 0x8b])
}

/// Draws an SVG to be shown `width` points wide, or as wide as it says.
fn draw_svg(data: &[u8], width: Option<u32>) -> Result<Picture, String> {
    let unknown = || "it is not an image of a known format".to_owned();
    if is_compressed(data) {
        return Err(unknown());
    }
    // Looking for the fonts takes a moment: once, and only if there is an SVG.
    static FONTS: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
        let mut fonts = usvg::fontdb::Database::new();
        fonts.load_system_fonts();
        Arc::new(fonts)
    });
    let mut options = usvg::Options {
        fontdb: FONTS.clone(),
        ..usvg::Options::default()
    };
    // An image of another file is left out: what a plugin shows does not reach the disk.
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    // One given inside has the limits of any other.
    let resolve = usvg::ImageHrefResolver::default_data_resolver();
    options.image_href_resolver.resolve_data = Box::new(move |mime, data, options| {
        let reader = ImageReader::new(Cursor::new(&data[..]));
        let reader = reader.with_guessed_format().ok()?;
        if reader.format().is_some() {
            let (width, height) = reader.into_dimensions().ok()?;
            check_size(width.into(), height.into()).ok()?;
        } else if is_compressed(&data) {
            return None;
        }
        resolve(mime, data, options)
    });
    let tree = usvg::Tree::from_data(data, &options).map_err(|_| unknown())?;
    let size = tree.size();
    let shown = width.map_or(size.width(), |width| width.max(1) as f32);
    let scale = SVG_SCALE * shown / size.width();
    let pixels = |side: f32| (side * scale).ceil().max(1.0);
    let (width, height) = (pixels(size.width()), pixels(size.height()));
    check_size(width.into(), height.into())?;
    let (width, height) = (width as u32, height as u32);
    let mut drawn = tiny_skia::Pixmap::new(width, height).ok_or("it has no size")?;
    let transform = tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(&tree, transform, &mut drawn.as_mut());
    let rgba = drawn.pixels().iter().flat_map(|pixel| {
        let colour = pixel.demultiply();
        [colour.red(), colour.green(), colour.blue(), colour.alpha()]
    });
    let rgba = RgbaImage::from_raw(width, height, rgba.collect()).expect("as many as drawn");
    Ok(Picture {
        image: render_image(rgba),
        width: size.width(),
        height: size.height(),
        is_svg: true,
    })
}

/// The pixels as GPUI draws them, which wants blue first.
fn render_image(mut pixels: RgbaImage) -> Arc<RenderImage> {
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))
}

#[cfg(test)]
mod tests {
    use gpui::{Entity, TestAppContext, VisualTestContext, size};
    use image::ImageFormat;

    use super::*;
    use crate::{Node, Patch, Tree};

    const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20">
        <rect width="40" height="20" fill="#ff8000"/></svg>"##;

    fn encoded(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        let pixels = image::RgbImage::from_pixel(width, height, image::Rgb([255, 128, 0]));
        pixels.write_to(&mut bytes, format).unwrap();
        bytes.into_inner()
    }

    fn image_of(data: impl AsRef<[u8]>, width: Option<u32>) -> Image {
        let data = data.as_ref().into();
        Image { data, width }
    }

    fn node(id: NodeId, kind: NodeKind, children: &[NodeId]) -> Node {
        let children = children.to_vec();
        Node { id, kind, children }
    }

    #[test]
    fn every_format_is_found_from_the_bytes_and_keeps_its_colour() {
        let mut images = vec![SVG.as_bytes().to_vec()];
        for format in [
            ImageFormat::Png,
            ImageFormat::Jpeg,
            ImageFormat::Gif,
            ImageFormat::WebP,
        ] {
            images.push(encoded(40, 20, format));
        }
        for data in images {
            let picture = decode(&image_of(data, None)).unwrap();
            assert_eq!((picture.width, picture.height), (40.0, 20.0));
            // Blue first. A JPEG is not exact.
            let pixel = &picture.image.as_bytes(0).unwrap()[..4];
            for (channel, expected) in pixel.iter().zip([0u8, 128, 255, 255]) {
                assert!(channel.abs_diff(expected) <= 3, "{pixel:?}");
            }
        }
    }

    #[test]
    fn what_is_wrong_or_too_large_says_why() {
        let reason = |data: &[u8], width| decode(&image_of(data, width)).err().unwrap();
        let unknown = "it is not an image of a known format";
        assert_eq!(reason(b"hello", None), unknown);
        assert_eq!(reason(b"", None), unknown);
        assert_eq!(reason(&[0x1f, 0x8b, 8, 0], None), unknown);
        let png = encoded(40, 20, ImageFormat::Png);
        assert!(reason(&png[..40], None).starts_with("it cannot be read"));
        assert_eq!(
            reason(&vec![0; MAX_DATA + 1], None),
            "it is larger than 16 MB"
        );
        let wide = encoded(MAX_SIDE + 1, 1, ImageFormat::Png);
        assert_eq!(reason(&wide, None), "8193 x 1 pixels are too many");
        // An SVG by the size it would be drawn at.
        let large = reason(SVG.as_bytes(), Some(5000));
        assert_eq!(large, "10000 x 5000 pixels are too many");
    }

    #[test]
    fn an_svg_shows_the_images_inside_it_but_not_those_of_files() {
        let file = std::env::temp_dir().join(format!("xm-ui-tree-{}.png", std::process::id()));
        std::fs::write(&file, encoded(40, 20, ImageFormat::Png)).unwrap();
        let middle = |href: &str| {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20">
                <image width="40" height="20" href="{href}"/></svg>"#
            );
            let picture = decode(&image_of(svg, None)).unwrap();
            let pixels = picture.image.as_bytes(0).unwrap();
            let middle = (20 * 80 + 40) * 4;
            pixels[middle..middle + 4].to_vec()
        };
        let inside = SVG
            .replace('#', "%23")
            .replace('<', "%3C")
            .replace('"', "'");
        let inside = middle(&format!("data:image/svg+xml,{inside}"));
        let of_file = middle(file.to_str().unwrap());
        std::fs::remove_file(&file).unwrap();
        assert_eq!(inside, [0, 128, 255, 255]);
        assert_eq!(of_file, [0, 0, 0, 0]);
    }

    #[gpui::test]
    fn an_image_is_shown_at_its_size_or_at_a_width_within_the_room(cx: &mut TestAppContext) {
        cx.update(xm_theme::init);
        let png = encoded(40, 20, ImageFormat::Png);
        let tree = Tree {
            root: 1,
            nodes: vec![
                node(1, NodeKind::Column, &[2, 3, 4, 5]),
                node(2, NodeKind::Image(image_of(&png, None)), &[]),
                node(3, NodeKind::Image(image_of(&png, Some(100))), &[]),
                node(4, NodeKind::Image(image_of(SVG, Some(1000))), &[]),
                node(5, NodeKind::Image(image_of("hello", None)), &[]),
            ],
        };
        let (view, cx) = cx.add_window_view(|window, cx| TreeView::new(tree, window, cx).unwrap());
        cx.simulate_resize(size(px(416.0), px(600.0)));
        cx.run_until_parked();
        let shown = |selector: &'static str, cx: &mut VisualTestContext| {
            let size = cx.debug_bounds(selector).expect("drawn").size;
            (f32::from(size.width), f32::from(size.height))
        };
        assert_eq!(shown("ui-node-2", cx), (40.0, 20.0));
        assert_eq!(shown("ui-node-3", cx), (100.0, 50.0));
        // The window less the margins of the view.
        assert_eq!(shown("ui-node-4", cx), (400.0, 200.0));
        // In place of what is not an image, the reason.
        assert!(shown("ui-node-5", cx).1 > 10.0);
        let picture = |id: NodeId, view: &Entity<TreeView>, cx: &mut VisualTestContext| {
            view.read_with(cx, |view, _| {
                view.picture(id).unwrap().map_err(str::to_owned)
            })
        };
        assert_eq!(picture(4, &view, cx), Ok([40.0, 20.0, 2000.0, 1000.0]));
        assert!(picture(5, &view, cx).is_err());

        // Another width: an SVG is drawn again for it, the PNG is not decoded again.
        let image = |id: NodeId, view: &Entity<TreeView>, cx: &mut VisualTestContext| {
            view.read_with(cx, |view, _| match &view.images[&id].shown {
                Some(Ok(picture)) => picture.image.id,
                _ => panic!("no picture"),
            })
        };
        let before = image(3, &view, cx);
        let patches = [
            Patch::SetNode(node(3, NodeKind::Image(image_of(&png, Some(200))), &[])),
            Patch::SetNode(node(4, NodeKind::Image(image_of(SVG, Some(80))), &[])),
            // And one that is now an image.
            Patch::SetNode(node(5, NodeKind::Image(image_of(&png, None)), &[])),
        ];
        view.update_in(cx, |view, window, cx| view.apply(patches, window, cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(shown("ui-node-3", cx), (200.0, 100.0));
        assert_eq!(image(3, &view, cx), before);
        assert_eq!(picture(4, &view, cx), Ok([40.0, 20.0, 160.0, 80.0]));
        assert_eq!(shown("ui-node-5", cx), (40.0, 20.0));

        // Its picture goes with the node.
        view.update_in(cx, |view, window, cx| {
            let root = Patch::SetNode(node(1, NodeKind::Column, &[2]));
            view.apply([root], window, cx).unwrap();
            assert_eq!(view.images.len(), 1);
        });
    }
}
