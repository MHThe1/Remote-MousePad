//! Turning captured pixels into NV12 (full-size brightness, quarter-size colour), the format
//! video encoders take, scaling down on the way. BT.709, limited range, like HD video.

/// Captured pixels, 4 bytes each, top row first.
pub struct Pixels<'a> {
    pub data: &'a [u8],
    pub width: usize,
    pub height: usize,
    /// Bytes from one row to the next.
    pub stride: usize,
    pub order: Order,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Order {
    Bgra,
    Rgba,
}

#[derive(Clone)]
pub struct Nv12 {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

impl Nv12 {
    /// `width` and `height` must be even.
    pub fn new(width: usize, height: usize) -> Self {
        Self { width, height, data: vec![0; width * height * 3 / 2] }
    }
}

/// The video size for a screen: at most `max_width` wide, same shape, even numbers.
pub fn video_size(width: usize, height: usize, max_width: usize) -> (usize, usize) {
    let w = width.min(max_width);
    let h = (height * w + width / 2) / width.max(1);
    ((w & !1).max(2), (h & !1).max(2))
}

const THREADS: usize = 4;

pub fn convert(src: &Pixels, dst: &mut Nv12) {
    let (w, h) = (dst.width, dst.height);
    let (luma, chroma) = dst.data.split_at_mut(w * h);
    // Bands of whole row pairs, one per thread.
    let band = (h / 2).div_ceil(THREADS) * 2;
    let columns = (src.width != w).then(|| Columns::new(src.width, w));
    std::thread::scope(|scope| {
        let bands = luma.chunks_mut(band * w).zip(chroma.chunks_mut(band / 2 * w));
        for (i, (luma, chroma)) in bands.enumerate() {
            let columns = columns.as_ref();
            scope.spawn(move || match src.order {
                Order::Bgra => convert_band::<2, 0>(src, h, i * band, w, columns, luma, chroma),
                Order::Rgba => convert_band::<0, 2>(src, h, i * band, w, columns, luma, chroma),
            });
        }
    });
}

/// For each output column: the source column to its left, and how far (0-255) towards the next.
struct Columns(Vec<(u32, u32)>);

impl Columns {
    fn new(from: usize, to: usize) -> Self {
        Self((0..to).map(|x| position(x, from, to)).collect())
    }
}

/// Where the centre of output pixel `i` falls in the source.
fn position(i: usize, from: usize, to: usize) -> (u32, u32) {
    let p = (((2 * i + 1) * from * 256) / (2 * to)).saturating_sub(128);
    let index = (p / 256).min(from - 1);
    let fraction = if index + 1 < from { p % 256 } else { 0 };
    (index as u32, fraction as u32)
}

fn convert_band<const R: usize, const B: usize>(
    src: &Pixels,
    height: usize,
    first_row: usize,
    w: usize,
    columns: Option<&Columns>,
    luma: &mut [u8],
    chroma: &mut [u8],
) {
    let source_row = |y: usize| &src.data[y * src.stride..y * src.stride + src.width * 4];
    let mut blended = vec![0u8; src.width * 4];
    let mut scaled = [vec![0u8; w * 4], vec![0u8; w * 4]];

    for (pair, (luma, chroma)) in
        luma.chunks_exact_mut(w * 2).zip(chroma.chunks_exact_mut(w)).enumerate()
    {
        let y = first_row + pair * 2;
        let rows: [&[u8]; 2] = match columns {
            None if src.height == height => [source_row(y), source_row(y + 1)],
            _ => {
                for (k, out) in scaled.iter_mut().enumerate() {
                    let (top, fraction) = position(y + k, src.height, height);
                    let row = if fraction == 0 {
                        source_row(top as usize)
                    } else {
                        let below = source_row(top as usize + 1);
                        blend_rows(source_row(top as usize), below, fraction, &mut blended);
                        &blended
                    };
                    match columns {
                        Some(columns) => scale_row(row, columns, out),
                        None => out.copy_from_slice(row),
                    }
                }
                [&scaled[0], &scaled[1]]
            }
        };
        let (luma0, luma1) = luma.split_at_mut(w);
        luma_row::<R, B>(rows[0], luma0);
        luma_row::<R, B>(rows[1], luma1);
        chroma_row::<R, B>(rows[0], rows[1], chroma);
    }
}

fn blend_rows(a: &[u8], b: &[u8], fraction: u32, out: &mut [u8]) {
    let f = fraction as u16;
    for ((o, &a), &b) in out.iter_mut().zip(a).zip(b) {
        *o = ((u16::from(a) * (256 - f) + u16::from(b) * f) >> 8) as u8;
    }
}

fn scale_row(row: &[u8], columns: &Columns, out: &mut [u8]) {
    for (o, &(x, f)) in out.chunks_exact_mut(4).zip(&columns.0) {
        let at = x as usize * 4;
        let a = &row[at..at + 4];
        let b = if f == 0 { a } else { &row[at + 4..at + 8] };
        for c in 0..3 {
            o[c] = ((u32::from(a[c]) * (256 - f) + u32::from(b[c]) * f) >> 8) as u8;
        }
    }
}

fn luma_row<const R: usize, const B: usize>(row: &[u8], out: &mut [u8]) {
    for (o, p) in out.iter_mut().zip(row.chunks_exact(4)) {
        let (r, g, b) = (u32::from(p[R]), u32::from(p[1]), u32::from(p[B]));
        *o = ((r * 11966 + g * 40254 + b * 4064 + (16 << 16) + (1 << 15)) >> 16) as u8;
    }
}

fn chroma_row<const R: usize, const B: usize>(top: &[u8], bottom: &[u8], out: &mut [u8]) {
    let pairs = top.chunks_exact(8).zip(bottom.chunks_exact(8));
    for (o, (t, u)) in out.chunks_exact_mut(2).zip(pairs) {
        // Sums of four pixels, so the results are 4 times too big: shift by 18, not 16.
        let sum = |c: usize| i32::from(t[c]) + i32::from(t[c + 4]) + i32::from(u[c]) + i32::from(u[c + 4]);
        let (r, g, b) = (sum(R), sum(1), sum(B));
        let offset = (128 << 18) + (1 << 17);
        o[0] = ((-6596 * r - 22189 * g + 28785 * b + offset) >> 18) as u8;
        o[1] = ((28785 * r - 26145 * g - 2640 * b + offset) >> 18) as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(width: usize, height: usize, pixel: [u8; 4], order: Order) -> Nv12 {
        let data = pixel.repeat(width * height);
        let mut out = Nv12::new(width, height);
        convert(&Pixels { data: &data, width, height, stride: width * 4, order }, &mut out);
        out
    }

    fn yuv(frame: &Nv12) -> (u8, u8, u8) {
        let chroma = frame.width * frame.height;
        (frame.data[0], frame.data[chroma], frame.data[chroma + 1])
    }

    #[test]
    fn colours_match_the_bt709_reference_values() {
        // (RGB, Y, Cb, Cr) for BT.709 limited range.
        for (rgb, expected) in [
            ([0, 0, 0], (16, 128, 128)),
            ([255, 255, 255], (235, 128, 128)),
            ([255, 0, 0], (63, 102, 240)),
            ([0, 255, 0], (173, 42, 26)),
            ([0, 0, 255], (32, 240, 118)),
        ] {
            let [r, g, b] = rgb;
            for got in [
                yuv(&solid(16, 16, [r, g, b, 255], Order::Rgba)),
                yuv(&solid(16, 16, [b, g, r, 255], Order::Bgra)),
            ] {
                let near = |a: u8, b: u8| a.abs_diff(b) <= 1;
                assert!(
                    near(got.0, expected.0) && near(got.1, expected.1) && near(got.2, expected.2),
                    "{rgb:?}: {got:?} instead of {expected:?}"
                );
            }
        }
    }

    #[test]
    fn rows_are_read_with_their_stride_and_land_in_order() {
        // Row y has brightness 10*y; 8 bytes of rubbish pad each row.
        let (w, h) = (4, 20);
        let mut data = Vec::new();
        for y in 0..h {
            data.extend([(10 * y) as u8; 16]);
            data.extend([255u8; 8]);
        }
        let mut out = Nv12::new(w, h);
        convert(&Pixels { data: &data, width: w, height: h, stride: 24, order: Order::Bgra }, &mut out);
        let column: Vec<u8> = (0..h).map(|y| out.data[y * w]).collect();
        assert!(column.windows(2).all(|p| p[0] < p[1]), "{column:?}");
    }

    #[test]
    fn halving_the_size_averages_neighbours() {
        // Black and white columns become an even grey.
        let row: Vec<u8> = (0..16).flat_map(|x| [if x % 2 == 0 { 0 } else { 255 }; 4]).collect();
        let data = row.repeat(16);
        let mut out = Nv12::new(8, 8);
        convert(&Pixels { data: &data, width: 16, height: 16, stride: 64, order: Order::Bgra }, &mut out);
        assert!(out.data[..64].iter().all(|y| y.abs_diff(125) <= 1), "{:?}", &out.data[..8]);
    }

    #[test]
    fn video_sizes_keep_the_shape_and_are_even() {
        assert_eq!(video_size(1920, 1080, 1920), (1920, 1080));
        assert_eq!(video_size(2560, 1440, 1920), (1920, 1080));
        assert_eq!(video_size(1366, 768, 1280), (1280, 720));
        assert_eq!(video_size(1366, 767, 4096), (1366, 766));
        assert_eq!(video_size(1080, 1920, 1920), (1080, 1920));
    }
}
