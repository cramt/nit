//! How two versions of a picture differ, pixel by pixel. A pixel differs when its YIQ colour
//! distance passes the threshold; with anti-aliasing on, a differing pixel that looks like an
//! anti-aliased edge in either picture is not counted. Pictures of different sizes are compared
//! over the part they share, and every visible pixel outside it counts as changed. PNGs and JPEGs
//! are read; the mask the page lays over a picture is written as a PNG.

// One scalar pass per pair, enough for a picture opened on demand (and capped at
// [`MAX_PIXELS`]); comparing 4 to 16 pixels at once is the step up if one feels slow.

// Pixel arithmetic: every cast below is between channel, coordinate and count types whose
// values are bounded by the image's size.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::cast_possible_wrap
)]
// The usual names (r, g, b, a; y, i, q), and exact comparisons of whole channel values.
#![allow(clippy::many_single_char_names, clippy::float_cmp)]

use std::io::Cursor;
use std::sync::{Arc, LazyLock};

/// A picture: RGBA pixels, each a little-endian `u32` (red in the low byte).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u32>,
}

impl Image {
    fn at(&self, x: u32, y: u32) -> u32 {
        self.data[(y * self.width + x) as usize]
    }
}

/// What the diff picture is drawn on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Output {
    /// A copy of the old picture.
    Copy,
    /// Transparent, so it can be laid over either picture.
    Mask,
    /// The old picture in grey, faded toward white by the factor.
    Overlay(f32),
}

#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// 0 to 1: how far apart two colours may be and still count as the same.
    pub threshold: f64,
    /// Leave out pixels that look like an anti-aliased edge.
    pub antialiasing: bool,
    pub output: Output,
    /// The colour a changed pixel is drawn in.
    pub diff_pixel: u32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            threshold: 0.1,
            antialiasing: false,
            output: Output::Copy,
            diff_pixel: RED_PIXEL,
        }
    }
}

#[derive(Debug)]
pub struct Diff {
    pub count: u32,
    /// Of the pixels in the box both pictures fit in.
    pub percentage: f64,
    /// As large as the old picture, with each changed pixel in `diff_pixel`.
    pub output: Image,
}

const RED_PIXEL: u32 = 0xFF00_00FF;
const MAX_YIQ_POSSIBLE_DELTA: f64 = 35215.0;

const YIQ_Y_R: f64 = 0.298_895_31;
const YIQ_Y_G: f64 = 0.586_622_47;
const YIQ_Y_B: f64 = 0.114_482_23;
const YIQ_I_R: f64 = 0.595_977_99;
const YIQ_I_G: f64 = -0.274_176_10;
const YIQ_I_B: f64 = -0.321_801_89;
const YIQ_Q_R: f64 = 0.211_470_17;
const YIQ_Q_G: f64 = -0.522_617_11;
const YIQ_Q_B: f64 = 0.311_146_94;
const YIQ_Y_WEIGHT: f64 = 0.5053;
const YIQ_I_WEIGHT: f64 = 0.299;
const YIQ_Q_WEIGHT: f64 = 0.1957;

// The colour distance is counted in fixed point: 12 fractional bits.
const SHIFT: u32 = 12;
const ONE: i64 = 1 << SHIFT;
const fn fixed(c: f64) -> i64 {
    (c * ONE as f64).round() as i64
}
const FY: [i64; 3] = [fixed(YIQ_Y_R), fixed(YIQ_Y_G), fixed(YIQ_Y_B)];
const FI: [i64; 3] = [fixed(YIQ_I_R), fixed(YIQ_I_G), fixed(YIQ_I_B)];
const FQ: [i64; 3] = [fixed(YIQ_Q_R), fixed(YIQ_Q_G), fixed(YIQ_Q_B)];
const FW: [i64; 3] = [
    fixed(YIQ_Y_WEIGHT),
    fixed(YIQ_I_WEIGHT),
    fixed(YIQ_Q_WEIGHT),
];

fn channels(p: u32) -> [i64; 4] {
    [p & 0xFF, (p >> 8) & 0xFF, (p >> 16) & 0xFF, p >> 24].map(i64::from)
}

