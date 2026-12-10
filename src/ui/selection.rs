//! A multi-selection with a focus, used for events, tracks and notes.

use crate::ui::command::{Dir, NavMode};

#[derive(Debug, Clone)]
pub struct Selection<T> {
    items: Vec<T>,
    /// Where the keyboard is; it can leave the selection (Ctrl + arrows)
    focus: Option<T>,
    /// The fixed end of a Shift selection
    anchor: Option<T>,
}

impl<T> Default for Selection<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            focus: None,
            anchor: None,
        }
    }
}

impl<T: Copy + PartialEq> Selection<T> {
    pub fn items(&self) -> &[T] {
        &self.items
    }

    pub fn iter(&self) -> std::slice::Iter<'_, T> {
        self.items.iter()
    }

    pub fn contains(&self, item: &T) -> bool {
        self.items.contains(item)
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn focus(&self) -> Option<T> {
        self.focus
    }

    /// Selects just `item`.
    pub fn only(&mut self, item: T) {
        self.items.clear();
        self.items.push(item);
        self.focus = Some(item);
        self.anchor = Some(item);
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.focus = None;
        self.anchor = None;
    }

    /// Adds `item` and puts the focus on it.
    pub fn insert(&mut self, item: T) {
        if !self.contains(&item) {
            self.items.push(item);
        }
        self.focus = Some(item);
        self.anchor = Some(item);
    }

    /// Selects these too, leaving the focus where it is.
    pub fn add_all(&mut self, items: impl IntoIterator<Item = T>) {
        for item in items {
            if !self.contains(&item) {
                self.items.push(item);
            }
        }
    }

    /// Returns true when `item` was selected.
    pub fn remove(&mut self, item: &T) -> bool {
        let before = self.items.len();
        self.items.retain(|x| x != item);
        before != self.items.len()
    }

    /// Ctrl + click.
    pub fn toggle(&mut self, item: T) {
        if self.remove(&item) {
            self.focus = Some(item);
        } else {
            self.insert(item);
        }
    }

    pub fn set_all(&mut self, items: Vec<T>) {
        self.focus = self
            .focus
            .filter(|f| items.contains(f))
            .or_else(|| items.first().copied());
        self.anchor = self.focus;
        self.items = items;
    }

    /// Forgets everything `keep` rejects (deleted things).
    pub fn retain(&mut self, keep: impl Fn(&T) -> bool) {
        self.items.retain(&keep);
        self.focus = self.focus.filter(&keep);
        self.anchor = self.anchor.filter(&keep);
    }

    /// The same selection told in other terms; what `f` cannot tell is dropped.
    pub fn map<U: Copy + PartialEq>(&self, f: impl Fn(T) -> Option<U>) -> Selection<U> {
        Selection {
            items: self.items.iter().filter_map(|x| f(*x)).collect(),
            focus: self.focus.and_then(&f),
            anchor: self.anchor.and_then(&f),
        }
    }

    /// Moves the focus to `to`; `order` lists the things in the order they are shown.
    pub fn go(&mut self, order: &[T], to: T, mode: NavMode) {
        let index = |x: T| order.iter().position(|y| *y == x);
        let Some(end) = index(to) else {
            return;
        };
        let range = |start: usize| order[start.min(end)..=start.max(end)].to_vec();
        match mode {
            NavMode::Move => self.only(to),
            NavMode::Focus => self.focus = Some(to),
            NavMode::Extend => {
                let anchor = self
                    .anchor
                    .and_then(index)
                    .or_else(|| self.focus.and_then(index))
                    .unwrap_or(end);
                self.items = range(anchor);
                self.anchor = Some(order[anchor]);
                self.focus = Some(to);
            }
            NavMode::Add => {
                let from = self.focus.and_then(index).unwrap_or(end);
                for item in range(from) {
                    if !self.contains(&item) {
                        self.items.push(item);
                    }
                }
                self.focus = Some(to);
            }
        }
    }
}

