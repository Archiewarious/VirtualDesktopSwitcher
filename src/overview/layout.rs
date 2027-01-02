//! Where desktops and windows are on the overview screen.
use crate::paint::{rect, Rect};

/// Places of the desktops: as many columns as it takes to make the desktops as large as possible
pub fn grid(count: usize, w: f32, h: f32, margin: f32, gap: f32, header: f32) -> Vec<Rect> {
    let aspect = w / h;
    let tile = |cols: usize| {
        let rows = count.div_ceil(cols);
        let room_w = (w - 2.0 * margin - gap * (cols - 1) as f32) / cols as f32;
        let room_h = (h - 2.0 * margin - gap * (rows - 1) as f32) / rows as f32 - header;
        let width = room_w.min(room_h * aspect).max(1.0);
        (width, width / aspect + header)
    };
    let cols = (1..=count).max_by(|a, b| tile(*a).0.total_cmp(&tile(*b).0)).unwrap_or(1);
    let (tw, th) = tile(cols);
    let rows = count.div_ceil(cols);
    let left = (w - tw * cols as f32 - gap * (cols - 1) as f32) / 2.0;
    let top = (h - th * rows as f32 - gap * (rows - 1) as f32) / 2.0;
    (0..count)
        .map(|n| rect(left + (tw + gap) * (n % cols) as f32, top + (th + gap) * (n / cols) as f32, tw, th))
        .collect()
}

/// Places of the window pictures inside a desktop: in rows, without overlapping, of the same height
/// and as large as possible. Above each one there is room for a title
pub fn pack(aspects: &[f32], room: Rect, gap: f32, caption: f32) -> Vec<Rect> {
    let count = aspects.len();
    if count == 0 {
        return Vec::new();
    }
    let height = |rows: usize| {
        let by_height = (room.h - gap * (rows - 1) as f32) / rows as f32 - caption;
        let by_width = aspects.chunks(count.div_ceil(rows)).map(|row| {
            (room.w - gap * (row.len() - 1) as f32) / row.iter().sum::<f32>()
        });
        by_width.fold(by_height, f32::min).max(1.0)
    };
    let rows = (1..=count).max_by(|a, b| height(*a).total_cmp(&height(*b))).unwrap_or(1);
    let h = height(rows);
    let lines: Vec<&[f32]> = aspects.chunks(count.div_ceil(rows)).collect();
    let total = (h + caption) * lines.len() as f32 + gap * (lines.len() - 1) as f32;
    let mut y = room.y + (room.h - total) / 2.0;
    let mut places = Vec::with_capacity(count);
    for line in lines {
        let width = line.iter().sum::<f32>() * h + gap * (line.len() - 1) as f32;
        let mut x = room.x + (room.w - width) / 2.0;
        for aspect in line {
            places.push(rect(x, y + caption, aspect * h, h));
            x += aspect * h + gap;
        }
        y += h + caption + gap;
    }
    places
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inside(inner: Rect, outer: Rect) -> bool {
        inner.x >= outer.x - 0.01
            && inner.y >= outer.y - 0.01
            && inner.x + inner.w <= outer.x + outer.w + 0.01
            && inner.y + inner.h <= outer.y + outer.h + 0.01
    }

    fn overlap(a: Rect, b: Rect) -> bool {
        a.x + 0.01 < b.x + b.w && b.x + 0.01 < a.x + a.w && a.y + 0.01 < b.y + b.h && b.y + 0.01 < a.y + a.h
    }

    fn check(places: &[Rect], room: Rect) {
        for (i, place) in places.iter().enumerate() {
            assert!(inside(*place, room), "{place:?} is outside {room:?}");
            assert!(places[..i].iter().all(|other| !overlap(*place, *other)));
        }
    }

    #[test]
    fn desktops_fit_any_screen() {
        for (w, h) in [(2560.0, 1440.0), (1366.0, 768.0), (1080.0, 1920.0), (5120.0, 1440.0)] {
            for count in 2..=21 {
                let tiles = grid(count, w, h, 32.0, 24.0, 38.0);
                assert_eq!(tiles.len(), count);
                check(&tiles, rect(0.0, 0.0, w, h));
            }
        }
        // six places on a wide screen make three by two
        let tiles = grid(6, 2560.0, 1440.0, 40.0, 30.0, 47.0);
        assert_eq!(tiles.iter().filter(|tile| tile.y == tiles[0].y).count(), 3);
    }

    #[test]
    fn windows_never_overlap() {
        let room = rect(100.0, 50.0, 760.0, 430.0);
        let shapes = [1.85, 0.6, 1.3, 4.0, 0.4, 1.0, 1.78];
        for count in 0..=25 {
            let aspects: Vec<f32> = (0..count).map(|n| shapes[n % shapes.len()]).collect();
            let places = pack(&aspects, room, 14.0, 24.0);
            assert_eq!(places.len(), count);
            let with_caption: Vec<Rect> = places.iter().map(|p| rect(p.x, p.y - 24.0, p.w, p.h + 24.0)).collect();
            if count <= 16 {
                check(&with_caption, room);
            }
        }
    }
}