/// The pixel over white, in fixed point.
fn blend_fixed(p: u32) -> [i64; 3] {
    let [r, g, b, a] = channels(p);
    let blend = |c: i64| {
        if a == 0 {
            255 << SHIFT
        } else {
            (255 << SHIFT) + (c - 255) * a * ONE / 255
        }
    };
    [blend(r), blend(g), blend(b)]
}

fn dot_fixed(c: [i64; 3], k: [i64; 3]) -> i64 {
    (c[0] * k[0] + c[1] * k[1] + c[2] * k[2]) >> SHIFT
}

/// How far apart two colours are, both over white, in fixed point.
fn color_delta(a: u32, b: u32) -> i64 {
    let (a, b) = (blend_fixed(a), blend_fixed(b));
    let y = dot_fixed(a, FY) - dot_fixed(b, FY);
    let i = dot_fixed(a, FI) - dot_fixed(b, FI);
    let q = dot_fixed(a, FQ) - dot_fixed(b, FQ);
    (y * y * FW[0] + i * i * FW[1] + q * q * FW[2]) >> (2 * SHIFT)
}

/// The pixel over white (`blendSemiTransparentPixel`).
fn blend(p: u32) -> [f64; 3] {
    let [r, g, b, a] = channels(p).map(|c| c as f64);
    if a == 0.0 {
        return [255.0; 3];
    }
    if a == 255.0 {
        return [r, g, b];
    }
    let a = a / 255.0;
    [r, g, b].map(|c| 255.0 + (c - 255.0) * a)
}

fn brightness(p: u32) -> f64 {
    let [r, g, b] = blend(p);
    r * YIQ_Y_R + g * YIQ_Y_G + b * YIQ_Y_B
}

/// Whether the pixel at (x, y) has three or more neighbours of its exact colour, counting the
/// edge of the picture as one.
fn many_same_siblings(x: u32, y: u32, width: u32, height: u32, image: &Image) -> bool {
    if x > width - 1 || y > height - 1 {
        return false;
    }
    let (x0, y0) = (x.saturating_sub(1), y.saturating_sub(1));
    let (x1, y1) = ((x + 1).min(width - 1), (y + 1).min(height - 1));
    let mut zeroes = u32::from(x == x0 || x == x1 || y == y0 || y == y1);
    let base = image.at(x, y);
    for ay in y0..=y1 {
        for ax in x0..=x1 {
            if zeroes < 3 && (x != ax || y != ay) && image.at(ax, ay) == base {
                zeroes += 1;
            }
        }
    }
    zeroes >= 3
}

/// Whether the pixel at `offset` of `base` looks anti-aliased: it sits between a darker and a
/// brighter neighbour, and one of those is part of a flat area in both pictures.
fn antialiased(offset: usize, base: &Image, comp: &Image) -> bool {
    let x = (offset % base.width as usize) as u32;
    let y = (offset / base.width as usize) as u32;
    let (x0, y0) = (x.saturating_sub(1), y.saturating_sub(1));
    let (x1, y1) = ((x + 1).min(base.width - 1), (y + 1).min(base.height - 1));
    let (mut min_delta, mut max_delta) = (0.0, 0.0);
    let (mut min_at, mut max_at) = ((0, 0), (0, 0));
    let mut zeroes = u32::from(x == x0 || x == x1 || y == y0 || y == y1);
    let color = base.at(x, y);
    for ay in y0..=y1 {
        for ax in x0..=x1 {
            if zeroes >= 3 || (x == ax && y == ay) {
                continue;
            }
            let adjacent = base.at(ax, ay);
            if adjacent == color {
                zeroes += 1;
            } else {
                let delta = brightness(color) - brightness(adjacent);
                if delta < min_delta {
                    min_delta = delta;
                    min_at = (ax, ay);
                } else if delta > max_delta {
                    max_delta = delta;
                    max_at = (ax, ay);
                }
            }
        }
    }
    if zeroes >= 3 || min_delta == 0.0 || max_delta == 0.0 {
        return false;
    }
    let flat = |(x, y): (u32, u32), image: &Image| {
        many_same_siblings(x, y, image.width, image.height, image)
    };
    (flat(min_at, base) || flat(max_at, base)) && (flat(min_at, comp) || flat(max_at, comp))
}

