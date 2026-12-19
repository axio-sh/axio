use super::*;

// Keep real button focus so keyboard, pointer and accessibility activation
// all go through the same click handler. Only one row participates in Tab.
pub(crate) struct Browser {
    pub focus: gpui::FocusHandle,
    pub scroll: gpui::ScrollHandle,
    revealed: std::cell::Cell<Option<usize>>,
    requested: std::cell::Cell<Option<gpui::ElementId>>,
}

impl Browser {
    pub fn new(cx: &App) -> Self {
        Self {
            focus: cx.focus_handle(),
            scroll: gpui::ScrollHandle::new(),
            revealed: Default::default(),
            requested: Default::default(),
        }
    }

    pub fn focus_row(&self, key: impl Into<gpui::ElementId>) {
        self.requested.set(Some(key.into()));
    }
}

#[derive(Default)]
pub(super) struct Rows {
    items: Vec<Row>,
    selected: usize,
    count: usize,
}

enum Row {
    Button(Box<Stateful<Div>>),
    Info(AnyElement),
}

impl Rows {
    pub fn push(&mut self, button: Stateful<Div>, selected: bool) {
        if selected {
            self.selected = self.count;
        }
        self.count += 1;
        self.items.push(Row::Button(Box::new(button)));
    }

    pub fn info(&mut self, label: impl IntoElement) {
        self.items.push(Row::Info(label.into_any_element()));
    }

    pub fn render(
        self,
        mut list: Stateful<Div>,
        browser: &Browser,
        window: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        let mut stops = Vec::with_capacity(self.count);
        let requested = browser.requested.take();
        for (index, item) in self.items.iter().enumerate() {
            if let Row::Button(button) = item {
                let key = gpui::Element::id(&**button).expect("browser row id");
                let target = requested.as_ref() == Some(&key);
                let focus = window.use_keyed_state(key, cx, |_, cx| cx.focus_handle());
                if target && browser.focus.contains_focused(window, cx) {
                    window.focus(&focus.read(cx).clone(), cx);
                    browser.revealed.set(None);
                }
                stops.push((index, focus.read(cx).clone()));
            }
        }
        if browser.focus.is_focused(window)
            && let Some((_, selected)) = stops.get(self.selected)
        {
            window.focus(selected, cx);
        }
        let current = stops.iter().position(|(_, h)| h.is_focused(window));
        // Tab can return to the selection after someone browsed to the
        // other end. Reveal focus once, then allow manual scrolling.
        let row = current.map(|at| stops[at].0);
        if browser.revealed.replace(row) != row
            && let Some(index) = row
        {
            if index == 0 {
                browser.scroll.set_offset(Default::default());
            } else {
                browser.scroll.scroll_to_item(index);
            }
        }
        let mut pos = 0;
        for item in self.items {
            list = match item {
                Row::Info(label) => list.child(label),
                Row::Button(button) => {
                    let tab = pos == current.unwrap_or(self.selected);
                    let focus = stops[pos].1.clone().tab_stop(tab);
                    pos += 1;
                    list.child(
                        button
                            .track_focus(&focus)
                            .aria_position_in_set(pos)
                            .aria_size_of_set(self.count),
                    )
                }
            };
        }
        list.track_focus(&browser.focus)
            .track_scroll(&browser.scroll)
            .on_key_down(move |event, window, cx| {
                let key = &event.keystroke;
                if key.modifiers != Default::default() {
                    return;
                }
                let Some(at) = stops.iter().position(|(_, h)| h.is_focused(window)) else {
                    return;
                };
                let next = match key.key.as_str() {
                    "up" => at.saturating_sub(1),
                    "down" => (at + 1).min(stops.len() - 1),
                    "home" => 0,
                    "end" => stops.len() - 1,
                    _ => return,
                };
                window.focus(&stops[next].1, cx);
                window.refresh();
                cx.stop_propagation();
            })
    }
}
