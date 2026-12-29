use ratatui::layout::Rect;

use super::{Bound, Confirm, DOUBLE_CLICK_MS, Dashboard, Request, covers};
use crate::dropdown::Step;

impl Dashboard {
    /// A key press; returns what to run (after a confirmation when the action asks for one).
    pub fn key(&mut self, key: &str) -> Option<Request> {
        self.toast = None;
        if let Some(dropdown) = self.dropdown.as_mut() {
            let step = dropdown.key(key, self.data.get(dropdown.source()));
            return self.follow(step);
        }
        if let Some(confirm) = self.confirm.take() {
            return match key {
                "y" | "Y" => self.apply_local(confirm.bound.request),
                "n" | "N" | "Esc" | "Enter" => None,
                _ => {
                    self.confirm = Some(confirm);
                    None
                }
            };
        }
        if self.help {
            self.help = false;
            return None;
        }
        if key == "?" {
            self.help = true;
            return None;
        }
        if self.typing {
            self.type_filter(key);
            return None;
        }
        if key == "/" && self.filterable() {
            return self.apply_local(Request::StartFilter);
        }
        if key == "Esc" {
            self.filter.clear();
            self.focus = None;
            self.last_click = None;
            self.in_rows = self.is_small();
            self.row_focus = self.in_rows.then_some(0);
            return None;
        }
        if matches!(key, "Tab" | "BackTab") && !self.selectable.is_empty() {
            self.in_rows = !self.in_rows || self.focusable.is_empty();
            let at = if self.in_rows {
                &mut self.row_focus
            } else {
                &mut self.focus
            };
            at.get_or_insert(0);
            return None;
        }
        if self.step_focus(key) {
            return None;
        }
        if key == "Enter" {
            let (index, pool) = if self.in_rows {
                (self.row_focus, &self.selectable)
            } else {
                (self.focus, &self.focusable)
            };
            if let Some(bound) = index.and_then(|index| pool.get(index)).cloned() {
                return self.fire(bound);
            }
        }
        if self.inert.iter().any(|k| k == key) && !self.bindings.contains_key(key) {
            return None;
        }
        if key == "e" && !self.bindings.contains_key("e") {
            return Some(Request::EditDashboard);
        }
        let key = if let Some(letter) = self.pending.take() {
            format!("{letter}{key}")
        } else if !self.bindings.contains_key(key)
            && self.bindings.keys().any(|k| {
                k.strip_prefix(key)
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            })
            && Self::key_letter(key).is_some()
        {
            self.pending = Some(key.to_owned());
            return None;
        } else {
            key.to_owned()
        };
        if let Some((_, dropdown)) = self.menus.iter().find(|(k, _)| *k == key) {
            self.dropdown = Some(dropdown.clone());
            return None;
        }
        let bound = self.bindings.get(&key)?.clone();
        self.fire(bound)
    }

    fn type_filter(&mut self, key: &str) {
        match key {
            "Esc" => {
                self.filter.clear();
                self.typing = false;
            }
            "Enter" => self.typing = false,
            "Backspace" => {
                self.filter.pop();
            }
            key if key.chars().count() == 1 => self.filter.push_str(key),
            _ => {}
        }
    }

    fn step_focus(&mut self, key: &str) -> bool {
        let (zone, at) = if self.in_rows {
            (self.selectable.len(), &mut self.row_focus)
        } else {
            (self.focusable.len(), &mut self.focus)
        };
        let forward = match (self.in_rows, key) {
            (false, "Right") | (true, "Down") => Some(true),
            (false, "Left") | (true, "Up") => Some(false),
            _ => None,
        };
        if let Some(forward) = forward
            && zone > 0
        {
            *at = Some(match (*at, forward) {
                (None, true) => 0,
                (None, false) => zone - 1,
                (Some(index), true) => (index + 1) % zone,
                (Some(index), false) => (index + zone - 1) % zone,
            });
            return true;
        }
        false
    }

    /// Whether the view shows a panel with a `/` filter.
    fn filterable(&self) -> bool {
        self.visible(u16::MAX, u16::MAX)
            .into_iter()
            .any(|panel| panel.filterable)
    }

    /// The left button goes down: the button under it shows pressed until it comes up.
    pub fn press(&mut self, x: u16, y: u16) {
        self.pressed = Some((x, y));
    }

