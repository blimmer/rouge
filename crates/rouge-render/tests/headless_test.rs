use crate::common::{CLEAR, Canvas, RED, TestResult, quads};
use image::load_from_memory;
use rouge_render::headless::{Image, assert_near};
use rouge_render::{Color, LayerDraw, Quad, Rect};

#[test]
fn frames_read_back_at_device_size_and_round_trip_through_png() -> TestResult {
    let list = quads([Quad::new(Rect::new(0.0, 0.0, 3.0, 2.0), Color::RED)]);
    let mut canvas = Canvas::new(5, 2.0, Color::TRANSPARENT)?;
    let key = canvas.add(list);
    canvas.frame(&[LayerDraw::new(key)]);
    let img = canvas.image()?;
    assert_eq!((img.width, img.height, img.pixels.len()), (5, 5, 100));
    assert_near(img.pixel(4, 3), RED, "inside the quad at 2x");
    assert_eq!(img.pixel(4, 4), CLEAR, "below the quad");

    let decoded = load_from_memory(&img.to_png()?)?.into_rgba8();
    assert_eq!(decoded.dimensions(), (5, 5));
    assert_eq!(decoded.into_raw(), img.pixels);
    Ok(())
}

#[test]
fn an_image_crops_to_a_region_and_clamps_to_its_edges() {
    let image = checker(4, 4);
    let crop = image.crop(Rect::new(1.0, 1.0, 2.0, 2.0));
    assert_eq!((crop.width, crop.height), (2, 2));
    assert_eq!(crop.pixel(0, 0), image.pixel(1, 1));
    assert_eq!(crop.pixel(1, 1), image.pixel(2, 2));
    let edge = image.crop(Rect::new(3.0, -5.0, 10.0, 7.0));
    assert_eq!((edge.width, edge.height), (1, 2));
    let outside = image.crop(Rect::new(9.0, 9.0, 2.0, 2.0));
    assert_eq!(
        (outside.width, outside.height, outside.pixels.len()),
        (0, 0, 0)
    );
}

#[test]
fn a_diff_counts_changed_pixels_and_boxes_each_separate_region() {
    let before = flat(64, 32, [0, 0, 0, 255]);
    let mut after = before.clone();
    paint(&mut after, Rect::new(2.0, 2.0, 4.0, 3.0), [255, 0, 0, 255]);
    paint(
        &mut after,
        Rect::new(40.0, 20.0, 10.0, 10.0),
        [0, 255, 0, 255],
    );
    let diff = before.diff(&after, 2);
    assert_eq!(diff.changed, 12 + 100);
    assert_eq!(
        diff.regions,
        [
            Rect::new(2.0, 2.0, 4.0, 3.0),
            Rect::new(40.0, 20.0, 10.0, 10.0)
        ]
    );
    assert_eq!(diff.bounds(), Some(Rect::new(2.0, 2.0, 48.0, 28.0)));
    assert_eq!(diff.to_string(), "112 px changed in 2,2 4x3; 40,20 10x10");
}

#[test]
fn a_diff_ignores_changes_within_the_tolerance_and_flags_a_new_size() {
    let before = flat(8, 8, [100, 100, 100, 255]);
    let near = flat(8, 8, [102, 99, 100, 255]);
    let same = before.diff(&near, 2);
    assert!(same.is_empty() && same.regions.is_empty());
    assert_eq!(same.to_string(), "no pixels changed");
    assert_eq!(before.diff(&near, 1).changed, 64);
    let wider = before.diff(&flat(10, 8, [100, 100, 100, 255]), 0);
    assert!(wider.resized && !wider.is_empty());
    assert_eq!((wider.width, wider.changed), (10, 16));
}

#[test]
fn a_digest_follows_the_pixels_and_the_size() {
    let image = checker(4, 4);
    assert_eq!(image.digest(), image.clone().digest());
    assert_ne!(image.digest(), flat(4, 4, [0, 0, 0, 255]).digest());
    assert_ne!(
        flat(2, 8, [1, 2, 3, 4]).digest(),
        flat(8, 2, [1, 2, 3, 4]).digest()
    );
    assert!(!format!("{:?}", flat(1, 1, [0; 4])).contains("pixels"));
}

#[test]
fn a_strip_lays_frames_side_by_side_with_a_gap() {
    let (red, blue) = (flat(2, 2, [255, 0, 0, 255]), flat(3, 1, [0, 0, 255, 255]));
    let strip = Image::strip(&[red, blue], 1);
    assert_eq!((strip.width, strip.height), (6, 2));
    assert_eq!(strip.pixel(1, 1), [255, 0, 0, 255]);
    assert_eq!(strip.pixel(2, 0), CLEAR);
    assert_eq!(strip.pixel(5, 0), [0, 0, 255, 255]);
    assert_eq!(strip.pixel(5, 1), CLEAR);
    assert_eq!(Image::strip(&[], 4).pixels.len(), 0);
}

fn flat(width: u32, height: u32, color: [u8; 4]) -> Image {
    Image {
        width,
        height,
        pixels: color.repeat((width * height) as usize),
    }
}

fn checker(width: u32, height: u32) -> Image {
    let cell = |index: u32| {
        [
            (index % width * 60) as u8,
            (index / width * 60) as u8,
            0,
            255,
        ]
    };
    Image {
        width,
        height,
        pixels: (0..width * height).flat_map(cell).collect(),
    }
}

fn paint(image: &mut Image, area: Rect, color: [u8; 4]) {
    for y in area.origin.y as u32..area.max().y as u32 {
        for x in area.origin.x as u32..area.max().x as u32 {
            let at = ((y * image.width + x) * 4) as usize;
            image.pixels[at..at + 4].copy_from_slice(&color);
        }
    }
}
