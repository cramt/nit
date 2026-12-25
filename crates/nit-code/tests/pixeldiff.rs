//! The pixel diff on the pictures in `fixtures/pictures`, each with the count it should give.
#![allow(clippy::unwrap_used, reason = "tests fail by panicking")]

use nit_code::pixeldiff::{compare, decode, decode_png, encode_png, Image, Options, Output};

fn load(name: &str) -> Image {
    let path = format!(
        "{}/tests/fixtures/pictures/{name}.png",
        env!("CARGO_MANIFEST_DIR")
    );
    decode_png(&std::fs::read(path).unwrap()).unwrap()
}

fn count(base: &str, comp: &str, options: &Options) -> (u32, f64) {
    let d = compare(&load(base), &load(comp), options);
    (d.count, d.percentage)
}

fn near(actual: f64, expected: f64, relative: f64) -> bool {
    (actual - expected).abs() <= relative * expected.abs().max(f64::EPSILON)
}

#[test]
fn finds_the_difference_between_two_pngs() {
    let (n, pct) = count("orange", "orange_changed", &Options::default());
    assert_eq!(n, 1366);
    assert!(near(pct, 1.14, 0.1), "{pct}");
}

#[test]
fn uses_the_threshold() {
    let options = Options {
        threshold: 0.5,
        ..Options::default()
    };
    let (n, pct) = count("orange", "orange_changed", &options);
    assert_eq!(n, 25);
    assert!(near(pct, 0.020_948_550_360_315_066, 0.001), "{pct}");
}

#[test]
fn leaves_out_anti_aliased_pixels() {
    let options = Options {
        antialiasing: true,
        ..Options::default()
    };
    let (n, pct) = count("antialiasing-on", "antialiasing-off", &options);
    assert_eq!(n, 38);
    assert!(near(pct, 0.095, 0.001), "{pct}");
}

#[test]
fn leaves_out_anti_aliased_pixels_of_pictures_of_different_sizes() {
    let options = Options {
        antialiasing: true,
        output: Output::Mask,
        ..Options::default()
    };
    let (n, pct) = count("antialiasing-on", "antialiasing-off-small", &options);
    assert_eq!(n, 417);
    assert!(near(pct, 1.0425, 0.01), "{pct}");
}

#[test]
fn counts_the_same_with_a_mask_or_without() {
    let mask = Options {
        output: Output::Mask,
        ..Options::default()
    };
    let overlay = Options {
        output: Output::Overlay(0.5),
        ..Options::default()
    };
    let plain = count("orange", "orange_changed", &Options::default());
    assert_eq!(count("orange", "orange_changed", &mask), plain);
    assert_eq!(count("orange", "orange_changed", &overlay), plain);
}

/// The saved diff picture and ours have no pixel between them that differs.
fn draws_as_saved(expected: &str, options: &Options) {
    let ours = compare(&load("orange"), &load("orange_changed"), options).output;
    // Through PNG and back, as the saved one went.
    let ours = decode_png(&encode_png(&ours)).unwrap();
    let d = compare(&load(expected), &ours, &Options::default());
    assert_eq!((d.count, d.percentage), (0, 0.0));
}

#[test]
fn draws_the_changed_pixels_over_the_old_picture() {
    draws_as_saved("orange_diff", &Options::default());
}

#[test]
fn draws_changed_pixels_in_the_colour_asked_for() {
    let green = Options {
        diff_pixel: 0xFF00_FF00,
        ..Options::default()
    };
    draws_as_saved("orange_diff_green", &green);
}

#[test]
fn reads_different_encodings_of_transparency_as_the_same() {
    assert_eq!(
        count("extreme-alpha", "extreme-alpha-1", &Options::default()).0,
        0
    );
}

#[test]
fn counts_every_visible_pixel_outside_the_shared_part() {
    for (a, b) in [("white4x4", "purple8x8"), ("purple8x8", "white4x4")] {
        let (n, pct) = count(a, b, &Options::default());
        assert_eq!(n, 64);
        assert!(near(pct, 100.0, 0.001), "{pct}");
    }
}

/// A wide picture against a tall one, the same where they overlap: what each has outside the
/// other counts, and its transparent pixels don't.
#[test]
fn leaves_out_transparent_pixels_outside_the_shared_part() {
    const BLUE: u32 = 0xFFFF_0000;
    let mut wide = Image {
        width: 6,
        height: 2,
        data: vec![BLUE; 12],
    };
    let tall = Image {
        width: 2,
        height: 6,
        data: vec![BLUE; 12],
    };
    let count = |a: &Image, b: &Image| compare(a, b, &Options::default()).count;
    assert_eq!((count(&wide, &tall), count(&tall, &wide)), (16, 16));
    wide.data[4..6].fill(0);
    assert_eq!((count(&wide, &tall), count(&tall, &wide)), (14, 14));
}

#[test]
fn draws_a_mask_transparent_but_for_the_changed_pixels() {
    let mask = Options {
        output: Output::Mask,
        ..Options::default()
    };
    let d = compare(&load("orange"), &load("orange_changed"), &mask);
    let red = d.output.data.iter().filter(|&&p| p == 0xFF00_00FF).count();
    let clear = d.output.data.iter().filter(|&&p| p == 0).count();
    assert_eq!(red, 1366);
    assert_eq!(red + clear, d.output.data.len());
}

fn load_jpeg(name: &str) -> Image {
    let path = format!(
        "{}/tests/fixtures/pictures/{name}.jpg",
        env!("CARGO_MANIFEST_DIR")
    );
    decode(&std::fs::read(path).unwrap()).unwrap()
}

/// Decoders round some pixels a step apart: 7789 with one, 7788 with this one.
#[test]
fn finds_the_difference_between_two_jpegs() {
    let d = compare(
        &load_jpeg("tiger"),
        &load_jpeg("tiger-2"),
        &Options::default(),
    );
    assert!(d.count.abs_diff(7789) <= 4, "{}", d.count);
}
