//! The timeline: tracks down the side, time along the top. Each item sits
//! where it fires; a called macro stretches over the time it plays.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme as _, Icon, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        menu::{ContextMenuExt as _, PopupMenuItem},
        notification::Notification,
        scroll::ScrollableElement as _,
        tooltip::Tooltip,
    },
    prelude::FluentBuilder as _,
    *,
};

use super::{DraggedStep, fmt_time, macro_color};
use crate::{
    macros::{self, Item, Macro, Step, catalog::Catalog},
    model::{Hub, Settings},
    tricaster::Shortcut,
    ui::widgets::color,
};

pub const TRACK_H: f32 = 40.;
const RULER_H: f32 = 24.;
const HEADER_W: f32 = 72.;
/// Room before time zero, so the first item isn't against the edge.
const LEAD: f32 = 12.;
const MIN_CHIP: f32 = 22.;
const MAX_CHIP: f32 = 180.;
/// Pixels per second.
pub const ZOOM_MIN: f32 = 10.;
pub const ZOOM_MAX: f32 = 1200.;
const SNAP_MS: f64 = 100.;

pub struct Timeline {
    hub: Hub,
    macro_id: Option<String>,
    pub zoom: f32,
    pub playhead_ms: u64,
    pub selected: Option<String>,
    /// Items land on tenths of a second.
    pub snap: bool,
    drag: Option<Drag>,
    /// Where a dragged action would land: track and time.
    hint: Option<(usize, u64)>,
    /// The scrolled content, ruler included, as last painted.
    content: Rc<Cell<Bounds<Pixels>>>,
    focus: FocusHandle,
}

enum Drag {
    Playhead,
    Item {
        id: String,
        /// Pointer time minus item time when it was picked up.
        grab_ms: f64,
        at_ms: u64,
        track: usize,
    },
}

pub enum TimelineEvent {
    Selected,
}

impl EventEmitter<TimelineEvent> for Timeline {}

