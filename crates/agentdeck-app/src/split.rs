//! Split view: up to four consoles of a space shown at once, as columns of rows.

/// Columns, each a list of rows; every entry a "space/pane" target.
pub type Layout = Vec<Vec<String>>;

pub const MAX: usize = 4;

/// The least a column or row can be dragged to, as a share of the two beside the divider.
const LEAST: f32 = 0.15;

/// How big each console of a split is, by target: its column's weight and its own in the
/// column. One that was never resized has no entry and weighs 1.
pub type Sizes = std::collections::BTreeMap<String, [f32; 2]>;

/// The weight of each column.
pub fn col_weights(l: &Layout, s: &Sizes) -> Vec<f32> {
    l.iter()
        .map(|c| c.iter().find_map(|t| s.get(t)).map_or(1.0, |w| w[0]))
        .collect()
}

/// The weight of each row of a column.
pub fn row_weights(col: &[String], s: &Sizes) -> Vec<f32> {
    col.iter().map(|t| s.get(t).map_or(1.0, |w| w[1])).collect()
}

/// Where each part starts and how long it is, sharing `total` by weight with `gap` between.
pub fn spans(total: f32, weights: &[f32], gap: f32) -> Vec<(f32, f32)> {
    let room = (total - gap * weights.len().saturating_sub(1) as f32).max(0.0);
    let all: f32 = weights.iter().sum();
    let mut at = 0.0;
    weights
        .iter()
        .map(|w| {
            let len = room * w / all.max(f32::EPSILON);
            let span = (at, len);
            at += len + gap;
            span
        })
        .collect()
}

/// The two weights beside a divider after it moved so the first has `share` of them both.
pub fn shared(a: f32, b: f32, share: f32) -> (f32, f32) {
    let both = a + b;
    let first = both * share.clamp(LEAST, 1.0 - LEAST);
    (first, both - first)
}

pub fn set_col(l: &Layout, s: &mut Sizes, c: usize, w: f32) {
    for t in l.get(c).into_iter().flatten() {
        s.entry(t.clone()).or_insert([1.0, 1.0])[0] = w;
    }
}

pub fn set_row(s: &mut Sizes, t: &str, w: f32) {
    s.entry(t.to_string()).or_insert([1.0, 1.0])[1] = w;
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

/// Which side of a cell the pointer is nearest to (`x`, `y` in 0..1 within the cell).
pub fn side_at(x: f32, y: f32) -> Side {
    let d = [
        (x, Side::Left),
        (1.0 - x, Side::Right),
        (y, Side::Top),
        (1.0 - y, Side::Bottom),
    ];
    d.iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, s)| *s)
        .unwrap_or(Side::Right)
}

pub fn count(l: &Layout) -> usize {
    l.iter().map(|c| c.len()).sum()
}

pub fn contains(l: &Layout, t: &str) -> bool {
    l.iter().any(|c| c.iter().any(|x| x == t))
}

/// Take `t` out of the layout, dropping empty columns.
pub fn remove(l: &mut Layout, t: &str) {
    for c in l.iter_mut() {
        c.retain(|x| x != t);
    }
    l.retain(|c| !c.is_empty());
}

/// Put `t` beside the cell holding `at`. False when the layout is full or `at` is missing.
pub fn insert(l: &mut Layout, at: &str, t: &str, side: Side) -> bool {
    if at == t {
        return false;
    }
    let mut next = l.clone();
    remove(&mut next, t);
    if count(&next) >= MAX {
        return false;
    }
    let Some((c, r)) = next
        .iter()
        .enumerate()
        .find_map(|(c, col)| col.iter().position(|x| x == at).map(|r| (c, r)))
    else {
        return false;
    };
    match side {
        Side::Left => next.insert(c, vec![t.to_string()]),
        Side::Right => next.insert(c + 1, vec![t.to_string()]),
        Side::Top => next[c].insert(r, t.to_string()),
        Side::Bottom => next[c].insert(r + 1, t.to_string()),
    }
    *l = next;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_and_trims() {
        let mut l: Layout = vec![vec!["a".into()]];
        assert!(insert(&mut l, "a", "b", Side::Right));
        assert!(insert(&mut l, "b", "c", Side::Bottom));
        assert!(insert(&mut l, "a", "d", Side::Top));
        assert_eq!(l, vec![vec!["d", "a"], vec!["b", "c"]]);
        assert!(!insert(&mut l, "a", "e", Side::Left), "full at four");
        // moving one that is already in the split is fine
        assert!(insert(&mut l, "c", "d", Side::Right));
        assert_eq!(l, vec![vec!["a"], vec!["b", "c"], vec!["d"]]);
        remove(&mut l, "a");
        assert_eq!(l, vec![vec!["b", "c"], vec!["d"]]);
        assert!(!insert(&mut l, "b", "b", Side::Left));
    }

    #[test]
    fn nearest_side() {
        assert_eq!(side_at(0.1, 0.5), Side::Left);
        assert_eq!(side_at(0.9, 0.4), Side::Right);
        assert_eq!(side_at(0.5, 0.05), Side::Top);
        assert_eq!(side_at(0.45, 0.95), Side::Bottom);
    }
}

#[cfg(test)]
mod size_tests {
    use super::*;

    #[test]
    fn columns_share_the_room_by_weight() {
        let l: Layout = vec![vec!["a".into()], vec!["b".into(), "c".into()]];
        let mut s = Sizes::new();
        assert_eq!(
            spans(210.0, &col_weights(&l, &s), 10.0),
            [(0.0, 100.0), (110.0, 100.0)]
        );
        set_col(&l, &mut s, 0, 1.5);
        set_col(&l, &mut s, 1, 0.5);
        assert_eq!(
            spans(210.0, &col_weights(&l, &s), 10.0),
            [(0.0, 150.0), (160.0, 50.0)]
        );
        set_row(&mut s, "c", 3.0);
        assert_eq!(row_weights(&l[1], &s), [1.0, 3.0]);
        // a console added on top of a column doesn't change the column's width
        let mut l = l;
        l[1].insert(0, "d".into());
        assert_eq!(col_weights(&l, &s), [1.5, 0.5]);
    }

    #[test]
    fn a_divider_stops_before_a_console_disappears() {
        assert_eq!(shared(1.0, 1.0, 0.75), (1.5, 0.5));
        let (a, b) = shared(1.0, 1.0, 0.0);
        assert!(a > 0.29 && a < 0.31 && b > 1.69 && b < 1.71);
    }
}
