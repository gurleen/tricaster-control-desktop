//! The macro editor: macros and actions on the left, the open macro's
//! timeline in the middle, the selected item on the right.

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, StyledExt as _,
        button::{Button, ButtonVariants as _},
        input::{Input, InputEvent, InputState},
        menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem},
        scroll::ScrollableElement as _,
    },
    prelude::FluentBuilder as _,
    *,
};

use super::{
    COLORS, DraggedStep,
    browser::{ActionBrowser, AddStep},
    fmt_time,
    inspector::Inspector,
    macro_color,
    timeline::{Timeline, ZOOM_MAX, ZOOM_MIN},
    view_switch,
};
use crate::{
    macros::{self, Macro, Step, display_name, next_name},
    model::{Hub, Settings},
    ui::widgets::{Key, caption, color, divider, dot, empty, toolbar},
};

const SIDEBAR_W: f32 = 248.;
const INSPECTOR_W: f32 = 280.;

pub struct MacroEditor {
    hub: Hub,
    timeline: Entity<Timeline>,
    inspector: Entity<Inspector>,
    browser: Entity<ActionBrowser>,
    name: Entity<InputState>,
    /// The macro whose name the box shows.
    name_of: Option<String>,
    _events: Vec<Subscription>,
}

impl MacroEditor {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hub = Hub::get(cx);
        let timeline = cx.new(Timeline::new);
        let inspector = cx.new(|cx| Inspector::new(timeline.clone(), window, cx));
        let browser = cx.new(|cx| ActionBrowser::new(window, cx));
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Macro name"));
        let events = vec![
            cx.observe_in(&hub.settings, window, |this, _, window, cx| this.sync(window, cx)),
            cx.observe(&hub.macros, |_, _, cx| cx.notify()),
            cx.observe(&timeline, |_, _, cx| cx.notify()),
            cx.subscribe_in(&browser, window, |this, _, AddStep(step), window, cx| {
                this.timeline
                    .update(cx, |t, cx| t.add_at_playhead(step.clone(), window, cx));
            }),
            cx.subscribe(&name, |this, input, event, cx| {
                if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    let name = input.read(cx).value().trim().to_string();
                    if let Some(id) = this.name_of.clone() {
                        this.edit(cx, |s| {
                            let fallback = next_name(&s.macros);
                            if let Some(m) = s.macro_mut(&id) {
                                m.name = if name.is_empty() { fallback } else { name };
                            }
                        });
                    }
                }
            }),
        ];
        let mut this = Self {
            hub,
            timeline,
            inspector,
            browser,
            name,
            name_of: None,
            _events: events,
        };
        this.sync(window, cx);
        this
    }

    fn edit(&self, cx: &mut App, change: impl FnOnce(&mut Settings)) {
        self.hub.settings.update(cx, |s, cx| s.edit(cx, change));
    }

    fn open_id(&self, cx: &App) -> Option<String> {
        let s = self.hub.settings.read(cx).get();
        let open = s
            .open_macro
            .as_deref()
            .filter(|id| macros::find(&s.macros, id).is_some());
        open.or(s.macros.first().map(|m| m.id.as_str()))
            .map(str::to_string)
    }

    /// Shows the open macro, and keeps the name box up to date.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.open_id(cx);
        self.timeline.update(cx, |t, cx| t.show(open.clone(), cx));
        let name = open
            .as_deref()
            .and_then(|id| macros::find(&self.hub.settings.read(cx).get().macros, id))
            .map(|m| m.name.clone())
            .unwrap_or_default();
        let typing = self.name.read(cx).focus_handle(cx).is_focused(window);
        if self.name_of != open || (!typing && self.name.read(cx).value() != name) {
            self.name_of = open;
            self.name.update(cx, |i, cx| i.set_value(name, window, cx));
        }
        cx.notify();
    }

    fn open(&self, id: &str, cx: &mut App) {
        let id = id.to_string();
        self.edit(cx, |s| s.open_macro = Some(id));
    }

    fn new_macro(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut m = Macro::named(next_name(&self.hub.settings.read(cx).get().macros));
        m.color = self.hub.settings.read(cx).get().macros.len() % COLORS.len();
        let id = m.id.clone();
        self.edit(cx, |s| {
            s.macros.push(m);
            s.open_macro = Some(id);
        });
        self.sync(window, cx);
        self.name.update(cx, |i, cx| {
            i.focus(window, cx);
            i.select_all(window, cx);
        });
    }

    fn duplicate(&self, id: &str, cx: &mut App) {
        self.edit(cx, |s| {
            if let Some(i) = s.macros.iter().position(|m| m.id == id) {
                let copy = s.macros[i].duplicate();
                s.open_macro = Some(copy.id.clone());
                s.macros.insert(i + 1, copy);
            }
        });
    }

    fn shift(&self, id: &str, down: bool, cx: &mut App) {
        self.edit(cx, |s| {
            let Some(i) = s.macros.iter().position(|m| m.id == id) else {
                return;
            };
            let to = if down { i + 1 } else { i.wrapping_sub(1) };
            if to < s.macros.len() {
                s.macros.swap(i, to);
            }
        });
    }

    fn delete(&self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let s = self.hub.settings.read(cx).get();
        let Some(m) = macros::find(&s.macros, id) else {
            return;
        };
        let callers = s
            .macros
            .iter()
            .filter(|other| macros::calls(&s.macros, &other.id, id) && other.id != id)
            .count();
        let detail = if callers > 0 {
            format!("It is also taken out of the {callers} other macros that play it. This can't be undone.")
        } else {
            "This can't be undone.".into()
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Delete “{}”?", display_name(m)),
            Some(&detail),
            &["Delete", "Cancel"],
            cx,
        );
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    this.hub.macros.update(cx, |r, cx| r.stop(&id, cx));
                    this.edit(cx, |s| {
                        s.macros.retain(|m| m.id != id);
                        macros::forget(&mut s.macros, &id);
                        s.pad.forget(&id);
                        if s.open_macro.as_deref() == Some(&id) {
                            s.open_macro = None;
                        }
                    });
                });
            }
        })
        .detach();
    }

    // ---- drawing --------------------------------------------------------------------

    fn macro_row(
        &self,
        index: usize,
        m: &Macro,
        count: usize,
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let all = &self.hub.settings.read(cx).get().macros;
        let length = macros::length_ms(all, &m.id);
        let runner = self.hub.macros.read(cx);
        let progress = runner.progress(&m.id);
        let id = m.id.clone();
        let dragged = DraggedStep {
            step: Step::Macro { id: id.clone() },
            label: display_name(m).to_string().into(),
        };
        let menu = {
            let (editor, id) = (cx.entity(), id.clone());
            move |menu: component::menu::PopupMenu,
                  _: &mut Window,
                  _: &mut Context<component::menu::PopupMenu>| {
                let item = |label: &'static str, act: fn(&mut MacroEditor, &str, &mut Window, &mut Context<MacroEditor>)| {
                    let (editor, id) = (editor.clone(), id.clone());
                    PopupMenuItem::new(label).on_click(move |_, window, cx| editor.update(cx, |e, cx| act(e, &id, window, cx)))
                };
                menu.item(item("Play", |e, id, _, cx| {
                    e.hub.macros.update(cx, |r, cx| r.play(id, cx))
                }))
                .item(item("Stop", |e, id, _, cx| {
                    e.hub.macros.update(cx, |r, cx| r.stop(id, cx))
                }))
                .separator()
                .item(item("Duplicate", |e, id, _, cx| e.duplicate(id, cx)))
                .item(item("Move Up", |e, id, _, cx| e.shift(id, false, cx)).disabled(index == 0))
                .item(item("Move Down", |e, id, _, cx| e.shift(id, true, cx)).disabled(index + 1 == count))
                .separator()
                .item(item("Delete…", |e, id, window, cx| e.delete(id, window, cx)).danger())
            }
        };
        div()
            .id(SharedString::from(format!("macro:{id}")))
            .flex()
            .items_center()
            .gap_2()
            .h(px(36.))
            .px_2()
            .text_xs()
            .when(open, |el| el.bg(theme.accent))
            .hover(|s| s.bg(theme.accent.opacity(0.6)))
            .child(dot(rgb(macro_color(m.color))).size(px(10.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().font_medium().child(display_name(m).to_string()))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(theme.muted_foreground)
                            .child(format!("{} · {}", m.items.len(), fmt_time(length))),
                    ),
            )
            .child(
                Key::new("play", if progress.is_some() { "STOP" } else { "PLAY" })
                    .w(px(44.))
                    .lit(true, color::GREEN, color::WHITE)
                    .fading(progress)
                    .tooltip(if progress.is_some() {
                        "Stop"
                    } else {
                        "Play from the start"
                    })
                    .on_click(cx.listener({
                        let id = id.clone();
                        move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.hub.macros.update(cx, |r, cx| r.toggle(&id, cx));
                        }
                    })),
            )
            .on_drag(dragged, |step, _, _, cx| step.drag_view(cx))
            .on_click(cx.listener(move |this, _, _, cx| this.open(&id, cx)))
            .context_menu(menu)
            .into_any_element()
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.hub.settings.read(cx).get();
        let list = s.macros.clone();
        let open = self.open_id(cx);
        let rows: Vec<_> = list
            .iter()
            .enumerate()
            .map(|(i, m)| self.macro_row(i, m, list.len(), open.as_deref() == Some(&m.id), cx))
            .collect();
        let theme = cx.theme();
        let header = |title: &'static str| {
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .h(px(32.))
                .px_2()
                .border_b_1()
                .border_color(theme.border)
                .text_xs()
                .font_medium()
                .child(div().flex_1().child(title))
        };
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(SIDEBAR_W))
            .h_full()
            .border_r_1()
            .border_color(theme.border)
            .bg(theme.group_box)
            .child(
                header("Macros").child(
                    Button::new("new-macro")
                        .icon(IconName::Plus)
                        .label("New")
                        .xsmall()
                        .ghost()
                        .on_click(cx.listener(|this, _, window, cx| this.new_macro(window, cx))),
                ),
            )
            .child(
                div()
                    .h(relative(0.38))
                    .min_h(px(120.))
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .id("macro-list")
                            .size_full()
                            .when(rows.is_empty(), |el| {
                                el.child(empty("No macros yet. Press New to make one.", cx))
                            })
                            .children(rows)
                            .overflow_y_scrollbar(),
                    ),
            )
            .child(header("Actions"))
            .child(div().flex_1().min_h_0().child(self.browser.clone()))
    }

    fn top_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let hub = self.hub.clone();
        let bar = toolbar(cx).child(view_switch(&hub, cx)).child(divider(cx));
        let Some(id) = self.open_id(cx) else {
            return bar;
        };
        let s = hub.settings.read(cx).get();
        let Some(m) = macros::find(&s.macros, &id).cloned() else {
            return bar;
        };
        let length = macros::length_ms(&s.macros, &id);
        let timeline = self.timeline.read(cx);
        let (playhead, zoom, snap) = (timeline.playhead_ms, timeline.zoom, timeline.snap);
        let runner = hub.macros.read(cx);
        let (running, position) = (runner.is_running(&id), runner.position_ms(&id));
        let (tl, runner) = (self.timeline.clone(), hub.macros.clone());
        let zoom_button = |key: &'static str, icon, factor: f32| {
            let tl = tl.clone();
            Button::new(key)
                .icon(icon)
                .xsmall()
                .ghost()
                .tooltip(if factor > 1. { "Zoom in" } else { "Zoom out" })
                .disabled((factor > 1. && zoom >= ZOOM_MAX) || (factor < 1. && zoom <= ZOOM_MIN))
                .on_click(move |_, _, cx| tl.update(cx, |t, cx| t.set_zoom(t.zoom * factor, cx)))
        };
        bar.child(
            div()
                .w(px(180.))
                .child(Input::new(&self.name).xsmall().aria_label("Macro name")),
        )
        .child(
            Button::new("color")
                .child(dot(rgb(macro_color(m.color))).size(px(12.)))
                .xsmall()
                .ghost()
                .tooltip("Colour on the pad")
                .dropdown_menu({
                    let (hub, id) = (hub.clone(), id.clone());
                    move |menu, _, _| {
                        COLORS.iter().enumerate().fold(menu, |menu, (i, (name, _))| {
                            let (hub, id) = (hub.clone(), id.clone());
                            menu.item(PopupMenuItem::new(*name).checked(i == m.color).on_click(
                                move |_, _, cx| {
                                    hub.settings.update(cx, |s, cx| {
                                        s.edit(cx, |s| {
                                            if let Some(m) = s.macro_mut(&id) {
                                                m.color = i;
                                            }
                                        })
                                    });
                                },
                            ))
                        })
                    }
                }),
        )
        .child(divider(cx))
        .child(
            Key::new("play", if running { "STOP" } else { "PLAY" })
                .w(px(52.))
                .h(px(24.))
                .lit(
                    true,
                    if running { color::RED } else { color::GREEN },
                    color::WHITE,
                )
                .tooltip(if running { "Stop" } else { "Play from the start" })
                .on_click({
                    let (runner, id) = (runner.clone(), id.clone());
                    move |_, _, cx| runner.update(cx, |r, cx| r.toggle(&id, cx))
                }),
        )
        .child(
            Button::new("play-from")
                .icon(IconName::Play)
                .label("From Playhead")
                .xsmall()
                .ghost()
                .tooltip("Play from the playhead (Space)")
                .on_click({
                    let id = id.clone();
                    move |_, _, cx| runner.update(cx, |r, cx| r.play_from(&id, playhead, cx))
                }),
        )
        .child(
            div()
                .flex_shrink_0()
                .font_family(cx.theme().mono_font_family.clone())
                .when(running, |el| el.text_color(rgb(color::GREEN_BRIGHT)))
                .child(format!(
                    "{} / {}",
                    fmt_time(position.unwrap_or(playhead)),
                    fmt_time(length)
                )),
        )
        .child(divider(cx))
        .child(zoom_button("zoom-out", IconName::Minus, 1. / 1.5))
        .child(caption("Zoom", cx))
        .child(zoom_button("zoom-in", IconName::Plus, 1.5))
        .child(
            Button::new("snap")
                .label("Snap")
                .xsmall()
                .ghost()
                .selected(snap)
                .tooltip("Place items on tenths of a second")
                .on_click(move |_, _, cx| {
                    tl.update(cx, |t, cx| {
                        t.snap = !t.snap;
                        cx.notify();
                    })
                }),
        )
    }
}

impl Render for MacroEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_macro = self.open_id(cx).is_some();
        let theme = cx.theme();
        let middle = if has_macro {
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .child(div().flex_1().min_w_0().child(self.timeline.clone()))
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(INSPECTOR_W))
                        .border_l_1()
                        .border_color(theme.border)
                        .child(self.inspector.clone()),
                )
        } else {
            div().flex_1().flex().items_center().justify_center().child(
                div().flex().flex_col().items_center().gap_2().child(empty(
                    "A macro is a list of TriCaster actions on a timeline. Make one, then drag actions onto it.",
                    cx,
                ))
                .child(
                    Button::new("first-macro")
                        .icon(IconName::Plus)
                        .label("New Macro")
                        .small()
                        .primary()
                        .on_click(cx.listener(|this, _, window, cx| this.new_macro(window, cx))),
                ),
            )
        };
        div().size_full().flex().flex_col().child(self.top_bar(cx)).child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(self.sidebar(cx))
                .child(middle),
        )
    }
}