impl Timeline {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let hub = Hub::get(cx);
        cx.observe(&hub.settings, |this, _, cx| {
            // A deleted item can't stay selected.
            let gone = this
                .selected
                .as_ref()
                .is_some_and(|id| this.current(cx).is_none_or(|m| m.item(id).is_none()));
            if gone {
                this.select(None, cx);
            }
            cx.notify();
        })
        .detach();
        cx.observe(&hub.macros, |_, _, cx| cx.notify()).detach();
        Self {
            hub,
            macro_id: None,
            zoom: 100.,
            playhead_ms: 0,
            selected: None,
            snap: true,
            drag: None,
            hint: None,
            content: Rc::default(),
            focus: cx.focus_handle(),
        }
    }

    pub fn show(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.macro_id != id {
            self.macro_id = id;
            self.playhead_ms = 0;
            self.drag = None;
            self.select(None, cx);
        }
    }

    pub fn current<'a>(&self, cx: &'a App) -> Option<&'a Macro> {
        let id = self.macro_id.as_deref()?;
        macros::find(&self.hub.settings.read(cx).get().macros, id)
    }

    pub fn select(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.selected != id {
            self.selected = id;
            cx.emit(TimelineEvent::Selected);
        }
        cx.notify();
    }

    pub fn set_zoom(&mut self, zoom: f32, cx: &mut Context<Self>) {
        self.zoom = zoom.clamp(ZOOM_MIN, ZOOM_MAX);
        cx.notify();
    }

    fn edit(&self, cx: &mut App, change: impl FnOnce(&mut Macro)) {
        let Some(id) = self.macro_id.clone() else { return };
        self.hub.settings.update(cx, |s, cx| {
            s.edit(cx, |s: &mut Settings| {
                if let Some(m) = s.macro_mut(&id) {
                    change(m);
                }
            })
        });
    }

    // ---- editing ------------------------------------------------------------------

    /// Adds a step and selects it. Refuses a macro that would end up playing itself.
    pub fn add(&mut self, step: Step, at_ms: u64, track: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.current(cx) else { return };
        if let Step::Macro { id } = &step {
            let all = &self.hub.settings.read(cx).get().macros;
            if !macros::can_call(all, &m.id, id) {
                let text = "A macro can't play itself, or a macro that plays it.";
                window.push_notification(Notification::warning(text), cx);
                return;
            }
        }
        let item = Item::new(at_ms, track, step);
        let id = item.id.clone();
        self.edit(cx, |m| {
            m.tracks = m.tracks.max(track + 1);
            m.items.push(item);
        });
        self.select(Some(id), cx);
    }

    /// Adds at the playhead, on the selected item's track.
    pub fn add_at_playhead(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        let track = self
            .selected
            .as_ref()
            .and_then(|id| self.current(cx)?.item(id))
            .map_or(0, |i| i.track);
        self.add(step, self.playhead_ms, track, window, cx);
    }

    pub fn delete_selected(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone() else { return };
        self.edit(cx, |m| m.items.retain(|i| i.id != id));
        self.select(None, cx);
    }

    pub fn duplicate_selected(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self
            .selected
            .as_ref()
            .and_then(|id| self.current(cx)?.item(id))
            .cloned()
        else {
            return;
        };
        let mut copy = item.duplicate();
        copy.at_ms += 500;
        let id = copy.id.clone();
        self.edit(cx, |m| m.items.push(copy));
        self.select(Some(id), cx);
    }

    fn nudge(&mut self, by_ms: i64, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone() else { return };
        self.edit(cx, |m| {
            if let Some(item) = m.item_mut(&id) {
                item.at_ms = item.at_ms.saturating_add_signed(by_ms);
            }
        });
    }

    pub fn add_track(&mut self, cx: &mut Context<Self>) {
        self.edit(cx, |m| m.tracks = m.track_count() + 1);
    }

    /// Removes a track; the tracks below move up.
    fn remove_track(&mut self, track: usize, cx: &mut Context<Self>) {
        self.edit(cx, |m| {
            let count = m.track_count();
            m.items.retain(|i| i.track != track);
            for item in &mut m.items {
                if item.track > track {
                    item.track -= 1;
                }
            }
            m.tracks = count.saturating_sub(1).max(1);
        });
    }

    /// Sends an item's shortcut now, to try it.
    pub fn send_now(&self, item: &Item, cx: &mut App) {
        if let Step::Action { action, args } = &item.step
            && let Some(action) = Catalog::get().action(action)
        {
            let wire = action.wire(args);
            self.hub
                .device
                .update(cx, |d, cx| d.send(Shortcut::Raw(wire), cx));
        }
    }

    // ---- pointer --------------------------------------------------------------------

    fn x_of(&self, ms: u64) -> f32 {
        LEAD + ms as f32 / 1000. * self.zoom
    }

    fn raw_ms(&self, x: Pixels) -> f64 {
        let left = self.content.get().left();
        f64::from((f32::from(x - left) - LEAD) / self.zoom * 1000.)
    }

    fn snapped(&self, ms: f64) -> u64 {
        let grid = if self.snap { SNAP_MS } else { 10. };
        ((ms / grid).round() * grid).max(0.) as u64
    }

    fn track_at(&self, y: Pixels, cx: &App) -> usize {
        let top = self.content.get().top() + px(RULER_H);
        let count = self.current(cx).map_or(1, Macro::track_count);
        let row = (f32::from(y - top) / TRACK_H).floor().max(0.) as usize;
        row.min(count - 1)
    }

    fn press_blank(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.select(None, cx);
        self.playhead_ms = self.snapped(self.raw_ms(event.position.x));
        self.drag = Some(Drag::Playhead);
        cx.notify();
    }

    fn press_item(
        &mut self,
        item: &Item,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        window.focus(&self.focus, cx);
        self.select(Some(item.id.clone()), cx);
        self.drag = Some(Drag::Item {
            id: item.id.clone(),
            grab_ms: self.raw_ms(event.position.x) - item.at_ms as f64,
            at_ms: item.at_ms,
            track: item.track,
        });
    }

    fn drag_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let ms = self.raw_ms(position.x);
        let track = self.track_at(position.y, cx);
        let grab = match &self.drag {
            Some(Drag::Item { grab_ms, .. }) => *grab_ms,
            _ => 0.,
        };
        let at = self.snapped(ms - grab);
        match &mut self.drag {
            Some(Drag::Playhead) => self.playhead_ms = at,
            Some(Drag::Item { at_ms, track: on, .. }) => {
                *at_ms = at;
                *on = track;
            }
            None => return,
        }
        cx.notify();
    }

    fn release(&mut self, cx: &mut Context<Self>) {
        if let Some(Drag::Item { id, at_ms, track, .. }) = self.drag.take() {
            self.edit(cx, |m| {
                if let Some(item) = m.item_mut(&id) {
                    item.at_ms = at_ms;
                    item.track = track;
                }
            });
        }
        cx.notify();
    }

    fn drop_hint(&mut self, event: &DragMoveEvent<DraggedStep>, cx: &mut Context<Self>) {
        let pointer = event.event.position;
        let hint = event.bounds.contains(&pointer).then(|| {
            let at = self.snapped(self.raw_ms(pointer.x));
            (self.track_at(pointer.y, cx), at)
        });
        if self.hint != hint {
            self.hint = hint;
            cx.notify();
        }
    }

    fn drop_step(&mut self, dragged: &DraggedStep, window: &mut Window, cx: &mut Context<Self>) {
        self.hint = None;
        let pointer = window.mouse_position();
        let (track, at) = (self.track_at(pointer.y, cx), self.snapped(self.raw_ms(pointer.x)));
        self.add(dragged.step.clone(), at, track, window, cx);
        window.focus(&self.focus, cx);
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        let step = if keys.modifiers.shift { 1000 } else { 100 };
        match keys.key.as_str() {
            "delete" | "backspace" => self.delete_selected(cx),
            "escape" => self.select(None, cx),
            "left" => self.nudge(-step, cx),
            "right" => self.nudge(step, cx),
            "d" if keys.modifiers.platform || keys.modifiers.control => self.duplicate_selected(cx),
            "space" => {
                let Some(id) = self.macro_id.clone() else { return };
                let at = self.playhead_ms;
                self.hub.macros.update(cx, |r, cx| {
                    if r.is_running(&id) {
                        r.stop(&id, cx);
                    } else {
                        r.play_from(&id, at, cx);
                    }
                });
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    // ---- drawing --------------------------------------------------------------------

    fn ruler(&self, total_ms: u64, cx: &App) -> Div {
        let theme = cx.theme();
        let step = [
            100, 250, 500, 1000, 2000, 5000, 10_000, 15_000, 30_000, 60_000, 120_000, 300_000,
        ]
        .into_iter()
        .find(|ms| *ms as f32 / 1000. * self.zoom >= 72.)
        .unwrap_or(600_000);
        let ticks = (0..=total_ms / step).map(|n| {
            let ms = n * step;
            div()
                .absolute()
                .left(px(self.x_of(ms)))
                .top_0()
                .bottom_0()
                .flex()
                .items_end()
                .child(div().w(px(1.)).h(px(8.)).bg(theme.muted_foreground.opacity(0.6)))
                .child(
                    div()
                        .absolute()
                        .left(px(4.))
                        .top(px(3.))
                        .text_size(px(10.))
                        .whitespace_nowrap()
                        .text_color(theme.muted_foreground)
                        .child(fmt_time(ms)),
                )
        });
        let halves = (0..total_ms / step).map(|n| {
            div()
                .absolute()
                .left(px(self.x_of(n * step + step / 2)))
                .bottom_0()
                .w(px(1.))
                .h(px(4.))
                .bg(theme.muted_foreground.opacity(0.4))
        });
        div()
            .relative()
            .h(px(RULER_H))
            .border_b_1()
            .border_color(theme.border)
            .children(ticks)
            .children(halves)
    }

    fn chip(&self, item: &Item, at_ms: u64, width: f32, all: &[Macro], cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let selected = self.selected.as_ref() == Some(&item.id);
        let broken = item.is_broken(all);
        let fill = match &item.step {
            Step::Action { action, .. } => category_color(Catalog::get().path(action).map(|p| p.0)),
            Step::Macro { id } => macros::find(all, id).map_or(color::RED, |m| macro_color(m.color)),
        };
        let label = item.label(all);
        let is_macro = matches!(item.step, Step::Macro { .. });
        let tip = format!("{label}\nat {}", fmt_time(at_ms));
        let menu = {
            let (timeline, item) = (cx.entity(), item.clone());
            move |menu: component::menu::PopupMenu,
                  _: &mut Window,
                  _: &mut Context<component::menu::PopupMenu>| {
                let on = |f: fn(&mut Timeline, &Item, &mut Context<Timeline>)| {
                    let (timeline, item) = (timeline.clone(), item.clone());
                    move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                        timeline.update(cx, |t, cx| f(t, &item, cx));
                    }
                };
                menu.when(!is_macro, |menu| {
                    menu.item(PopupMenuItem::new("Send Now").on_click(on(|t, item, cx| t.send_now(item, cx))))
                        .separator()
                })
                .item(PopupMenuItem::new("Duplicate").on_click(on(|t, item, cx| {
                    t.select(Some(item.id.clone()), cx);
                    t.duplicate_selected(cx);
                })))
                .item(PopupMenuItem::new("Move to Playhead").on_click(on(|t, item, cx| {
                    let (id, at) = (item.id.clone(), t.playhead_ms);
                    t.edit(cx, |m| {
                        if let Some(i) = m.item_mut(&id) {
                            i.at_ms = at;
                        }
                    });
                })))
                .separator()
                .item(PopupMenuItem::new("Delete").danger().on_click(on(|t, item, cx| {
                    t.select(Some(item.id.clone()), cx);
                    t.delete_selected(cx);
                })))
            }
        };
        let fill: Hsla = rgb(fill).into();
        div()
            .id(SharedString::from(item.id.clone()))
            .absolute()
            .left(px(self.x_of(at_ms)))
            .top(px(4.))
            .h(px(TRACK_H - 8.))
            .w(px(width))
            .flex()
            .items_center()
            .gap_1()
            .pl(px(6.))
            .pr_1()
            .overflow_hidden()
            .rounded(px(4.))
            .bg(fill.opacity(if selected { 0.95 } else { 0.7 }))
            .border_1()
            .border_color(if selected {
                theme.foreground
            } else if broken {
                rgb(color::RED).into()
            } else {
                fill
            })
            .text_size(px(11.))
            .text_color(rgb(color::WHITE))
            .cursor_grab()
            // The exact moment it fires.
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(2.))
                    .bg(rgb(color::WHITE).opacity(0.9)),
            )
            .when(is_macro, |el| {
                el.child(Icon::new(IconName::Play).size(px(11.)).flex_shrink_0())
            })
            .child(div().min_w_0().truncate().child(label))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener({
                    let item = item.clone();
                    move |this, event, window, cx| this.press_item(&item, event, window, cx)
                }),
            )
            .context_menu(menu)
            .into_any_element()
    }

    fn track(&self, index: usize, m: &Macro, all: &[Macro], cx: &mut Context<Self>) -> Div {
        let (primary, border, stripe) = {
            let theme = cx.theme();
            (theme.primary, theme.border, theme.secondary)
        };
        let dragged = match &self.drag {
            Some(Drag::Item { id, at_ms, track, .. }) => Some((id.as_str(), *at_ms, *track)),
            _ => None,
        };
        // Where each item shows: the dragged one follows the pointer.
        let mut items: Vec<(&Item, u64)> = m
            .items
            .iter()
            .filter_map(|item| match dragged {
                Some((id, at, track)) if id == item.id => (track == index).then_some((item, at)),
                _ => (item.track == index).then_some((item, item.at_ms)),
            })
            .collect();
        items.sort_by_key(|(item, at)| (*at, self.selected.as_ref() == Some(&item.id)));
        let chips: Vec<_> = items
            .iter()
            .enumerate()
            .map(|(i, (item, at))| {
                let width = match item.step {
                    Step::Macro { .. } => (item.length_ms(all) as f32 / 1000. * self.zoom).max(MIN_CHIP),
                    Step::Action { .. } => items.get(i + 1).map_or(MAX_CHIP, |(_, next)| {
                        (self.x_of(*next) - self.x_of(*at) - 2.).clamp(MIN_CHIP, MAX_CHIP)
                    }),
                };
                self.chip(item, *at, width, all, cx)
            })
            .collect();
        let hint = self.hint.filter(|(track, _)| *track == index).map(|(_, at)| {
            div()
                .absolute()
                .left(px(self.x_of(at) - 1.))
                .top_0()
                .bottom_0()
                .w(px(2.))
                .bg(primary)
        });
        div()
            .relative()
            .h(px(TRACK_H))
            .border_b_1()
            .border_color(border.opacity(0.6))
            .when(index % 2 == 1, |el| el.bg(stripe.opacity(0.3)))
            .children(chips)
            .children(hint)
    }

    fn headers(&self, count: usize, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let rows = (0..count).map(|track| {
            let timeline = cx.entity();
            div()
                .id(("track-header", track))
                .flex()
                .items_center()
                .h(px(TRACK_H))
                .px_2()
                .border_b_1()
                .border_color(theme.border.opacity(0.6))
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(format!("Track {}", track + 1))
                .context_menu(move |menu, _, _| {
                    let timeline = timeline.clone();
                    menu.item(
                        PopupMenuItem::new("Delete Track and Its Items")
                            .danger()
                            .disabled(count == 1)
                            .on_click(move |_, _, cx| {
                                timeline.update(cx, |t, cx| t.remove_track(track, cx));
                            }),
                    )
                })
        });
        div()
            .flex_shrink_0()
            .w(px(HEADER_W))
            .border_r_1()
            .border_color(theme.border)
            .child(div().h(px(RULER_H)).border_b_1().border_color(theme.border))
            .children(rows)
            .child(
                div().p_1().child(
                    Button::new("add-track")
                        .icon(IconName::Plus)
                        .label("Track")
                        .xsmall()
                        .ghost()
                        .tooltip("Add a track")
                        .on_click(cx.listener(|this, _, _, cx| this.add_track(cx))),
                ),
            )
    }
}