    /// The left button comes up: a click when it is still on what it went down on.
    pub fn release(&mut self, x: u16, y: u16, now: u64) -> Option<Request> {
        let down = self.pressed.take()?;
        let is_held_on = |area: Rect| covers(area, Some(down)) && covers(area, Some((x, y)));
        let same = if let Some(dropdown) = &self.dropdown {
            dropdown.is_click(down, (x, y))
        } else if self.confirm.is_some() {
            self.choices.iter().copied().any(is_held_on)
        } else {
            self.hits.iter().any(|hit| is_held_on(hit.area))
                || self.menus.iter().any(|(_, menu)| is_held_on(menu.anchor()))
        };
        if same { self.click(x, y, now) } else { None }
    }

    /// A left click at a cell.
    pub fn click(&mut self, x: u16, y: u16, now: u64) -> Option<Request> {
        self.toast = None;
        if let Some(dropdown) = &self.dropdown {
            let step = dropdown.click((x, y), self.data.get(dropdown.source()));
            return self.follow(step);
        }
        if self.confirm.is_some() {
            let [yes, no] = self.choices;
            if covers(yes, Some((x, y))) {
                return self
                    .confirm
                    .take()
                    .and_then(|confirm| self.apply_local(confirm.bound.request));
            }
            if covers(no, Some((x, y))) {
                self.confirm = None;
            }
            return None;
        }
        if let Some((_, dropdown)) = self
            .menus
            .iter()
            .find(|(_, menu)| covers(menu.anchor(), Some((x, y))))
        {
            self.dropdown = Some(dropdown.clone());
            return None;
        }
        let zone = self
            .hits
            .iter()
            .find(|hit| covers(hit.area, Some((x, y))))?
            .clone();
        match zone.row {
            Some(row) => self.select_row(row, zone.bound, now),
            None => self.fire(zone.bound),
        }
    }

    fn select_row(&mut self, row: usize, bound: Bound, now: u64) -> Option<Request> {
        let twice = self.last_click.is_some_and(|(at, previous)| {
            previous == row && now.saturating_sub(at) < DOUBLE_CLICK_MS
        });
        self.in_rows = true;
        self.row_focus = Some(row);
        self.last_click = (!twice).then_some((now, row));
        twice.then(|| self.fire(bound)).flatten()
    }

    pub fn scroll(&mut self, column: u16, row: u16, step: isize) {
        let Some(id) = self
            .lists
            .iter()
            .rev()
            .find(|(area, _)| !self.covered() && covers(*area, Some((column, row))))
            .map(|(_, id)| id.clone())
        else {
            return;
        };
        let offset = self.scroll.entry(id).or_default();
        *offset = offset.saturating_add_signed(step);
        self.wheel_focus = self.row_focus;
    }

    pub(super) fn covered(&self) -> bool {
        self.confirm.is_some() || self.help || self.dropdown.is_some()
    }

    pub fn has_pointer_target(&self) -> bool {
        if self.confirm.is_some() {
            return self.choices.iter().any(|area| covers(*area, self.hover));
        }
        if let Some(dropdown) = &self.dropdown {
            return dropdown.has_row_at(self.hover);
        }
        !self.covered()
            && (self.hits.iter().any(|zone| covers(zone.area, self.hover))
                || self
                    .menus
                    .iter()
                    .any(|(_, menu)| covers(menu.anchor(), self.hover)))
    }

    pub fn track_pointer(&mut self) -> Option<bool> {
        let over = self.has_pointer_target();
        if over == self.pointing {
            return None;
        }
        self.pointing = over;
        Some(over)
    }

    fn fire(&mut self, bound: Bound) -> Option<Request> {
        match bound.confirm.clone() {
            Some(question) => {
                self.confirm = Some(Confirm { question, bound });
                None
            }
            None => self.apply_local(bound.request),
        }
    }

    fn apply_local(&mut self, request: Request) -> Option<Request> {
        match request {
            Request::ToggleFilter(id) => {
                if !self.filters_off.remove(&id) {
                    self.filters_off.insert(id);
                }
                None
            }
            Request::StartFilter => {
                self.typing = true;
                None
            }
            Request::Select => None,
            request => Some(request),
        }
    }

    fn follow(&mut self, step: Step) -> Option<Request> {
        match step {
            Step::Stay => None,
            Step::Close(request) => {
                self.dropdown = None;
                request
            }
        }
    }
}