struct Run<'a> {
    base: &'a Image,
    comp: &'a Image,
    options: &'a Options,
    max_delta: i64,
    count: u32,
    output: Image,
}

impl Run<'_> {
    /// Counts and draws one pixel; the offsets are each picture's own.
    fn pixel(&mut self, base_offset: usize, comp_offset: usize, base: u32, comp: u32) {
        if color_delta(base, comp) <= self.max_delta {
            return;
        }
        if self.options.antialiasing
            && (antialiased(base_offset, self.base, self.comp)
                || antialiased(comp_offset, self.comp, self.base))
        {
            return;
        }
        self.mark(base_offset);
    }

    fn mark(&mut self, base_offset: usize) {
        self.count += 1;
        self.output.data[base_offset] = self.options.diff_pixel;
    }

    fn same_layout(&mut self) {
        let (base, comp) = (self.base, self.comp);
        for (offset, (&b, &c)) in base.data.iter().zip(&comp.data).enumerate() {
            if b != c {
                self.pixel(offset, offset, b, c);
            }
        }
    }

    /// The part both pictures cover is compared; a visible pixel only one of them has counts.
    /// Only the old picture's are drawn, as the diff is as large as it is.
    fn different_layouts(&mut self) {
        let (base, comp) = (self.base, self.comp);
        let visible = |p: u32| p >> 24 != 0;
        let min_height = base.height.min(comp.height);
        for y in 0..min_height {
            for x in 0..base.width {
                let base_offset = (y * base.width + x) as usize;
                let b = base.data[base_offset];
                if x >= comp.width {
                    if visible(b) {
                        self.mark(base_offset);
                    }
                } else {
                    let comp_offset = (y * comp.width + x) as usize;
                    self.pixel(base_offset, comp_offset, b, comp.data[comp_offset]);
                }
            }
            for x in base.width..comp.width {
                if visible(comp.at(x, y)) {
                    self.count += 1;
                }
            }
        }
        let base_rest = (min_height * base.width) as usize;
        for (offset, &p) in base.data.iter().enumerate().skip(base_rest) {
            if visible(p) {
                self.mark(offset);
            }
        }
        let comp_rest = (min_height * comp.width) as usize;
        self.count += comp.data[comp_rest..]
            .iter()
            .filter(|&&p| visible(p))
            .count() as u32;
    }
}

/// The picture in grey, faded toward white. The channels are read in BGR order.
fn white_overlay(image: &Image, factor: f32) -> Vec<u32> {
    let shade = (factor * 255.0) as u32;
    let (inverse, white) = (255 - shade, shade * 255);
    image
        .data
        .iter()
        .map(|&p| {
            let (r, g, b) = ((p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF);
            let luminance = (r * 19595 + g * 38469 + b * 7504) >> 16;
            let gray = (inverse * luminance + white) / 255;
            0xFF00_0000 | (gray << 16) | (gray << 8) | gray
        })
        .collect()
}

/// Compares two pictures, which may differ in size.
#[must_use]
pub fn compare(base: &Image, comp: &Image, options: &Options) -> Diff {
    let max_delta =
        (MAX_YIQ_POSSIBLE_DELTA * options.threshold * options.threshold * ONE as f64) as i64;
    let data = match options.output {
        Output::Copy => base.data.clone(),
        Output::Mask => vec![0; base.data.len()],
        Output::Overlay(factor) => white_overlay(base, factor),
    };
    let mut run = Run {
        base,
        comp,
        options,
        max_delta,
        count: 0,
        output: Image {
            width: base.width,
            height: base.height,
            data,
        },
    };
    if base.width == comp.width && base.height == comp.height {
        run.same_layout();
    } else {
        run.different_layouts();
    }
    let area = f64::from(base.width.max(comp.width)) * f64::from(base.height.max(comp.height));
    Diff {
        count: run.count,
        percentage: 100.0 * f64::from(run.count) / area,
        output: run.output,
    }
}

// ---------- PNG and JPEG in, PNG out, the comparison the page asks for, and its cache

/// Why a picture can't be compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unreadable {
    /// Neither a PNG nor a JPEG: nit reads no other format.
    Format,
    /// Larger than [`MAX_FILE_BYTES`] or [`MAX_PIXELS`].
    TooLarge,
    /// A PNG or JPEG that doesn't decode.
    Broken,
}

