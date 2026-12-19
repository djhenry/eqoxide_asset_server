use super::{Q16PreviewRegion, TileImages, MAX_TEXTURE_DIMENSION};
use std::collections::{BTreeMap, BTreeSet};

type Edge = ([i32; 2], [i32; 2]);

pub(super) fn plan(tiles: &BTreeMap<[i32; 2], TileImages>, side: u32) -> Vec<Q16PreviewRegion> {
    let mut compatible = BTreeSet::new();
    for (&coordinate, tile) in tiles {
        for axis in 0..2 {
            let mut neighbor = coordinate;
            let Some(next) = coordinate[axis].checked_add(1) else {
                continue;
            };
            neighbor[axis] = next;
            if let Some(peer) = tiles.get(&neighbor) {
                if matching_edge(tile, peer, axis, side) {
                    compatible.insert((coordinate, neighbor));
                }
            }
        }
    }

    let mut remaining: BTreeSet<_> = tiles.keys().copied().collect();
    let max_tiles_per_axis = ((MAX_TEXTURE_DIMENSION - 1) / (side - 1)) as i32;
    let mut groups = Vec::new();
    while let Some(&min) = remaining.first() {
        let max = largest_group(min, &remaining, &compatible, max_tiles_per_axis);
        for x in min[0]..=max[0] {
            for y in min[1]..=max[1] {
                remaining.remove(&[x, y]);
            }
        }
        groups.push(Q16PreviewRegion { min, max });
    }
    groups
}

fn matching_edge(first: &TileImages, second: &TileImages, axis: usize, side: u32) -> bool {
    (0..side).all(|along| {
        let (a, b) = if axis == 0 {
            ((side - 1, along), (0, along))
        } else {
            ((along, side - 1), (along, 0))
        };
        first.color.get_pixel(a.0, a.1) == second.color.get_pixel(b.0, b.1)
            && first.normal.as_ref().map(|image| image.get_pixel(a.0, a.1))
                == second
                    .normal
                    .as_ref()
                    .map(|image| image.get_pixel(b.0, b.1))
    })
}

fn largest_group(
    min: [i32; 2],
    remaining: &BTreeSet<[i32; 2]>,
    compatible: &BTreeSet<Edge>,
    max_tiles_per_axis: i32,
) -> [i32; 2] {
    let [left, bottom] = min;
    let limit = (remaining.len() as i32).min(max_tiles_per_axis);
    let mut best = min;
    let mut best_area = 1;
    let mut width_limit = limit;
    // Each added row can narrow the rectangle. Its shared edges must
    // agree with its left neighbor and the row already below it.
    for row in 0..limit {
        let Some(y) = bottom.checked_add(row) else {
            break;
        };
        let mut width = 0;
        for column in 0..width_limit {
            let Some(x) = left.checked_add(column) else {
                break;
            };
            let coordinate = [x, y];
            if !remaining.contains(&coordinate)
                || (column > 0 && !compatible.contains(&([x - 1, y], coordinate)))
                || (row > 0 && !compatible.contains(&([x, y - 1], coordinate)))
            {
                break;
            }
            width += 1;
        }
        if width == 0 {
            break;
        }
        width_limit = width;
        let area = width * (row + 1);
        // Keep the wider rectangle when areas tie.
        if area > best_area {
            best_area = area;
            best = [left + (width - 1), y];
        }
    }
    best
}