/// Where an arrow / Home / End / Page key leads from `from`. `order` is sorted by
/// position; without a focus the song cursor is the starting point.
pub fn step_target<T: Copy + PartialEq>(
    order: &[(f64, T)],
    from: Option<T>,
    dir: Dir,
    page: f64,
    cursor: f64,
) -> Option<T> {
    let last = order.len().checked_sub(1)?;
    let at = from.and_then(|f| order.iter().position(|(_, x)| *x == f));
    let nearest = |beat: f64| {
        (0..=last)
            .min_by(|&a, &b| (order[a].0 - beat).abs().total_cmp(&(order[b].0 - beat).abs()))
            .unwrap_or(0)
    };
    let index = match dir {
        Dir::Home => 0,
        Dir::End => last,
        Dir::Left | Dir::Up => match at {
            Some(i) => i.saturating_sub(1),
            None => order.iter().rposition(|(b, _)| *b < cursor).unwrap_or(0),
        },
        Dir::Right | Dir::Down => match at {
            Some(i) => (i + 1).min(last),
            None => order.iter().position(|(b, _)| *b >= cursor).unwrap_or(last),
        },
        Dir::PageUp => match at {
            Some(i) => nearest(order[i].0 - page).min(i.saturating_sub(1)),
            None => nearest(cursor - page),
        },
        Dir::PageDown => match at {
            Some(i) => nearest(order[i].0 + page).max((i + 1).min(last)),
            None => nearest(cursor + page),
        },
    };
    Some(order[index].1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORDER: [u32; 5] = [10, 11, 12, 13, 14];

    fn sorted(s: &Selection<u32>) -> Vec<u32> {
        let mut v = s.items().to_vec();
        v.sort_unstable();
        v
    }

    #[test]
    fn extend_keeps_the_anchor_and_add_keeps_the_rest() {
        let mut s = Selection::default();
        s.only(12);
        s.go(&ORDER, 13, NavMode::Extend);
        s.go(&ORDER, 14, NavMode::Extend);
        assert_eq!(sorted(&s), [12, 13, 14]);
        // Back past the anchor: the range turns around
        s.go(&ORDER, 11, NavMode::Extend);
        assert_eq!(sorted(&s), [11, 12]);

        // Ctrl only moves the focus; Ctrl+Shift then adds from there
        s.only(10);
        s.go(&ORDER, 13, NavMode::Focus);
        assert_eq!((sorted(&s), s.focus()), (vec![10], Some(13)));
        s.go(&ORDER, 14, NavMode::Add);
        assert_eq!(sorted(&s), [10, 13, 14]);

        s.go(&ORDER, 11, NavMode::Move);
        assert_eq!(sorted(&s), [11]);
        s.toggle(12);
        s.toggle(11);
        assert_eq!(sorted(&s), [12]);
        s.add_all([12, 14]);
        assert_eq!((sorted(&s), s.focus()), (vec![12, 14], Some(11)));
        s.remove(&14);
        s.retain(|x| *x != 12);
        assert!(s.is_empty());
    }

    #[test]
    fn arrow_targets() {
        let order = [(0.0, 'a'), (4.0, 'b'), (8.0, 'c'), (40.0, 'd')];
        let go = |from, dir| step_target(&order, from, dir, 16.0, 5.0);
        assert_eq!(go(Some('b'), Dir::Right), Some('c'));
        assert_eq!(go(Some('a'), Dir::Left), Some('a'));
        assert_eq!(go(None, Dir::Right), Some('c'));
        assert_eq!(go(None, Dir::Left), Some('b'));
        assert_eq!(go(Some('b'), Dir::End), Some('d'));
        assert_eq!(go(Some('d'), Dir::Home), Some('a'));
        // A page always moves at least one event
        assert_eq!(go(Some('c'), Dir::PageDown), Some('d'));
        assert_eq!(go(Some('d'), Dir::PageUp), Some('c'));
        assert_eq!(step_target::<char>(&[], None, Dir::Right, 1.0, 0.0), None);
    }
}