/// Larger files aren't read.
pub const MAX_FILE_BYTES: usize = 40 * 1024 * 1024;
/// 25 megapixels (5000 × 5000): 100 MB decoded, about a second of work at most.
pub const MAX_PIXELS: u64 = 25_000_000;
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const JPEG_SIGNATURE: &[u8] = b"\xff\xd8\xff";

/// Reads a PNG or a JPEG, told apart by their first bytes, not by the file's name.
///
/// # Errors
/// When the bytes are neither, are too large, or don't decode.
pub fn decode(bytes: &[u8]) -> Result<Image, Unreadable> {
    if bytes.starts_with(JPEG_SIGNATURE) {
        decode_jpeg(bytes)
    } else {
        decode_png(bytes)
    }
}

/// Reads a JPEG as RGBA, every pixel opaque. Decoders round apart, so a count can be off by a few
/// pixels from one made with another.
///
/// # Errors
/// When the bytes aren't a JPEG, are too large, or don't decode.
pub fn decode_jpeg(bytes: &[u8]) -> Result<Image, Unreadable> {
    use zune_jpeg::zune_core::{
        bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions,
    };
    if !bytes.starts_with(JPEG_SIGNATURE) {
        return Err(Unreadable::Format);
    }
    if bytes.len() > MAX_FILE_BYTES {
        return Err(Unreadable::TooLarge);
    }
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder.decode_headers().map_err(|_| Unreadable::Broken)?;
    let info = decoder.info().ok_or(Unreadable::Broken)?;
    let (width, height) = (u32::from(info.width), u32::from(info.height));
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(Unreadable::TooLarge);
    }
    let pixels = decoder.decode().map_err(|_| Unreadable::Broken)?;
    let data: Vec<u32> = pixels
        .as_chunks()
        .0
        .iter()
        .map(|&[r, g, b, _]| u32::from_le_bytes([r, g, b, 255]))
        .collect();
    if data.len() != (width * height) as usize {
        return Err(Unreadable::Broken);
    }
    Ok(Image {
        width,
        height,
        data,
    })
}

/// Reads a PNG as 8-bit RGBA (16 bits keep the high byte).
///
/// # Errors
/// When the bytes aren't a PNG, are too large, or don't decode.
pub fn decode_png(bytes: &[u8]) -> Result<Image, Unreadable> {
    if !bytes.starts_with(PNG_SIGNATURE) {
        return Err(Unreadable::Format);
    }
    if bytes.len() > MAX_FILE_BYTES {
        return Err(Unreadable::TooLarge);
    }
    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(bytes),
        png::Limits {
            bytes: (MAX_PIXELS as usize) * 8,
        },
    );
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|_| Unreadable::Broken)?;
    let (width, height) = reader.info().size();
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(Unreadable::TooLarge);
    }
    let (color_type, _) = reader.output_color_type();
    let line_size = reader.output_line_size(width).ok_or(Unreadable::TooLarge)?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or(Unreadable::TooLarge)?];
    if reader.info().interlaced {
        reader
            .next_frame(&mut buf)
            .map_err(|_| Unreadable::Broken)?;
    } else {
        // Row by row, so a file cut short after its last row (no end chunk) still reads.
        for line in buf.chunks_exact_mut(line_size) {
            let row = reader.next_row().map_err(|_| Unreadable::Broken)?;
            line.copy_from_slice(row.ok_or(Unreadable::Broken)?.data());
        }
    }
    let rgba = |r: u8, g: u8, b: u8, a: u8| u32::from_le_bytes([r, g, b, a]);
    let mut data = Vec::with_capacity((width * height) as usize);
    for row in buf.chunks_exact(line_size) {
        match color_type {
            png::ColorType::Rgba => {
                data.extend(
                    row.as_chunks()
                        .0
                        .iter()
                        .map(|&[r, g, b, a]| rgba(r, g, b, a)),
                );
            }
            png::ColorType::Rgb => {
                data.extend(
                    row.as_chunks()
                        .0
                        .iter()
                        .map(|&[r, g, b]| rgba(r, g, b, 255)),
                );
            }
            png::ColorType::GrayscaleAlpha => {
                data.extend(row.as_chunks().0.iter().map(|&[v, a]| rgba(v, v, v, a)));
            }
            png::ColorType::Grayscale => data.extend(row.iter().map(|&v| rgba(v, v, v, 255))),
            // `normalize_to_color8` expands a palette.
            png::ColorType::Indexed => return Err(Unreadable::Broken),
        }
    }
    if data.len() != (width * height) as usize {
        return Err(Unreadable::Broken);
    }
    Ok(Image {
        width,
        height,
        data,
    })
}

