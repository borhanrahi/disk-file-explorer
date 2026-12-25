//! Squarified treemap layout (Bruls, Huizing, van Wijk): tile a rectangle with
//! children sized by their share while keeping each cell close to a square.
//! Pure geometry, so the analyzer can lay out hundreds of cells per frame.

/// One laid-out cell: the child's index and its rectangle in the parent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TreemapRect {
    pub index: usize,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Lay `sizes` out inside `width` x `height`, largest first. Zero sizes are
/// dropped and the returned rectangles tile the whole area.
pub fn squarify(sizes: &[u64], width: f32, height: f32) -> Vec<TreemapRect> {
    if width <= 0.0 || height <= 0.0 {
        return Vec::new();
    }
    let mut order: Vec<usize> = (0..sizes.len()).filter(|index| sizes[*index] > 0).collect();
    order.sort_by(|a, b| sizes[*b].cmp(&sizes[*a]));
    let total: u128 = order.iter().map(|index| sizes[*index] as u128).sum();
    if total == 0 {
        return Vec::new();
    }
    let scale = (f64::from(width) * f64::from(height)) / total as f64;
    let areas: Vec<f64> = order
        .iter()
        .map(|index| sizes[*index] as f64 * scale)
        .collect();
    let mut out = Vec::with_capacity(order.len());
    let mut rect = Rect {
        x: 0.0,
        y: 0.0,
        w: f64::from(width),
        h: f64::from(height),
    };
    let mut start = 0;
    while start < order.len() {
        let side = rect.w.min(rect.h);
        let mut end = start + 1;
        let mut worst = worst_ratio(&areas[start..end], side);
        while end < order.len() {
            let candidate = worst_ratio(&areas[start..=end], side);
            if candidate > worst {
                break;
            }
            worst = candidate;
            end += 1;
        }
        layout_row(&mut rect, &mut out, &order, &areas, start, end);
        start = end;
    }
    out
}

struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// The worst width/height ratio in a row laid along `side`.
fn worst_ratio(areas: &[f64], side: f64) -> f64 {
    let sum: f64 = areas.iter().sum();
    if sum <= 0.0 || side <= 0.0 {
        return f64::MAX;
    }
    let min = areas.iter().cloned().fold(f64::MAX, f64::min).max(1e-9);
    let max = areas.iter().cloned().fold(0.0, f64::max);
    (side * side * max / (sum * sum)).max(sum * sum / (side * side * min))
}

fn layout_row(
    rect: &mut Rect,
    out: &mut Vec<TreemapRect>,
    order: &[usize],
    areas: &[f64],
    start: usize,
    end: usize,
) {
    let row_sum: f64 = areas[start..end].iter().sum();
    if rect.w >= rect.h {
        // The shorter side is the height: a vertical strip, items stacked down.
        let thickness = (row_sum / rect.h).min(rect.w).max(0.0);
        let mut y = rect.y;
        for position in start..end {
            let height = if position + 1 == end {
                (rect.y + rect.h - y).max(0.0)
            } else {
                (areas[position] / thickness).min(rect.y + rect.h - y)
            };
            out.push(TreemapRect {
                index: order[position],
                x: rect.x as f32,
                y: y as f32,
                w: thickness as f32,
                h: height as f32,
            });
            y += height;
        }
        rect.x += thickness;
        rect.w = (rect.w - thickness).max(0.0);
    } else {
        // Wider than tall: a horizontal strip, items laid left to right.
        let thickness = (row_sum / rect.w).min(rect.h).max(0.0);
        let mut x = rect.x;
        for position in start..end {
            let width = if position + 1 == end {
                (rect.x + rect.w - x).max(0.0)
            } else {
                (areas[position] / thickness).min(rect.x + rect.w - x)
            };
            out.push(TreemapRect {
                index: order[position],
                x: x as f32,
                y: rect.y as f32,
                w: width as f32,
                h: thickness as f32,
            });
            x += width;
        }
        rect.y += thickness;
        rect.h = (rect.h - thickness).max(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_or_degenerate_input_has_no_cells() {
        assert!(squarify(&[], 100.0, 100.0).is_empty());
        assert!(squarify(&[0, 0], 100.0, 100.0).is_empty());
        assert!(squarify(&[5], 0.0, 100.0).is_empty());
    }

    #[test]
    fn one_child_fills_the_whole_rectangle() {
        let cells = squarify(&[42], 200.0, 120.0);
        assert_eq!(cells.len(), 1);
        assert!((cells[0].x - 0.0).abs() < 0.01);
        assert!((cells[0].w - 200.0).abs() < 0.01);
        assert!((cells[0].h - 120.0).abs() < 0.01);
    }

    #[test]
    fn cells_tile_the_area_and_keep_their_proportions() {
        let sizes = [50u64, 30, 20];
        let cells = squarify(&sizes, 100.0, 80.0);
        assert_eq!(cells.len(), 3);
        let area: f32 = cells.iter().map(|cell| cell.w * cell.h).sum();
        assert!((area - 8000.0).abs() < 1.0, "area {area}");
        for cell in &cells {
            let share = cell.w * cell.h / 8000.0;
            let expected = sizes[cell.index] as f32 / 100.0;
            assert!(
                (share - expected).abs() < 0.01,
                "{}: {share} vs {expected}",
                cell.index
            );
            assert!(cell.x >= -0.01 && cell.y >= -0.01);
            assert!(cell.x + cell.w <= 100.01 && cell.y + cell.h <= 80.01);
        }
    }

    #[test]
    fn every_index_appears_once_and_zeros_are_dropped() {
        let cells = squarify(&[4, 0, 2, 1], 300.0, 200.0);
        let mut indices: Vec<usize> = cells.iter().map(|cell| cell.index).collect();
        indices.sort();
        assert_eq!(indices, vec![0, 2, 3]);
    }

    #[test]
    fn squarified_cells_stay_reasonably_square() {
        let sizes = [6u64, 6, 4, 3, 2, 2, 1];
        let cells = squarify(&sizes, 100.0, 100.0);
        let total: f32 = cells.iter().map(|cell| cell.w * cell.h).sum();
        let ratio = |cell: &TreemapRect| (cell.w / cell.h).max(cell.h / cell.w);
        // Small files end up as slivers, which is expected, but the bulk of
        // the area must stay close to square.
        let worst_big = cells
            .iter()
            .filter(|cell| cell.w * cell.h > total * 0.1)
            .map(ratio)
            .fold(0.0f32, f32::max);
        assert!(worst_big < 3.0, "worst big-cell aspect ratio {worst_big}");
        let worst = cells.iter().map(ratio).fold(0.0f32, f32::max);
        assert!(worst < 6.0, "worst aspect ratio {worst}");
    }

    #[test]
    fn many_equal_children_make_even_cells() {
        let sizes = [1u64; 64];
        let cells = squarify(&sizes, 400.0, 300.0);
        assert_eq!(cells.len(), 64);
        for cell in &cells {
            assert!(cell.w > 1.0 && cell.h > 1.0);
            let ratio = (cell.w / cell.h).max(cell.h / cell.w);
            assert!(ratio < 3.0, "ratio {ratio} for {:?}", (cell.w, cell.h));
        }
    }
}
