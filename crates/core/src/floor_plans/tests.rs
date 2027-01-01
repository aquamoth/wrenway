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
    FloorPlan { id: id.into(), image: image.about.id.clone(), x: 0.0, y: 0.0, width: 1000.0, turns: 0, level: 0 }
}

fn plans(plans: Vec<FloorPlan>) -> FloorPlansSpecPatch {
    FloorPlansSpecPatch { plans: Some(plans), places: None }
}

fn place(item: PlacedItem, plan: Option<&str>, x: f64, y: f64) -> Place {
    Place { item, plan: plan.map(Into::into), x, y }
}

fn refused(kept: &mut Kept, patch: FloorPlansSpecPatch) -> &'static str {
    match kept.save(patch, &[]) {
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

    let (saved, new) = kept.save(patch, &[]).unwrap();

    assert!(new);
    assert_eq!(saved.status.images, std::slice::from_ref(&image.about));
    let mut again = Kept::at(&path);
    assert_eq!(again.read().unwrap(), saved);
    assert!(again.image(&image.about.id).unwrap() == Some((image.media_type.into(), image.bytes)));
    assert!(!again.save(FloorPlansSpecPatch::default(), &[]).unwrap().1, "nothing changed");
}

#[test]
fn an_image_goes_with_its_last_plan_and_one_never_named_a_day_after_its_upload() {
    let [first, second, third] = [100, 200, 300].map(|side| keep(&upload(side, side, ImageFormat::Png)).unwrap());
    let mut kept = Kept::default();
    kept.keep(&first, Some(0)).unwrap();
    kept.keep(&second, Some(0)).unwrap();
    kept.save(plans(vec![plan("a", &first), plan("b", &first)]), &[]).unwrap();
    let has = |kept: &mut Kept, image: &Image| kept.image(&image.about.id).unwrap().is_some();

    kept.keep(&third, Some(UNNAMED_KEPT_FOR)).unwrap();
    assert!(has(&mut kept, &second), "a day isn't over");
    kept.keep(&third, Some(UNNAMED_KEPT_FOR + 1)).unwrap();
    assert!(has(&mut kept, &first) && !has(&mut kept, &second) && has(&mut kept, &third));

    kept.save(plans(vec![plan("b", &first)]), &[]).unwrap();
    assert!(has(&mut kept, &first));
    kept.save(plans(vec![]), &[]).unwrap();
    assert!(!has(&mut kept, &first));
}

