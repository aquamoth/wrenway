use std::io::Cursor;

use image::{Rgba, RgbaImage};

use super::*;
use crate::{own_file::UNREADABLE, resources::PlacedItem};

fn upload(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
    let picture = DynamicImage::ImageRgba8(RgbaImage::from_fn(width, height, |x, y| Rgba([x as u8, y as u8, 0, 255])));
    let mut bytes = Cursor::new(Vec::new());
    match format {
        ImageFormat::Jpeg => picture.to_rgb8().write_to(&mut bytes, format),
        _ => picture.write_to(&mut bytes, format),
    }
    .unwrap();
    bytes.into_inner()
}

fn plan(id: &str, image: &Image) -> FloorPlan {
    FloorPlan { id: id.into(), image: image.about.id.clone(), x: 0.0, y: 0.0, width: 1000.0, turns: 0 }
}

fn plans(plans: Vec<FloorPlan>) -> FloorPlansSpecPatch {
    FloorPlansSpecPatch { plans: Some(plans), places: None }
}

fn place(item: PlacedItem, plan: Option<&str>, x: f64, y: f64) -> Place {
    Place { item, plan: plan.map(Into::into), x, y }
}

fn refused(kept: &mut Kept, patch: FloorPlansSpecPatch) -> &'static str {
    match kept.save(patch) {
        Err(Error::Refused(refusal)) => refusal.code(),
        other => panic!("{:?}", other.map(|(now, _)| now)),
    }
}

#[test]
fn an_upload_is_kept_whole_and_in_its_shape_at_most_2400_pixels_a_side() {
    for (format, (width, height), (kept_width, kept_height), media_type) in [
        (ImageFormat::Png, (300, 200), (300, 200), "image/png"),
        (ImageFormat::WebP, (300, 200), (300, 200), "image/png"),
        (ImageFormat::Jpeg, (3000, 1500), (2400, 1200), "image/jpeg"),
        (ImageFormat::Png, (100, 4800), (50, 2400), "image/png"),
    ] {
        let kept = keep(&upload(width, height, format)).unwrap();
        assert_eq!((kept.about.width, kept.about.height), (kept_width, kept_height), "{format:?}");
        assert_eq!(kept.media_type, media_type);
        let served = image::load_from_memory(&kept.bytes).unwrap();
        assert_eq!((served.width(), served.height()), (kept_width, kept_height));
        assert_eq!(kept.about.id, hash_of(&kept.bytes));
    }
}

#[test]
fn a_png_that_would_be_too_large_is_kept_as_a_jpeg_on_white() {
    // Noise, which no PNG makes small, see-through on its left half.
    let mut seed = 1u32;
    let picture = RgbaImage::from_fn(1200, 1200, |x, _| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let [r, g, b, _] = seed.to_be_bytes();
        Rgba([r, g, b, if x < 600 { 0 } else { 255 }])
    });
    let mut bytes = Cursor::new(Vec::new());
    picture.write_to(&mut bytes, ImageFormat::Png).unwrap();

    let kept = keep(&bytes.into_inner()).unwrap();

    assert_eq!(kept.media_type, "image/jpeg");
    let served = image::load_from_memory(&kept.bytes).unwrap().into_rgb8();
    assert!(served.get_pixel(100, 100).0.iter().all(|c| *c > 250));
}

#[test]
fn what_is_too_large_or_no_image_is_refused() {
    assert_eq!(keep(&vec![0; MOST_BYTES + 1]).err(), Some(Refused::TooLarge));
    assert_eq!(keep(b"%PDF-1.7").err(), Some(Refused::NotAnImage));
}

#[test]
fn what_is_arranged_is_there_when_the_file_is_opened_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    let image = keep(&upload(300, 200, ImageFormat::Png)).unwrap();
    let mut kept = Kept::at(&path);
    assert_eq!(kept.read().unwrap(), FloorPlans::default());
    assert!(!path.exists(), "nothing is made until there is something to keep");
    kept.keep(&image, Some(1000)).unwrap();
    let places = vec![
        place(PlacedItem::Internet, None, -900.0, 20.0),
        place(PlacedItem::Device { id: "5".into() }, Some("ground"), 0.25, 0.1),
    ];
    let patch = FloorPlansSpecPatch { plans: Some(vec![plan("ground", &image)]), places: Some(places) };

    let (saved, new) = kept.save(patch).unwrap();

    assert!(new);
    assert_eq!(saved.status.images, std::slice::from_ref(&image.about));
    let mut again = Kept::at(&path);
    assert_eq!(again.read().unwrap(), saved);
    assert!(again.image(&image.about.id).unwrap() == Some((image.media_type.into(), image.bytes)));
    assert!(!again.save(FloorPlansSpecPatch::default()).unwrap().1, "nothing changed");
}

