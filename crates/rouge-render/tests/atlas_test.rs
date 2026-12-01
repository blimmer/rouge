use rouge_render::{Atlas, AtlasError, AtlasRect, ImageData, ImageFormat};
use std::error::Error;

type TestResult = Result<(), Box<dyn Error>>;

const ALPHA: ImageFormat = ImageFormat::Alpha8;

#[test]
fn rects_do_not_overlap() -> TestResult {
    let mut atlas = Atlas::new();
    let mut rects: Vec<AtlasRect> = Vec::new();
    for i in 0..500u32 {
        let (w, h) = (3 + i % 17, 5 + i % 11);
        let rect = atlas.insert(&mask(w, h)?)?;
        assert_eq!((rect.width, rect.height, rect.format), (w, h, ALPHA));
        assert!(
            rects.iter().all(|other| !overlaps(&rect, other)),
            "{rect:?} overlaps another"
        );
        rects.push(rect);
    }
    Ok(())
}

#[test]
fn an_atlas_grows_in_place_until_its_first_upload() -> TestResult {
    let mut atlas = Atlas::new();
    let initial = atlas.size(ALPHA);
    let large = mask(Atlas::MAX_IMAGE, Atlas::MAX_IMAGE)?;
    let first = atlas.insert(&large)?;
    while atlas.size(ALPHA) == initial {
        atlas.insert(&large)?;
    }
    assert_eq!(atlas.size(ALPHA), (initial.0, initial.1 * 2));
    let uploads = atlas.take_uploads();
    assert_eq!(uploads.size(ALPHA), atlas.size(ALPHA));
    let origin = |rect: AtlasRect| (rect.x, rect.y);
    assert_eq!(
        origin(uploads.writes[0].rect),
        origin(first),
        "growth moves nothing"
    );

    let grown = atlas.size(ALPHA);
    assert_eq!(fill(&mut atlas, &large), AtlasError::Full(ALPHA));
    assert_eq!(atlas.size(ALPHA), grown, "an uploaded atlas keeps its size");
    Ok(())
}

#[test]
fn reset_doubles_a_full_atlas_up_to_its_limit() -> TestResult {
    let mut atlas = Atlas::new();
    let large = mask(Atlas::MAX_IMAGE, Atlas::MAX_IMAGE)?;
    let first = atlas.insert(&large)?;
    let initial = atlas.size(ALPHA).1;
    atlas.take_uploads();
    fill(&mut atlas, &large);
    atlas.reset();
    assert_eq!(atlas.size(ALPHA).1, initial * 2);
    let cleared = atlas.take_uploads();
    assert!(cleared.cleared && cleared.writes.is_empty());
    assert!(!cleared.is_empty(), "the reset itself is an upload");
    assert_eq!(atlas.insert(&large)?, first, "packing starts over");
    assert!(!atlas.take_uploads().cleared, "a reset is reported once");

    atlas.reset();
    assert_eq!(atlas.size(ALPHA).1, initial * 2, "only a full atlas grows");
    assert_eq!(fill(&mut atlas, &large), AtlasError::Full(ALPHA));
    let bytes = |format| u64::from(atlas.size(format).0 * atlas.size(format).1);
    assert_eq!(bytes(ALPHA) * 2, Atlas::MAX_BYTES);
    assert_eq!(bytes(ImageFormat::Rgba8), 1 << 18, "color is untouched");
    Ok(())
}

#[test]
fn color_images_pack_apart_from_alpha_masks() -> TestResult {
    let mut atlas = Atlas::new();
    let alpha = atlas.insert(&mask(8, 8)?)?;
    let color = atlas.insert(&ImageData::rgba8(8, 8, vec![255; 8 * 8 * 4])?)?;
    assert_eq!(color.format, ImageFormat::Rgba8);
    assert_eq!((color.x, color.y), (alpha.x, alpha.y));
    Ok(())
}

#[test]
fn rejects_images_larger_than_the_limit() -> TestResult {
    let mut atlas = Atlas::new();
    let (width, height) = (Atlas::MAX_IMAGE + 1, 1);
    assert_eq!(
        atlas.insert(&mask(width, height)?),
        Err(AtlasError::TooLarge { width, height })
    );
    Ok(())
}

#[test]
fn uploads_carry_each_new_image_once() -> TestResult {
    let mut atlas = Atlas::new();
    let small = mask(2, 2)?;
    let rect = atlas.insert(&small)?;
    let uploads = atlas.take_uploads();
    assert!(!uploads.cleared);
    assert_eq!(uploads.writes.len(), 1);
    assert_eq!(
        (uploads.writes[0].rect, &uploads.writes[0].image),
        (rect, &small)
    );
    assert!(atlas.take_uploads().is_empty(), "each image is sent once");
    Ok(())
}

#[test]
fn images_packed_side_by_side_upload_as_one_strip() -> TestResult {
    let mut atlas = Atlas::new();
    let tall = atlas.insert(&ImageData::alpha8(1, 2, vec![1, 2])?)?;
    let short = atlas.insert(&ImageData::alpha8(2, 1, vec![3, 4])?)?;
    let color = atlas.insert(&ImageData::rgba8(1, 1, vec![9, 9, 9, 255])?)?;
    assert_eq!((short.x, short.y), (2, tall.y), "one texel of padding");

    let writes = atlas.take_uploads().writes;
    assert_eq!(writes.len(), 2, "one write for each shelf");
    let strip = &writes[0];
    assert_eq!(
        (strip.rect.x, strip.rect.width, strip.rect.height),
        (0, 4, 2)
    );
    assert_eq!(strip.image.pixels(), [1, 0, 3, 4, 2, 0, 0, 0]);
    assert_eq!(writes[1].rect, color);
    Ok(())
}

fn fill(atlas: &mut Atlas, image: &ImageData) -> AtlasError {
    loop {
        if let Err(error) = atlas.insert(image) {
            return error;
        }
    }
}

fn mask(width: u32, height: u32) -> Result<ImageData, Box<dyn Error>> {
    Ok(ImageData::alpha8(
        width,
        height,
        vec![1; (width * height) as usize],
    )?)
}

fn overlaps(a: &AtlasRect, b: &AtlasRect) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}
