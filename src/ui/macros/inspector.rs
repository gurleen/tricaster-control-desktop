//! The right-hand panel: the selected item's time and settings.

use std::rc::Rc;

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme as _, Sizable as _, StyledExt as _,
        button::{Button, ButtonVariants as _},
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu as _, PopupMenuItem},
        scroll::ScrollableElement as _,
        switch::Switch,
    },
    prelude::FluentBuilder as _,
    *,
};

use super::{MacroItem, fmt_time, macro_menu, timeline::Timeline};
use crate::{
    macros::{
        self, Item, Macro, Step,
        catalog::{Catalog, Kind, Param, fmt_number},
        display_name,
    },
    model::Hub,
    ui::widgets::{Format, ValueChanged, ValueField, caption, empty, heading, stepper},
};

const SECONDS: Format = Format {
    parse: |text| {
        let n = text.trim().trim_end_matches('s').trim().parse::<f64>().ok()?;
        n.is_finite().then_some(n.clamp(0., 3600.))
    },
    show: |n| fmt_number((n * 100.).round() / 100.),
    step: 0.1,
};

fn number_format(step: f64) -> Format {
    Format {
        parse: |text| {
            let n = text.trim().parse::<f64>().ok()?;
            n.is_finite().then_some(n)
        },
        show: fmt_number,
        step,
    }
}

pub struct Inspector {
    hub: Hub,
    timeline: Entity<Timeline>,
    fields: Option<Fields>,
}

/// Fields for the selected item.
struct Fields {
    macro_id: String,
    item_id: String,
    time: Entity<ValueField>,
    numbers: Vec<(&'static str, Entity<ValueField>)>,
    texts: Vec<(&'static str, Entity<InputState>)>,
    _events: Vec<Subscription>,
}

impl Inspector {
    pub fn new(timeline: Entity<Timeline>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hub = Hub::get(cx);
        cx.observe_in(&hub.settings, window, |this, _, window, cx| this.sync(window, cx))
            .detach();
        cx.observe_in(&timeline, window, |this, _, window, cx| this.sync(window, cx))
            .detach();
        cx.observe(&hub.device, |_, _, cx| cx.notify()).detach();
        Self {
            hub,
            timeline,
            fields: None,
        }
    }

    fn selection(&self, cx: &App) -> Option<(Macro, Item)> {
        let timeline = self.timeline.read(cx);
        let m = timeline.current(cx)?.clone();
        let item = m.item(timeline.selected.as_deref()?)?.clone();
        Some((m, item))
    }

    fn edit_item(&self, cx: &mut App, change: impl FnOnce(&mut Item)) {
        let Some(fields) = &self.fields else { return };
        let (macro_id, item_id) = (fields.macro_id.clone(), fields.item_id.clone());
        self.hub.settings.update(cx, |s, cx| {
            s.edit(cx, |s| {
                if let Some(item) = s.macro_mut(&macro_id).and_then(|m| m.item_mut(&item_id)) {
                    change(item);
                }
            })
        });
    }

    fn set_arg(&self, key: &str, arg: String, cx: &mut App) {
        self.edit_item(cx, |item| {
            if let Step::Action { args, .. } = &mut item.step {
                args.insert(key.into(), arg);
            }
        });
    }

    /// Builds fields for a newly selected item, or brings the fields up to date.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((m, item)) = self.selection(cx) else {
            self.fields = None;
            cx.notify();
            return;
        };
        let same = self
            .fields
            .as_ref()
            .is_some_and(|f| f.macro_id == m.id && f.item_id == item.id);
        if !same {
            self.fields = Some(self.build(&m, &item, window, cx));
        }
        let Some(fields) = &self.fields else { return };
        let seconds = item.at_ms as f64 / 1000.;
        fields.time.update(cx, |f, cx| f.sync(seconds, window, cx));
        if let Step::Action { action, args } = &item.step
            && let Some(action) = Catalog::get().action(action)
        {
            for p in &action.params {
                let arg = args.get(p.key).cloned().unwrap_or_else(|| p.kind.default_arg());
                if let Some((_, field)) = fields.numbers.iter().find(|(k, _)| *k == p.key) {
                    let n = arg.parse().unwrap_or(0.);
                    field.update(cx, |f, cx| f.sync(n, window, cx));
                }
                if let Some((_, input)) = fields.texts.iter().find(|(k, _)| *k == p.key)
                    && input.read(cx).value() != arg
                    && !input.read(cx).focus_handle(cx).is_focused(window)
                {
                    input.update(cx, |i, cx| i.set_value(arg, window, cx));
                }
            }
        }
        cx.notify();
    }

