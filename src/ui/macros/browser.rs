//! Every action, by category and group, with a search box. Drag an action
//! onto the timeline, or double-click it to add it at the playhead.

use std::collections::HashSet;

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme as _, Icon, Sizable as _, StyledExt as _,
        input::{Input, InputEvent, InputState},
        scroll::ScrollableElement as _,
        tooltip::Tooltip,
    },
    prelude::FluentBuilder as _,
    *,
};

use super::DraggedStep;
use crate::{
    macros::{
        Step,
        catalog::{Action, Catalog, Kind, Role},
    },
    ui::widgets::empty,
};

pub struct ActionBrowser {
    search: Entity<InputState>,
    /// Open categories and groups, as "category" and "category/group".
    open: HashSet<String>,
    _events: Subscription,
}

/// Asks the editor to add an action at the playhead.
pub struct AddStep(pub Step);

impl EventEmitter<AddStep> for ActionBrowser {}

pub fn step_for(action: &Action) -> DraggedStep {
    DraggedStep {
        step: Step::Action {
            action: action.id.into(),
            args: action.default_args(),
        },
        label: action.label.into(),
    }
}

/// What a search looks in: where the action lives, its name, and the targets
/// it can have, so "ddr play" finds Media Players › Play.
fn search_text(category: &str, group: &str, action: &Action) -> String {
    let mut text = format!("{category} {group} {} {}", action.label, action.name);
    for p in action.params.iter().filter(|p| p.role == Role::Name) {
        if let Kind::Choice { options, .. } = &p.kind {
            for c in options.iter() {
                text.push(' ');
                text.push_str(&c.label);
            }
        }
    }
    text.to_lowercase()
}

impl ActionBrowser {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search actions"));
        let events = cx.subscribe(&search, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        // Groups start open, so opening a category shows its actions.
        let open = Catalog::get()
            .categories
            .iter()
            .flat_map(|c| c.groups.iter().map(move |g| format!("{}/{}", c.name, g.name)))
            .collect();
        Self {
            search,
            open,
            _events: events,
        }
    }

    fn toggle(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.open.remove(&key) {
            self.open.insert(key);
        }
        cx.notify();
    }

    fn folder(
        &self,
        key: String,
        label: &'static str,
        depth: usize,
        count: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = cx.theme();
        let open = self.open.contains(&key);
        div()
            .id(SharedString::from(format!("folder:{key}")))
            .flex()
            .items_center()
            .gap_1()
            .h(px(24.))
            .pl(px(6. + depth as f32 * 12.))
            .pr_2()
            .text_xs()
            .when(depth == 0, |el| el.font_medium())
            .when(depth > 0, |el| el.text_color(theme.muted_foreground))
            .hover(|s| s.bg(theme.accent.opacity(0.4)))
            .child(
                Icon::new(if open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .size(px(12.))
                .text_color(theme.muted_foreground),
            )
            .child(div().flex_1().min_w_0().truncate().child(label))
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground)
                    .child(count.to_string()),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(key.clone(), cx)))
    }

    fn action_row(
        &self,
        action: &'static Action,
        depth: usize,
        path: Option<String>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = cx.theme();
        let dragged = step_for(action);
        let tip = match action.note {
            Some(note) => format!(
                "{}\n{note}\nDrag onto a track, or double-click to add at the playhead.",
                action.name
            ),
            None => format!(
                "{}\nDrag onto a track, or double-click to add at the playhead.",
                action.name
            ),
        };
        div()
            .id(SharedString::from(format!("action:{}", action.id)))
            .flex()
            .flex_col()
            .justify_center()
            .min_h(px(24.))
            .py(px(2.))
            .pl(px(6. + depth as f32 * 12. + 16.))
            .pr_2()
            .text_xs()
            .cursor_grab()
            .hover(|s| s.bg(theme.accent.opacity(0.6)))
            .child(div().truncate().child(action.label))
            .when_some(path, |el, path| {
                el.child(
                    div()
                        .truncate()
                        .text_size(px(10.))
                        .text_color(theme.muted_foreground)
                        .child(path),
                )
            })
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_drag(dragged.clone(), |step, _, _, cx| step.drag_view(cx))
            .on_click(cx.listener(move |_, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    cx.emit(AddStep(dragged.step.clone()));
                }
            }))
    }
}

impl Render for ActionBrowser {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let catalog = Catalog::get();
        let query = self.search.read(cx).value().trim().to_lowercase();
        let mut rows: Vec<AnyElement> = vec![];
        if query.is_empty() {
            for category in &catalog.categories {
                let count = category.groups.iter().map(|g| g.actions.len()).sum();
                let key = category.name.to_string();
                rows.push(
                    self.folder(key.clone(), category.name, 0, count, cx)
                        .into_any_element(),
                );
                if !self.open.contains(&key) {
                    continue;
                }
                for group in &category.groups {
                    let key = format!("{}/{}", category.name, group.name);
                    let open = self.open.contains(&key);
                    rows.push(
                        self.folder(key, group.name, 1, group.actions.len(), cx)
                            .into_any_element(),
                    );
                    if open {
                        for action in &group.actions {
                            rows.push(self.action_row(action, 1, None, cx).into_any_element());
                        }
                    }
                }
            }
        } else {
            // Every word must appear in the action's label or where it lives.
            let words: Vec<&str> = query.split_whitespace().collect();
            for category in &catalog.categories {
                for group in &category.groups {
                    for action in &group.actions {
                        let haystack = search_text(category.name, group.name, action);
                        if words.iter().all(|w| haystack.contains(w)) {
                            let path = format!("{} › {}", category.name, group.name);
                            rows.push(self.action_row(action, 0, Some(path), cx).into_any_element());
                        }
                    }
                }
            }
        }
        let nothing = rows.is_empty();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .p_2()
                    .child(Input::new(&self.search).xsmall().cleanable(true)),
            )
            .child(
                div().flex_1().min_h_0().child(
                    div()
                        .id("actions")
                        .size_full()
                        .pb_2()
                        .when(nothing, |el| el.child(empty("No actions match", cx)))
                        .children(rows)
                        .overflow_y_scrollbar(),
                ),
            )
    }
}
