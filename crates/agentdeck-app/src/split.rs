//! Split view: up to four consoles of a space shown at once, as columns of rows.

/// Columns, each a list of rows; every entry a "space/pane" target.
pub type Layout = Vec<Vec<String>>;

pub const MAX: usize = 4;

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