    fn build(&mut self, m: &Macro, item: &Item, window: &mut Window, cx: &mut Context<Self>) -> Fields {
        let time =
            cx.new(|cx| ValueField::new("Time in seconds", item.at_ms as f64 / 1000., SECONDS, window, cx));
        let mut events = vec![cx.subscribe(&time, |this, _, ValueChanged(s), cx| {
            let at = (s * 1000.).round() as u64;
            this.edit_item(cx, |item| item.at_ms = at);
        })];
        let (mut numbers, mut texts) = (vec![], vec![]);
        if let Step::Action { action, args } = &item.step
            && let Some(action) = Catalog::get().action(action)
        {
            for p in &action.params {
                let arg = args.get(p.key).cloned().unwrap_or_else(|| p.kind.default_arg());
                let key = p.key;
                match &p.kind {
                    Kind::Number { min, max, step, .. } => {
                        let (min, max) = (*min, *max);
                        let n = arg.parse().unwrap_or(0.);
                        let field =
                            cx.new(|cx| ValueField::new(p.label, n, number_format(*step), window, cx));
                        events.push(cx.subscribe(&field, move |this, _, ValueChanged(n), cx| {
                            this.set_arg(key, fmt_number(n.clamp(min, max)), cx);
                        }));
                        numbers.push((key, field));
                    }
                    Kind::Index { .. } | Kind::Int { .. } => {
                        let (min, max) = match p.kind {
                            Kind::Index { max } => (1, max),
                            Kind::Int { min, max, .. } => (min, max),
                            _ => unreachable!(),
                        };
                        let n = arg.parse().unwrap_or(min as f64);
                        let field = cx.new(|cx| ValueField::new(p.label, n, number_format(1.), window, cx));
                        events.push(cx.subscribe(&field, move |this, _, ValueChanged(n), cx| {
                            let n = (n.round() as i64).clamp(min as i64, max as i64);
                            this.set_arg(key, n.to_string(), cx);
                        }));
                        numbers.push((key, field));
                    }
                    Kind::Text { placeholder, .. } => {
                        let input = cx.new(|cx| {
                            InputState::new(window, cx)
                                .placeholder(*placeholder)
                                .default_value(arg.clone())
                        });
                        events.push(cx.subscribe(&input, move |this, input, event, cx| {
                            if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                                let text = input.read(cx).value().to_string();
                                this.set_arg(key, text, cx);
                            }
                        }));
                        texts.push((key, input));
                    }
                    Kind::Choice { .. } | Kind::Bool { .. } | Kind::Fixed(_) => {}
                }
            }
        }
        Fields {
            macro_id: m.id.clone(),
            item_id: item.id.clone(),
            time,
            numbers,
            texts,
            _events: events,
        }
    }

    // ---- drawing --------------------------------------------------------------------

    fn choice(&self, p: &Param, arg: &str, cx: &mut Context<Self>) -> AnyElement {
        let Kind::Choice { options, .. } = &p.kind else {
            return div().into_any_element();
        };
        // Sources show the names given to them on the TriCaster.
        let device = self.hub.device.read(cx);
        let named: Vec<(String, String)> = options
            .iter()
            .map(|c| {
                let label = match device.source_name(&c.id) {
                    Some(name) if name != c.label => format!("{} · {name}", c.label),
                    _ => c.label.clone(),
                };
                (c.id.clone(), label)
            })
            .collect();
        let current = named
            .iter()
            .find(|(id, _)| id == arg)
            .map_or_else(|| arg.to_string(), |(_, label)| label.clone());
        let (this, key, arg) = (cx.entity(), p.key, arg.to_string());
        Button::new(SharedString::from(format!("choice:{key}")))
            .label(current)
            .xsmall()
            .outline()
            .w_full()
            .dropdown_menu(move |menu, _, _| {
                let menu =
                    named.iter().fold(menu, |menu, (id, label)| {
                        let (this, id) = (this.clone(), id.clone());
                        menu.item(PopupMenuItem::new(label.clone()).checked(id == arg).on_click(
                            move |_, _, cx| this.update(cx, |i, cx| i.set_arg(key, id.clone(), cx)),
                        ))
                    });
                menu.scrollable(true).max_h(px(360.))
            })
            .into_any_element()
    }

    fn param(&self, p: &Param, arg: &str, fields: &Fields, cx: &mut Context<Self>) -> Option<AnyElement> {
        let control = match &p.kind {
            Kind::Choice { .. } => self.choice(p, arg, cx),
            Kind::Bool { .. } => {
                let (this, key) = (cx.entity(), p.key);
                Switch::new(SharedString::from(format!("bool:{key}")))
                    .checked(arg == "true")
                    .label(if arg == "true" { "On" } else { "Off" })
                    .on_click(move |on: &bool, _, cx| {
                        this.update(cx, |i, cx| i.set_arg(key, on.to_string(), cx))
                    })
                    .into_any_element()
            }
            Kind::Number { unit, .. } => div()
                .flex()
                .items_center()
                .gap_1p5()
                .child(div().flex_1().children(field(&fields.numbers, p.key)))
                .child(caption(unit.trim(), cx).text_xs())
                .into_any_element(),
            Kind::Index { .. } | Kind::Int { .. } => div()
                .w(px(80.))
                .children(field(&fields.numbers, p.key))
                .into_any_element(),
            Kind::Text { .. } => {
                let input = fields.texts.iter().find(|(k, _)| *k == p.key)?.1.clone();
                Input::new(&input).xsmall().aria_label(p.label).into_any_element()
            }
            Kind::Fixed(_) => return None,
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(heading(p.label, cx))
                .child(control)
                .into_any_element(),
        )
    }

    fn item_panel(&self, m: &Macro, item: &Item, fields: &Fields, cx: &mut Context<Self>) -> Div {
        let all = self.hub.settings.read(cx).get().macros.clone();
        let theme = cx.theme();
        let (title, path, note): (String, String, Option<&str>) = match &item.step {
            Step::Action { action, .. } => match Catalog::get().action(action) {
                Some(a) => {
                    let (c, g) = Catalog::get().path(action).unwrap_or_default();
                    (a.label.into(), format!("{c} › {g}"), a.note)
                }
                None => (
                    "Unknown action".into(),
                    action.clone(),
                    Some("This app no longer knows this action, so it is skipped."),
                ),
            },
            Step::Macro { id } => (
                "Play Macro".into(),
                format!("Lasts {}", fmt_time(item.length_ms(&all))),
                macros::find(&all, id)
                    .is_none()
                    .then_some("The macro this played was deleted."),
            ),
        };
        let mut body = div()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .child(
                div()
                    .child(div().text_sm().font_semibold().child(title))
                    .child(caption(path, cx).text_xs())
                    .when_some(note, |el, note| {
                        el.child(
                            div()
                                .mt_1()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(note),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(
                        div().flex().flex_col().gap_1().child(heading("Time", cx)).child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(div().w(px(72.)).child(fields.time.clone()))
                                .child(caption("s", cx).text_xs()),
                        ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(heading("Track", cx))
                            .child({
                                let this = cx.entity();
                                stepper(
                                    "track",
                                    "track",
                                    (item.track + 1).to_string(),
                                    (item.track > 0, true),
                                    move |up, _, cx| {
                                        this.update(cx, |this, cx| {
                                            this.edit_item(cx, |i| {
                                                i.track = if up {
                                                    i.track + 1
                                                } else {
                                                    i.track.saturating_sub(1)
                                                };
                                            })
                                        });
                                    },
                                )
                            }),
                    ),
            );
        match &item.step {
            Step::Action { action, args } => {
                if let Some(action) = Catalog::get().action(action) {
                    for p in action.params.iter() {
                        let arg = args.get(p.key).cloned().unwrap_or_else(|| p.kind.default_arg());
                        body = body.children(self.param(p, &arg, fields, cx));
                    }
                }
            }
            Step::Macro { id } => body = body.child(self.called(m, id, &all, cx)),
        }
        body.child(self.item_buttons(item))
    }

    /// Which macro a "Play Macro" item plays, and a way to open it.
    fn called(&self, m: &Macro, called: &str, all: &[Macro], cx: &mut Context<Self>) -> Div {
        let library = Rc::new((
            self.hub.settings.read(cx).get().macro_folders.clone(),
            all.to_vec(),
        ));
        let current =
            macros::find(all, called).map_or("Missing macro".into(), |c| display_name(c).to_string());
        let (this, hub, called) = (cx.entity(), self.hub.clone(), called.to_string());
        div().flex().flex_col().gap_1().child(heading("Macro", cx)).child(
            div()
                .flex()
                .gap_1()
                .child(
                    div().flex_1().min_w_0().child(
                        Button::new("called")
                            .label(current)
                            .xsmall()
                            .outline()
                            .w_full()
                            .dropdown_menu({
                                let called = called.clone();
                                let caller = m.id.clone();
                                move |menu, window, cx| {
                                    let pick: MacroItem = {
                                        let (this, called, caller, all) =
                                            (this.clone(), called.clone(), caller.clone(), library.1.clone());
                                        Rc::new(move |other: &Macro| {
                                            if other.id != called
                                                && !macros::can_call(&all, &caller, &other.id)
                                            {
                                                return None;
                                            }
                                            let (this, id) = (this.clone(), other.id.clone());
                                            Some(
                                                PopupMenuItem::new(display_name(other).to_string())
                                                    .checked(other.id == called)
                                                    .on_click(move |_, _, cx| {
                                                        this.update(cx, |this, cx| {
                                                            this.edit_item(cx, |item| {
                                                                item.step = Step::Macro { id: id.clone() };
                                                            })
                                                        })
                                                    }),
                                            )
                                        })
                                    };
                                    let menu = macro_menu(menu, library.clone(), None, pick, window, cx);
                                    menu.scrollable(true).max_h(px(360.))
                                }
                            }),
                    ),
                )
                .child(
                    Button::new("open-called")
                        .label("Open")
                        .xsmall()
                        .ghost()
                        .tooltip("Edit that macro")
                        .on_click(move |_, _, cx| {
                            let id = called.clone();
                            hub.settings
                                .update(cx, |s, cx| s.edit(cx, |s| s.open_macro = Some(id)));
                        }),
                ),
        )
    }

    fn item_buttons(&self, item: &Item) -> Div {
        let timeline = self.timeline.clone();
        let is_action = matches!(item.step, Step::Action { .. });
        div()
            .flex()
            .flex_wrap()
            .gap_1()
            .pt_1()
            .when(is_action, |el| {
                let (timeline, item) = (timeline.clone(), item.clone());
                el.child(
                    Button::new("send-now")
                        .icon(IconName::Send)
                        .label("Send Now")
                        .xsmall()
                        .outline()
                        .tooltip("Send this to the TriCaster now, to try it")
                        .on_click(move |_, _, cx| timeline.update(cx, |t, cx| t.send_now(&item, cx))),
                )
            })
            .child({
                let timeline = timeline.clone();
                Button::new("duplicate")
                    .icon(IconName::Copy)
                    .xsmall()
                    .ghost()
                    .tooltip("Duplicate")
                    .on_click(move |_, _, cx| timeline.update(cx, |t, cx| t.duplicate_selected(cx)))
            })
            .child(div().flex_1())
            .child(
                Button::new("delete")
                    .icon(IconName::Trash)
                    .xsmall()
                    .ghost()
                    .tooltip("Delete")
                    .on_click(move |_, _, cx| timeline.update(cx, |t, cx| t.delete_selected(cx))),
            )
    }

    fn overview(&self, cx: &mut Context<Self>) -> Div {
        let Some(m) = self.timeline.read(cx).current(cx).cloned() else {
            return div();
        };
        let all = &self.hub.settings.read(cx).get().macros;
        let length = macros::length_ms(all, &m.id);
        let used_by = all
            .iter()
            .filter(|other| {
                other
                    .items
                    .iter()
                    .any(|i| matches!(&i.step, Step::Macro { id } if *id == m.id))
            })
            .map(|other| display_name(other).to_string())
            .collect::<Vec<_>>();
        let theme = cx.theme();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .text_xs()
            .child(div().text_sm().font_semibold().child(display_name(&m).to_string()))
            .child(caption(
                format!(
                    "{} {} · {}",
                    m.items.len(),
                    if m.items.len() == 1 { "item" } else { "items" },
                    fmt_time(length)
                ),
                cx,
            ))
            .when(!used_by.is_empty(), |el| {
                el.child(caption(format!("Played by {}", used_by.join(", ")), cx))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .text_color(theme.muted_foreground)
                    .child("Drag actions from the list on the left onto a track, or double-click one to add it at the playhead.")
                    .child("Drag a macro from the Macros list to play it from this one.")
                    .child("Click an item to change it. Drag it to move it in time or to another track.")
                    .child("Space plays from the playhead. Delete removes the selected item; the arrow keys nudge it.")
            )
    }
}

fn field(list: &[(&'static str, Entity<ValueField>)], key: &str) -> Option<Entity<ValueField>> {
    list.iter().find(|(k, _)| *k == key).map(|(_, f)| f.clone())
}

impl Render for Inspector {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_macro = self.timeline.read(cx).current(cx).is_some();
        let body = match (self.selection(cx), self.fields.as_ref()) {
            (Some((m, item)), Some(fields)) if fields.item_id == item.id => {
                self.item_panel(&m, &item, fields, cx)
            }
            _ if has_macro => self.overview(cx),
            _ => empty("No macro open", cx),
        };
        div().size_full().bg(cx.theme().group_box).child(
            div()
                .id("inspector")
                .size_full()
                .child(body)
                .overflow_y_scrollbar(),
        )
    }
}