#[test]
fn an_image_goes_with_its_last_plan_and_one_never_named_a_day_after_its_upload() {
    let [first, second, third] = [100, 200, 300].map(|side| keep(&upload(side, side, ImageFormat::Png)).unwrap());
    let mut kept = Kept::default();
    kept.keep(&first, Some(0)).unwrap();
    kept.keep(&second, Some(0)).unwrap();
    kept.save(plans(vec![plan("a", &first), plan("b", &first)])).unwrap();
    let has = |kept: &mut Kept, image: &Image| kept.image(&image.about.id).unwrap().is_some();

    kept.keep(&third, Some(UNNAMED_KEPT_FOR)).unwrap();
    assert!(has(&mut kept, &second), "a day isn't over");
    kept.keep(&third, Some(UNNAMED_KEPT_FOR + 1)).unwrap();
    assert!(has(&mut kept, &first) && !has(&mut kept, &second) && has(&mut kept, &third));

    kept.save(plans(vec![plan("b", &first)])).unwrap();
    assert!(has(&mut kept, &first));
    kept.save(plans(vec![])).unwrap();
    assert!(!has(&mut kept, &first));
}

#[test]
fn what_cannot_be_drawn_is_refused_and_changes_nothing() {
    let image = keep(&upload(30, 20, ImageFormat::Png)).unwrap();
    let mut kept = Kept::default();
    kept.keep(&image, None).unwrap();
    let ground = plan("ground", &image);
    let (before, _) = kept.save(plans(vec![ground.clone()])).unwrap();
    let on = |places: Vec<Place>| FloorPlansSpecPatch { plans: None, places: Some(places) };

    for bad in [
        FloorPlan { id: "".into(), ..ground.clone() },
        FloorPlan { id: "a b".into(), ..ground.clone() },
        FloorPlan { turns: 4, ..ground.clone() },
        FloorPlan { width: 0.0, ..ground.clone() },
        FloorPlan { x: f64::NAN, ..ground.clone() },
    ] {
        assert_eq!(refused(&mut kept, plans(vec![bad])), "invalid_floor_plans");
    }
    assert_eq!(refused(&mut kept, plans(vec![ground.clone(), ground.clone()])), "invalid_floor_plans");
    let unknown = FloorPlan { image: "0".repeat(64), ..ground };
    assert_eq!(refused(&mut kept, plans(vec![unknown])), "no_such_image");
    for bad in [
        vec![place(PlacedItem::Internet, Some("attic"), 0.5, 0.5)],
        vec![place(PlacedItem::Internet, Some("ground"), 1.5, 0.5)],
        vec![place(PlacedItem::Internet, None, f64::INFINITY, 0.5)],
        vec![place(PlacedItem::Internet, None, 0.0, 0.0), place(PlacedItem::Internet, None, 1.0, 0.0)],
    ] {
        assert_eq!(refused(&mut kept, on(bad)), "invalid_floor_plans");
    }
    kept.save(on(vec![place(PlacedItem::Internet, Some("ground"), 0.5, 0.5)])).unwrap();
    assert_eq!(refused(&mut kept, plans(vec![])), "invalid_floor_plans", "an item is on the plan");
    assert_eq!(kept.read().unwrap().spec.plans, before.spec.plans);
}

#[test]
fn a_damaged_file_is_set_aside_and_a_new_one_made() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    std::fs::write(&path, "no database, however long it goes on for".repeat(100)).unwrap();
    let mut kept = Kept::at(&path);

    assert_eq!(kept.read().unwrap(), FloorPlans::default());

    assert!(dir.path().join(format!("{FILE}{UNREADABLE}")).exists());
    kept.keep(&keep(&upload(30, 20, ImageFormat::Png)).unwrap(), None).unwrap();
}
