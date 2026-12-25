use super::frame::{Area, Frame};

pub const MAX_COLORS: usize = 256;
const BAND: usize = 6;
const LEVELS: usize = 101;
const COARSE_STEP: usize = 4;
const COARSE_LEVELS: usize = LEVELS.div_ceil(COARSE_STEP);

type Color = [u8; 3];

struct Indexed {
    palette: Vec<Color>,
    pixels: Vec<u8>,
}

#[derive(Clone, Copy)]
struct Bucket {
    key: usize,
    count: u64,
    sum: [u64; 3],
}

impl Bucket {
    fn channel(&self, axis: usize) -> u64 {
        self.sum[axis] / self.count
    }
}

fn percent(value: u8) -> u8 {
    ((u16::from(value) * 100 + 127) / 255) as u8
}

fn colors<'a>(frame: &'a Frame, area: &'a Area) -> impl Iterator<Item = Color> + 'a {
    let levels: [u8; 256] = std::array::from_fn(|value| percent(value as u8));
    (0..area.height).flat_map(move |offset| {
        frame
            .line(area, offset)
            .as_chunks::<3>()
            .0
            .iter()
            .map(move |c| [levels[usize::from(c[0])], levels[usize::from(c[1])], levels[usize::from(c[2])]])
    })
}

fn exact(frame: &Frame, area: &Area) -> Option<Indexed> {
    let mut slots = vec![0u16; LEVELS * LEVELS * LEVELS];
    let mut palette = Vec::new();
    let mut pixels = Vec::with_capacity(area.width * area.height);
    for color in colors(frame, area) {
        let [r, g, b] = color.map(usize::from);
        let slot = &mut slots[(r * LEVELS + g) * LEVELS + b];
        if *slot == 0 {
            if palette.len() == MAX_COLORS {
                return None;
            }
            palette.push(color);
            *slot = palette.len() as u16;
        }
        pixels.push((*slot - 1) as u8);
    }
    Some(Indexed { palette, pixels })
}

fn coarse_key(color: Color) -> usize {
    let [r, g, b] = color.map(|level| usize::from(level) / COARSE_STEP);
    (r * COARSE_LEVELS + g) * COARSE_LEVELS + b
}

fn widest_axis(buckets: &[Bucket]) -> (u64, usize) {
    (0..3)
        .map(|axis| {
            let levels = || buckets.iter().map(|bucket| bucket.channel(axis));
            (levels().max().unwrap_or(0) - levels().min().unwrap_or(0), axis)
        })
        .max()
        .unwrap_or((0, 0))
}

fn median_split(mut buckets: Vec<Bucket>) -> (Vec<Bucket>, Vec<Bucket>) {
    let (_, axis) = widest_axis(&buckets);
    buckets.sort_unstable_by_key(|bucket| (bucket.channel(axis), bucket.key));
    let half = buckets.iter().map(|bucket| bucket.count).sum::<u64>() / 2;
    let mut seen = 0;
    let middle = buckets.iter().position(|bucket| {
        seen += bucket.count;
        seen > half
    });
    let upper = buckets.split_off(middle.unwrap_or(0).clamp(1, buckets.len() - 1));
    (buckets, upper)
}

fn adaptive(frame: &Frame, area: &Area) -> Indexed {
    let mut buckets: Vec<Bucket> =
        (0..COARSE_LEVELS * COARSE_LEVELS * COARSE_LEVELS).map(|key| Bucket { key, count: 0, sum: [0; 3] }).collect();
    for color in colors(frame, area) {
        let bucket = &mut buckets[coarse_key(color)];
        bucket.count += 1;
        for (sum, level) in bucket.sum.iter_mut().zip(color) {
            *sum += u64::from(level);
        }
    }
    buckets.retain(|bucket| bucket.count > 0);
    let weight = |group: &[Bucket]| match group.len() {
        1 => 0,
        _ => widest_axis(group).0.max(1) * group.iter().map(|bucket| bucket.count).sum::<u64>(),
    };
    let mut groups = vec![(weight(&buckets), buckets)];
    while groups.len() < MAX_COLORS {
        let Some(at) = (0..groups.len()).max_by_key(|&at| groups[at].0).filter(|&at| groups[at].0 > 0) else { break };
        let (lower, upper) = median_split(groups.swap_remove(at).1);
        groups.push((weight(&lower), lower));
        groups.push((weight(&upper), upper));
    }
    let mut slots = vec![0u8; COARSE_LEVELS * COARSE_LEVELS * COARSE_LEVELS];
    let mut palette = Vec::with_capacity(groups.len());
    for (slot, (_, group)) in groups.iter().enumerate() {
        let count: u64 = group.iter().map(|bucket| bucket.count).sum();
        palette.push([0, 1, 2].map(|axis| ((group.iter().map(|bucket| bucket.sum[axis]).sum::<u64>() + count / 2) / count) as u8));
        for bucket in group {
            slots[bucket.key] = slot as u8;
        }
    }
    let pixels = colors(frame, area).map(|color| slots[coarse_key(color)]).collect();
    Indexed { palette, pixels }
}

fn push_run(out: &mut String, bits: u8, count: usize) {
    let symbol = char::from(b'?' + bits);
    if count > 3 {
        out.push('!');
        out.push_str(&count.to_string());
        out.push(symbol);
    } else {
        out.extend(std::iter::repeat_n(symbol, count));
    }
}