#[test]
fn what_cannot_be_drawn_is_refused_and_changes_nothing() {
    let image = keep(&upload(30, 20, ImageFormat::Png)).unwrap();
    let mut kept = Kept::default();
    kept.keep(&image, None).unwrap();
    let ground = plan("ground", &image);
    let (before, _) = kept.save(plans(vec![ground.clone()]), &[]).unwrap();
    let on = |places: Vec<Place>| FloorPlansSpecPatch { plans: None, places: Some(places) };

    for bad in [
        FloorPlan { id: "".into(), ..ground.clone() },
        FloorPlan { id: "a b".into(), ..ground.clone() },
        FloorPlan { turns: 4, ..ground.clone() },
        FloorPlan { level: 100, ..ground.clone() },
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
    kept.save(on(vec![place(PlacedItem::Internet, Some("ground"), 0.5, 0.5)]), &[]).unwrap();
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

fn measured(plan: &str, x: f64, signal_dbm: i32) -> Measured {
    use crate::{resources::*, state::InfrastructureId};
    let signal = MeasuredSignal {
        access_point: InfrastructureId("3".into()),
        band: Band::Two,
        signal_dbm,
        heard_by: HeardBy::Phone,
    };
    Measured { spot: Spot { plan: plan.into(), x, y: 0.5 }, signals: vec![signal] }
}

#[test]
fn what_was_measured_is_kept_replaced_at_the_same_place_and_goes_with_its_plan() {
    let dir = tempfile::tempdir().unwrap();
    let mut kept = Kept::at(&dir.path().join(FILE));
    let image = keep(&upload(30, 20, ImageFormat::Png)).unwrap();
    kept.keep(&image, None).unwrap();
    kept.save(plans(vec![plan("ground", &image), plan("attic", &image)]), &[]).unwrap();
    let there = |kept: &mut Kept| -> Vec<(String, f64, i32)> {
        let measurements = kept.read().unwrap().status.measurements;
        measurements.into_iter().map(|m| (m.spot.plan, m.spot.x, m.signals[0].signal_dbm)).collect()
    };

    kept.measured(&measured("ground", 0.2, -40), Some(1_800_000_000)).unwrap();
    kept.measured(&measured("attic", 0.2, -50), None).unwrap();
    let now = kept.measured(&measured("ground", 0.21, -60), None).unwrap();
    kept.measured(&measured("ground", 0.5, -70), Some(1_800_000_000)).unwrap();

    assert_eq!(now.status.measurements.len(), 2, "one took the other's place");
    let all = [("attic".to_string(), 0.2, -50), ("ground".to_string(), 0.21, -60), ("ground".to_string(), 0.5, -70)];
    assert_eq!(there(&mut kept), all);
    let mut again = Kept::at(&dir.path().join(FILE));
    assert_eq!(there(&mut again), all, "on the disk");
    let times: Vec<_> = again.read().unwrap().status.measurements.iter().map(|m| m.measured_at).collect();
    assert_eq!(times, [None, None, Some(jiff::Timestamp::from_second(1_800_000_000).unwrap())]);

    for wrong in [measured("cellar", 0.2, -40), measured("ground", 1.2, -40)] {
        assert!(matches!(kept.measured(&wrong, None), Err(Error::Refused(_))));
    }
    kept.save(plans(vec![plan("ground", &image)]), &[]).unwrap();
    assert_eq!(there(&mut kept), all[1..], "the attic's went with it");
    let first = kept.read().unwrap().status.measurements[0].id.clone();
    assert_eq!(kept.forget_measured(Some(&first)).unwrap().unwrap().status.measurements.len(), 1);
    assert_eq!(kept.forget_measured(Some(&first)).unwrap(), None);
    assert!(kept.forget_measured(None).unwrap().unwrap().status.measurements.is_empty());
}

#[test]
fn a_place_on_either_side_of_a_wall_are_two() {
    let dir = tempfile::tempdir().unwrap();
    let mut kept = Kept::at(&dir.path().join(FILE));
    let image = keep(&upload(30, 20, ImageFormat::Png)).unwrap();
    kept.keep(&image, None).unwrap();
    kept.save(plans(vec![plan("ground", &image)]), &[]).unwrap();

    kept.measured(&measured("ground", 0.5, -59), None).unwrap();
    let now = kept.measured(&measured("ground", 0.53, -74), None).unwrap();

    assert_eq!(now.status.measurements.len(), 2);
}

#[test]
fn a_file_from_before_measurements_gets_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    drop(own_file::migrated(Connection::open(&path).unwrap(), &MIGRATIONS[..1]).unwrap());
    let mut kept = Kept::at(&path);
    let image = keep(&upload(30, 20, ImageFormat::Png)).unwrap();
    kept.keep(&image, None).unwrap();
    kept.save(plans(vec![plan("ground", &image)]), &[]).unwrap();
    assert_eq!(kept.measured(&measured("ground", 0.2, -40), None).unwrap().status.measurements.len(), 1);
}

#[test]
fn what_was_measured_of_an_access_point_that_moved_goes_and_the_rest_stays() {
    let dir = tempfile::tempdir().unwrap();
    let mut kept = Kept::at(&dir.path().join(FILE));
    let image = keep(&upload(30, 20, ImageFormat::Png)).unwrap();
    kept.keep(&image, None).unwrap();
    kept.save(plans(vec![plan("ground", &image)]), &[]).unwrap();
    let mut both = measured("ground", 0.2, -40);
    both.signals.push(measured("ground", 0.2, -70).signals.remove(0));
    both.signals[1].access_point = InfrastructureId("4".into());
    kept.measured(&both, None).unwrap();
    kept.measured(&measured("ground", 0.8, -50), None).unwrap();

    let (now, new) = kept.save(FloorPlansSpecPatch::default(), &[InfrastructureId("3".into())]).unwrap();

    assert!(new);
    let left: Vec<_> = now.status.measurements.iter().map(|m| (m.spot.x, m.signals.clone())).collect();
    assert_eq!(left, [(0.2, both.signals[1..].to_vec())], "a place that says nothing any more goes too");
}

#[test]
fn a_plan_kept_before_there_were_levels_is_on_the_ground_floor() {
    let kept = r#"{"id":"ground","image":"","x":0.0,"y":0.0,"width":1000.0,"turns":0}"#;
    assert_eq!(serde_json::from_str::<FloorPlan>(kept).unwrap().level, 0);
}