/// Writes the picture as an RGBA PNG.
#[must_use]
pub fn encode_png(image: &Image) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let bytes: Vec<u8> = image.data.iter().flat_map(|p| p.to_le_bytes()).collect();
    let written = encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&bytes));
    // Writing to memory fails only on a header the sizes above can't produce.
    if written.is_err() {
        out.clear();
    }
    out
}

/// What the page shows for a changed picture.
#[derive(Debug)]
pub struct Compared {
    pub old_size: (u32, u32),
    pub new_size: (u32, u32),
    /// Every pixel the same: only the file's bytes changed (a re-compressed PNG).
    pub identical: bool,
    pub count: u32,
    pub percentage: f64,
    /// The changed pixels in red on transparent, as large as the old picture, as a PNG.
    pub mask: Vec<u8>,
}

type Key = (gix::ObjectId, gix::ObjectId, u64, bool);
type Answer = Arc<Result<Compared, Unreadable>>;

/// The comparisons asked for lately, by both files' blob ids and the options: opening a picture
/// again, in this review or another, is not worked out again.
static COMPARED: LazyLock<moka::future::Cache<Key, Answer>> = LazyLock::new(|| {
    moka::future::Cache::builder()
        .max_capacity(64 * 1024 * 1024)
        .weigher(|_: &Key, a: &Answer| {
            a.as_ref()
                .as_ref()
                .map_or(1, |c| u32::try_from(c.mask.len()).unwrap_or(u32::MAX))
        })
        .build()
});

fn blob_id(bytes: &[u8]) -> Option<gix::ObjectId> {
    gix::objs::compute_hash(gix::hash::Kind::Sha1, gix::objs::Kind::Blob, bytes).ok()
}

fn compare_now(
    old: &[u8],
    new: &[u8],
    threshold: f64,
    antialiasing: bool,
) -> Result<Compared, Unreadable> {
    let (base, comp) = (decode(old)?, decode(new)?);
    let diff = compare(
        &base,
        &comp,
        &Options {
            threshold,
            antialiasing,
            output: Output::Mask,
            ..Options::default()
        },
    );
    Ok(Compared {
        old_size: (base.width, base.height),
        new_size: (comp.width, comp.height),
        identical: base == comp,
        count: diff.count,
        percentage: diff.percentage,
        mask: encode_png(&diff.output),
    })
}

/// Compares two versions of a picture (PNG or JPEG), off the async threads, remembering the answer.
pub async fn compare_pictures(
    old: Vec<u8>,
    new: Vec<u8>,
    threshold: f64,
    antialiasing: bool,
) -> Answer {
    let threshold = threshold.clamp(0.0, 1.0);
    let ids = blob_id(&old).zip(blob_id(&new));
    let work = async move {
        let done =
            tokio::task::spawn_blocking(move || compare_now(&old, &new, threshold, antialiasing))
                .await;
        Arc::new(done.unwrap_or(Err(Unreadable::Broken)))
    };
    match ids {
        Some((o, n)) => {
            COMPARED
                .get_with((o, n, threshold.to_bits(), antialiasing), work)
                .await
        }
        None => work.await,
    }
}
