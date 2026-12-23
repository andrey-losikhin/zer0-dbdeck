//! Most-recently-used order. While a cycle is open the order stays frozen, so
//! repeated steps walk through every item instead of bouncing between two.
pub(super) struct Order<T> {
    items: Vec<T>,
    cursor: Option<usize>,
}

impl<T> Default for Order<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            cursor: None,
        }
    }
}

impl<T: Clone + PartialEq> Order<T> {
    /// Drops closed items and appends unknown ones. An active item other than
    /// the one the cycle stopped on means the user moved on: the cycle ends.
    pub fn sync(&mut self, existing: &[T], active: Option<&T>) {
        let selected = self.cursor.and_then(|at| self.items.get(at)).cloned();
        self.items.retain(|item| existing.contains(item));
        for item in existing {
            if !self.items.contains(item) {
                self.items.push(item.clone());
            }
        }
        self.cursor = selected
            .filter(|selected| active == Some(selected))
            .and_then(|selected| self.items.iter().position(|item| *item == selected));
        if self.cursor.is_none() {
            self.commit(active);
        }
    }

    /// Next item of the cycle; opens one if needed.
    pub fn step(&mut self, active: Option<&T>, backwards: bool) -> Option<T> {
        let count = self.items.len();
        if count == 0 {
            return None;
        }
        let current = self
            .cursor
            .or_else(|| active.and_then(|active| self.items.iter().position(|i| i == active)));
        let next = match (current, backwards) {
            (Some(at), false) => (at + 1) % count,
            (Some(at), true) => (at + count - 1) % count,
            (None, false) => 0,
            (None, true) => count - 1,
        };
        self.cursor = Some(next);
        self.items.get(next).cloned()
    }

    /// Ends the cycle and makes `active` the most recent item.
    pub fn commit(&mut self, active: Option<&T>) {
        self.cursor = None;
        if let Some(at) = active.and_then(|active| self.items.iter().position(|i| i == active)) {
            let item = self.items.remove(at);
            self.items.insert(0, item);
        }
    }

    pub fn is_cycling(&self) -> bool {
        self.cursor.is_some()
    }

    pub fn items(&self) -> &[T] {
        &self.items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(items: &[&'static str]) -> Order<&'static str> {
        let mut order = Order::default();
        order.sync(items, items.first());
        order
    }

    #[test]
    fn single_steps_toggle_between_the_two_most_recent() {
        let mut order = order(&["a", "b", "c"]);
        assert_eq!(order.step(Some(&"a"), false), Some("b"));
        order.commit(Some(&"b"));
        order.commit(Some(&"b"));
        assert_eq!(order.items(), ["b", "a", "c"]);
        assert_eq!(order.step(Some(&"b"), false), Some("a"));
        order.commit(Some(&"a"));
        assert_eq!(order.items(), ["a", "b", "c"]);
    }

    #[test]
    fn open_cycle_visits_everything_in_both_directions() {
        let mut order = order(&["a", "b", "c"]);
        let existing = ["a", "b", "c"];
        for expected in ["b", "c", "a"] {
            let reached = order.step(Some(&"a"), false).unwrap();
            assert_eq!(reached, expected);
            order.sync(&existing, Some(&reached));
            assert!(order.is_cycling());
            assert_eq!(order.items(), existing);
        }
        assert_eq!(order.step(Some(&"a"), true), Some("c"));
    }

    #[test]
    fn closing_and_opening_tabs_keeps_the_rest_ordered() {
        let mut order = order(&["a", "b", "c"]);
        order.step(Some(&"a"), false);
        order.step(Some(&"b"), false);
        // "a" closed and "d" opened in the background while "c" is shown.
        order.sync(&["b", "c", "d"], Some(&"c"));
        assert!(order.is_cycling());
        assert_eq!(order.step(Some(&"c"), false), Some("d"));
        // The tab under the cursor closed: another one became active.
        order.sync(&["b", "c"], Some(&"b"));
        assert!(!order.is_cycling());
        assert_eq!(order.items(), ["b", "c"]);
    }

    #[test]
    fn selecting_another_tab_ends_the_cycle() {
        let mut order = order(&["a", "b", "c"]);
        order.step(Some(&"a"), false);
        order.sync(&["a", "b", "c"], Some(&"c"));
        assert!(!order.is_cycling());
        assert_eq!(order.items(), ["c", "a", "b"]);
    }

    #[test]
    fn empty_single_and_inactive_orders() {
        assert_eq!(Order::<&str>::default().step(None, false), None);
        let mut single = order(&["a"]);
        assert_eq!(single.step(Some(&"a"), false), Some("a"));
        // No tab is on screen: the first step returns to the latest one.
        let mut hidden = order(&["a", "b"]);
        assert_eq!(hidden.step(None, false), Some("a"));
        hidden.commit(None);
        assert_eq!(hidden.step(None, true), Some("b"));
    }
}