fn push_runs(out: &mut String, columns: &[u8]) {
    let mut start = 0;
    for at in 1..=columns.len() {
        if at == columns.len() || columns[at] != columns[start] {
            push_run(out, columns[start], at - start);
            start = at;
        }
    }
}

pub fn encode(frame: &Frame, area: &Area) -> String {
    let Indexed { palette, pixels } = exact(frame, area).unwrap_or_else(|| adaptive(frame, area));
    let width = area.width;
    let mut out = format!("\x1bP0;1;0q\"1;1;{width};{}", area.height);
    for (slot, [r, g, b]) in palette.iter().enumerate() {
        out.push_str(&format!("#{slot};2;{r};{g};{b}"));
    }
    let mut columns = vec![0u8; palette.len() * width];
    let mut ends = vec![0usize; palette.len()];
    for (index, band) in pixels.chunks(BAND * width).enumerate() {
        if index > 0 {
            out.push('-');
        }
        for (line, row) in band.chunks(width).enumerate() {
            for (x, &slot) in row.iter().enumerate() {
                let slot = usize::from(slot);
                columns[slot * width + x] |= 1 << line;
                ends[slot] = ends[slot].max(x + 1);
            }
        }
        let mut first = true;
        for (slot, end) in ends.iter_mut().enumerate().filter(|(_, end)| **end > 0) {
            if !std::mem::take(&mut first) {
                out.push('$');
            }
            out.push_str(&format!("#{slot}"));
            let used = &mut columns[slot * width..slot * width + *end];
            push_runs(&mut out, used);
            used.fill(0);
            *end = 0;
        }
    }
    out.push_str("\x1b\\");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [u8; 3] = [255, 0, 0];
    const BLUE: [u8; 3] = [0, 0, 255];
    const WHITE: [u8; 3] = [255; 3];

    fn frame(width: usize, pixels: &[[u8; 3]]) -> Frame {
        Frame { width, height: pixels.len() / width, rgb: pixels.concat(), color_chunks: Vec::new() }
    }

    fn encoded(frame: &Frame) -> String {
        encode(frame, &frame.whole(1, 1))
    }

    #[test]
    fn small_images_encode_to_exact_bytes() {
        assert_eq!(encoded(&frame(1, &[RED])), "\x1bP0;1;0q\"1;1;1;1#0;2;100;0;0#0@\x1b\\");
        assert_eq!(encoded(&frame(2, &[RED, BLUE, BLUE, RED])), "\x1bP0;1;0q\"1;1;2;2#0;2;100;0;0#1;2;0;0;100#0@A$#1A@\x1b\\");
    }

    #[test]
    fn long_runs_are_counted_and_short_ones_are_spelled_out() {
        assert_eq!(encoded(&frame(10, &[WHITE; 60])), "\x1bP0;1;0q\"1;1;10;6#0;2;100;100;100#0!10~\x1b\\");
        assert_eq!(encoded(&frame(3, &[WHITE; 18])), "\x1bP0;1;0q\"1;1;3;6#0;2;100;100;100#0~~~\x1b\\");
    }

    #[test]
    fn bands_break_every_six_rows_and_leave_missing_rows_clear() {
        let mut pixels = vec![RED; 6];
        pixels.extend([BLUE, BLUE]);
        assert_eq!(encoded(&frame(1, &pixels)), "\x1bP0;1;0q\"1;1;1;8#0;2;100;0;0#1;2;0;0;100#0~-#1B\x1b\\");
    }

    #[test]
    fn only_the_requested_area_is_encoded() {
        let whole = frame(3, &[RED, RED, RED, RED, BLUE, BLUE, RED, BLUE, BLUE]);
        let area = Area { col: 0, row: 0, cols: 1, rows: 1, x: 1, y: 1, width: 2, height: 2 };
        assert_eq!(encode(&whole, &area), "\x1bP0;1;0q\"1;1;2;2#0;2;0;0;100#0BB\x1b\\");
    }

    #[test]
    fn many_colors_are_reduced_to_a_close_palette() {
        let pixels: Vec<[u8; 3]> = (0..128 * 128).map(|at| [(at % 128 * 2) as u8, (at / 128 * 2) as u8, 128]).collect();
        let image = frame(128, &pixels);
        let area = image.whole(1, 1);
        assert!(exact(&image, &area).is_none());
        let Indexed { palette, pixels } = adaptive(&image, &area);
        assert_eq!(palette.len(), MAX_COLORS);
        let worst = colors(&image, &area)
            .zip(pixels)
            .map(|(color, slot)| color.iter().zip(palette[usize::from(slot)]).map(|(a, b)| a.abs_diff(b)).max().unwrap_or(0))
            .max();
        assert!(worst <= Some(6), "{worst:?}");
    }

    #[test]
    fn a_dominant_color_survives_the_reduction() {
        let mut pixels = vec![[247, 243, 238]; 40_000];
        pixels.extend((0..20_000u32).map(|at| [(at % 251) as u8, (at % 241) as u8, (at % 239) as u8]));
        let image = frame(200, &pixels);
        let Indexed { palette, pixels } = adaptive(&image, &image.whole(1, 1));
        let background = palette[usize::from(pixels[0])];
        assert!(background.iter().zip([97, 95, 93]).all(|(a, b)| a.abs_diff(b) <= 1), "{background:?}");
    }
}