/// Item colour by catalog category, so a timeline reads at a glance.
fn category_color(category: Option<&str>) -> u32 {
    match category {
        Some("Switcher") => 0x1d4ed8,
        Some("M/Es & Memories") => 0x0e7490,
        Some("Positioning") => 0x4338ca,
        Some("Media Players") => 0x15803d,
        Some("Audio") => 0xc2410c,
        Some("Record & Stream") => 0xb91c1c,
        Some("PTZ") => 0xa16207,
        Some("Outputs") => 0x7e22ce,
        Some("LiveStory") => 0x0f766e,
        Some(_) => 0x475569,
        None => color::RED,
    }
}

/// Follows the pointer anywhere in the window until the button is released.
fn follow_pointer(timeline: Entity<Timeline>, window: &mut Window) {
    window.on_mouse_event({
        let timeline = timeline.clone();
        move |event: &MouseMoveEvent, phase, _, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            timeline.update(cx, |t, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    t.drag_to(event.position, cx);
                } else if t.drag.is_some() {
                    // The release happened where we couldn't see it.
                    t.release(cx);
                }
            });
        }
    });
    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
        if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
            timeline.update(cx, |t, cx| t.release(cx));
        }
    });
}

impl Render for Timeline {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !cx.has_active_drag() {
            self.hint = None;
        }
        let settings = self.hub.settings.read(cx).get();
        let all = settings.macros.clone();
        let Some(m) = self
            .macro_id
            .as_deref()
            .and_then(|id| macros::find(&all, id))
            .cloned()
        else {
            return div().into_any_element();
        };
        let length = macros::length_ms(&all, &m.id);
        let total_ms = (length + 10_000).max(30_000).max(self.playhead_ms + 5000);
        let width = self.x_of(total_ms) + MAX_CHIP;
        let count = m.track_count();
        let running = self.hub.macros.read(cx).position_ms(&m.id);
        let theme = cx.theme();
        let line = |ms: u64, fill: Hsla| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(self.x_of(ms)))
                .w(px(1.))
                .bg(fill)
        };
        let playhead = line(self.playhead_ms, theme.foreground).child(
            div()
                .absolute()
                .top_0()
                .left(px(-4.))
                .size(px(9.))
                .rounded_sm()
                .bg(theme.foreground),
        );
        let run_line = running.map(|ms| line(ms, rgb(color::GREEN_BRIGHT).into()).w(px(2.)));
        let dragging = self.drag.is_some();
        let (bounds, this) = (self.content.clone(), cx.entity());
        let tracks: Vec<_> = (0..count).map(|i| self.track(i, &m, &all, cx)).collect();
        let content = div()
            .relative()
            .w(px(width))
            .child(
                canvas(
                    move |b, _, _| bounds.set(b),
                    move |_, _, window, _| {
                        if dragging {
                            follow_pointer(this, window);
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .child(
                self.ruler(total_ms, cx)
                    .id("ruler")
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::press_blank)),
            )
            .child(
                div()
                    .id("tracks")
                    .relative()
                    .children(tracks)
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::press_blank))
                    .on_drag_move(cx.listener(|this, event, _, cx| this.drop_hint(event, cx)))
                    .on_drop(
                        cx.listener(|this, step: &DraggedStep, window, cx| this.drop_step(step, window, cx)),
                    ),
            )
            // Past the last track, so dropping below adds to it.
            .child(div().h(px(TRACK_H)))
            .child(playhead)
            .children(run_line);
        div()
            .id("timeline")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .size_full()
            .child(
                div()
                    .id("timeline-v")
                    .size_full()
                    .child(
                        div().flex().min_h_full().child(self.headers(count, cx)).child(
                            div()
                                .id("timeline-h")
                                .flex_1()
                                .min_w_0()
                                .child(content)
                                .overflow_x_scrollbar(),
                        ),
                    )
                    .overflow_y_scrollbar(),
            )
            .into_any_element()
    }
}
