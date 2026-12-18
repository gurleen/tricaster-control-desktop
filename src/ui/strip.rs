//! One mixer channel: name, level, fader, meter and its keys.

use std::{cell::Cell, rc::Rc, time::Duration};

use gpui_kit::{
    accesskit::{Orientation, Role},
    component::{
        ActiveTheme as _, StyledExt as _,
        menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem},
        tooltip::Tooltip,
    },
    prelude::FluentBuilder as _,
    *,
};

use super::{
    meter::Meter,
    widgets::{Key, color},
};
use crate::{
    audio::{
        fade::Group,
        taper::{CEIL_DB, FLOOR_DB, clamp_db, db_to_pos, fmt_db, is_silent, pos_to_db},
    },
    model::{DeviceEvent, Hub},
    tricaster::{Channel, Shortcut},
};

pub const WIDTH: f32 = 60.;
/// While dragging, levels are sent at most this often.
const SEND_EVERY: Duration = Duration::from_millis(40);
const CAP_HEIGHT: f32 = 22.;
const CAP_WIDTH: f32 = 22.;
/// Share of the pointer's travel used while Shift is held.
const FINE: f32 = 0.2;
const MARKS: [i32; 6] = [12, 0, -10, -20, -40, -60];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Input,
    Media,
    Output,
}

pub struct Strip {
    hub: Hub,
    channel: Channel,
    label: SharedString,
    kind: Kind,
    meter: Entity<Meter>,
    focus: FocusHandle,
    /// Where the fader was last drawn.
    track: Rc<Cell<Bounds<Pixels>>>,
    drag: Option<Drag>,
    /// Level waiting for its turn to be sent.
    unsent: Option<f64>,
    sender: Option<Task<()>>,
    was_fading: bool,
    _subscriptions: Vec<Subscription>,
}

/// A fader being moved. Its level wins over what the TriCaster reports.
struct Drag {
    pos: f32,
    last_y: Pixels,
}

impl Strip {
    pub fn new(channel: Channel, label: SharedString, kind: Kind, cx: &mut Context<Self>) -> Self {
        let hub = Hub::get(cx);
        let names = ["volume", "mute", "solo", "follow"].map(|s| format!("{channel}_{s}"));
        let subscriptions = vec![
            cx.subscribe(&hub.device, move |_, _, event, cx| match event {
                DeviceEvent::States(changed) if !names.iter().any(|n| changed.contains(n)) => {}
                DeviceEvent::Dictionary(_) => {}
                _ => cx.notify(),
            }),
            cx.observe(&hub.fades, |this, fades, cx| {
                let fading = fades.read(cx).get(&this.channel).is_some();
                if fading || this.was_fading {
                    this.was_fading = fading;
                    cx.notify();
                }
            }),
            cx.observe(&hub.settings, |_, _, cx| cx.notify()),
        ];
        Self {
            hub,
            meter: cx.new(|cx| Meter::new(channel.clone(), Axis::Vertical, cx)),
            channel,
            label,
            kind,
            focus: cx.focus_handle(),
            track: Rc::default(),
            drag: None,
            unsent: None,
            sender: None,
            was_fading: false,
            _subscriptions: subscriptions,
        }
    }

    pub fn set_label(&mut self, label: SharedString, cx: &mut Context<Self>) {
        if self.label != label {
            self.label = label;
            cx.notify();
        }
    }

    fn level(&self, cx: &App) -> Option<f64> {
        match &self.drag {
            Some(drag) => Some(pos_to_db(drag.pos.into())),
            None => self.hub.fades.read(cx).level(&self.channel, cx),
        }
    }

    fn flag(&self, what: &str, cx: &App) -> bool {
        self.hub.device.read(cx).flag(&format!("{}_{what}", self.channel))
    }

    fn send(&self, shortcut: Shortcut, cx: &mut Context<Self>) {
        self.hub.device.update(cx, |device, cx| device.send(shortcut, cx));
    }

    fn stop_fade(&self, cx: &mut Context<Self>) {
        self.hub
            .fades
            .update(cx, |fades, cx| fades.stop(&self.channel, cx));
    }

    fn set_level(&mut self, db: f64, cx: &mut Context<Self>) {
        self.stop_fade(cx);
        self.unsent = None;
        self.send(Shortcut::Volume(self.channel.clone(), clamp_db(db)), cx);
        cx.notify();
    }

    /// Moves the level by `by` dB, as the arrow keys do.
    fn nudge(&mut self, by: f64, cx: &mut Context<Self>) {
        if let Some(db) = self.level(cx) {
            // Steps of a dB are tiny below -60, so go straight to silence.
            let to = if by < 0. && db + by < -60. {
                FLOOR_DB
            } else {
                db.max(-60.) + by
            };
            self.set_level((to * 10.).round() / 10., cx);
        }
    }

    // ---- dragging -------------------------------------------------------------

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        cx.stop_propagation();
        if event.click_count == 2 {
            self.drag = None;
            return self.set_level(0., cx);
        }
        self.stop_fade(cx);
        let Some(db) = self.level(cx) else { return };
        let pos = db_to_pos(db) as f32;
        let track = self.track.get();
        let cap_y = track.bottom() - track.size.height * pos;
        // Take hold of the cap where it is. Elsewhere on the track, jump there.
        let on_cap = (event.position.y - cap_y).abs() <= px(CAP_HEIGHT / 2.);
        self.drag = Some(Drag {
            pos,
            last_y: if on_cap { event.position.y } else { cap_y },
        });
        if !on_cap {
            self.drag_to(event.position.y, 1., cx);
        }
        cx.notify();
    }

    fn drag_to(&mut self, y: Pixels, speed: f32, cx: &mut Context<Self>) {
        let height = self.track.get().size.height;
        let Some(drag) = self.drag.as_mut().filter(|_| height > px(0.)) else {
            return;
        };
        let moved = (drag.last_y - y) / height * speed;
        drag.last_y = y;
        if moved == 0. {
            return;
        }
        // May pass the ends, so the cap stays under the pointer on the way back.
        drag.pos = (drag.pos + moved).clamp(-0.5, 1.5);
        let db = pos_to_db(drag.pos.into());
        self.unsent = Some(db);
        self.flush(cx);
        cx.notify();
    }

    /// Sends the latest level now, or when the last one is old enough.
    fn flush(&mut self, cx: &mut Context<Self>) {
        if self.sender.is_some() {
            return;
        }
        let Some(db) = self.unsent.take() else { return };
        self.send(Shortcut::Volume(self.channel.clone(), db), cx);
        self.sender = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEND_EVERY).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(done) = this.sender.take() {
                    // This runs inside that task, so it can't be dropped here.
                    done.detach();
                }
                this.flush(cx);
            });
        }));
    }

    fn release(&mut self, cx: &mut Context<Self>) {
        self.drag = None;
        if let Some(db) = self.unsent.take() {
            self.send(Shortcut::Volume(self.channel.clone(), db), cx);
        }
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let step = if event.keystroke.modifiers.shift { 0.1 } else { 1. };
        match event.keystroke.key.as_str() {
            "up" => self.nudge(step, cx),
            "down" => self.nudge(-step, cx),
            "pageup" => self.nudge(6., cx),
            "pagedown" => self.nudge(-6., cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    // ---- drawing --------------------------------------------------------------

    fn fader(&self, db: Option<f64>, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let pos = db.map(|db| db_to_pos(db) as f32);
        let (groove, cap, line) = (theme.border, theme.foreground, theme.background);
        let ring = self.focus.is_focused(window).then_some(theme.ring);
        let dragging = self.drag.is_some();
        let (track, this) = (self.track.clone(), cx.entity());
        let marks = MARKS.map(|mark| {
            div()
                .absolute()
                .left_0()
                .bottom(relative(db_to_pos(mark.into()) as f32))
                .mb(px(-4.))
                .text_size(px(8.))
                .line_height(px(8.))
                .text_color(theme.muted_foreground.opacity(if mark == 0 { 1. } else { 0.7 }))
                .child(if mark > 0 {
                    format!("+{mark}")
                } else {
                    mark.to_string()
                })
        });
        div()
            .id("fader")
            .relative()
            .w_full()
            .flex_1()
            .min_h(px(96.))
            .my(px(CAP_HEIGHT / 2. - 4.))
            .track_focus(&self.focus)
            .tab_index(0)
            .role(Role::Slider)
            .aria_label(format!("{} fader", self.label))
            .aria_orientation(Orientation::Vertical)
            .aria_min_numeric_value(FLOOR_DB)
            .aria_max_numeric_value(CEIL_DB)
            .when_some(db, |el, db| el.aria_numeric_value(db))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_key_down(cx.listener(Self::key))
            .font_family(theme.mono_font_family.clone())
            .children(marks)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(px(-2.))
                    .w(px(9.))
                    .child(self.meter.clone()),
            )
            .child(
                canvas(
                    move |bounds, _, _| track.set(bounds),
                    move |bounds, _, window, _| {
                        paint_fader(bounds, pos, groove, cap, line, ring, window);
                        if dragging {
                            follow_pointer(this, window);
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
    }

    fn menu(&self) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        let (hub, channel, kind) = (self.hub.clone(), self.channel.clone(), self.kind);
        move |menu, _, cx| {
            let device = hub.device.read(cx);
            let on = |what: &str| device.flag(&format!("{channel}_{what}"));
            let (mute, solo, follow) = (on("mute"), on("solo"), on("follow"));
            let item = |label: &'static str, act: fn(&Hub, &Channel, &mut App)| {
                let (hub, channel) = (hub.clone(), channel.clone());
                PopupMenuItem::new(label).on_click(move |_, _, cx| act(&hub, &channel, cx))
            };
            let menu = menu
                .item(item("Set to 0 dB", |hub, ch, cx| {
                    hub.fades.update(cx, |f, cx| f.stop(ch, cx));
                    let set = Shortcut::Volume(ch.clone(), 0.);
                    hub.device.update(cx, |d, cx| d.send(set, cx));
                }))
                .item(item("Fade to 0 dB", |hub, ch, cx| fade_channel(hub, ch, 0., cx)))
                .item(item("Fade to -∞", |hub, ch, cx| {
                    fade_channel(hub, ch, FLOOR_DB, cx)
                }))
                .separator()
                .item(item("Mute", |hub, ch, cx| toggle(hub, ch, "mute", Shortcut::Mute, cx)).checked(mute))
                .item(item("Solo", |hub, ch, cx| toggle(hub, ch, "solo", Shortcut::Solo, cx)).checked(solo));
            match kind {
                Kind::Input => menu.item(
                    item("Audio Follows Video", |hub, ch, cx| {
                        toggle(hub, ch, "follow", Shortcut::Follow, cx)
                    })
                    .checked(follow),
                ),
                Kind::Media => menu.separator().item(item("Hide This Strip", |hub, ch, cx| {
                    hub.settings
                        .update(cx, |s, cx| s.edit(cx, |s| s.toggle_media(ch)));
                })),
                Kind::Output => menu,
            }
        }
    }
}

fn fade_channel(hub: &Hub, ch: &Channel, to: f64, cx: &mut App) {
    let time = hub.settings.read(cx).get().fade_time();
    hub.fades.update(cx, |fades, cx| {
        fades.start([(ch.clone(), to)], time, Group::Strip(ch.clone()), cx);
    });
}

fn toggle(hub: &Hub, ch: &Channel, what: &str, make: fn(Channel, bool) -> Shortcut, cx: &mut App) {
    hub.device.update(cx, |device, cx| {
        let on = device.flag(&format!("{ch}_{what}"));
        device.send(make(ch.clone(), !on), cx);
    });
}

/// Follows the pointer anywhere in the window until the button is released.
fn follow_pointer(strip: Entity<Strip>, window: &mut Window) {
    window.on_mouse_event({
        let strip = strip.clone();
        move |event: &MouseMoveEvent, phase, _, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            strip.update(cx, |strip, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    let speed = if event.modifiers.shift { FINE } else { 1. };
                    strip.drag_to(event.position.y, speed, cx);
                } else if strip.drag.is_some() {
                    // The release happened where we couldn't see it.
                    strip.release(cx);
                }
            });
        }
    });
    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
        if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
            strip.update(cx, |strip, cx| strip.release(cx));
        }
    });
}

fn paint_fader(
    bounds: Bounds<Pixels>,
    pos: Option<f32>,
    groove: Hsla,
    cap: Hsla,
    line: Hsla,
    ring: Option<Hsla>,
    window: &mut Window,
) {
    // Right of centre, to keep the scale's numbers readable.
    let x = bounds.center().x + px(3.);
    let at = |pos: f32| bounds.bottom() - bounds.size.height * pos;
    window.paint_quad(
        fill(
            Bounds::new(point(x - px(2.), bounds.top()), size(px(4.), bounds.size.height)),
            groove,
        )
        .corner_radii(px(2.)),
    );
    // Unity gain.
    let unity = Bounds::new(point(x - px(8.), at(db_to_pos(0.) as f32)), size(px(16.), px(1.)));
    window.paint_quad(fill(unity, groove));
    let Some(pos) = pos else { return };
    let y = at(pos);
    window.paint_quad(
        fill(
            Bounds::new(point(x - px(2.), y), size(px(4.), bounds.bottom() - y)),
            cap.opacity(0.45),
        )
        .corner_radii(px(2.)),
    );
    let cap_bounds = Bounds::new(
        point(x - px(CAP_WIDTH / 2.), y - px(CAP_HEIGHT / 2.)),
        size(px(CAP_WIDTH), px(CAP_HEIGHT)),
    );
    if let Some(ring) = ring {
        window.paint_quad(quad(
            cap_bounds.dilate(px(2.)),
            px(6.),
            transparent_black(),
            px(1.5),
            ring,
            BorderStyle::Solid,
        ));
    }
    window.paint_quad(fill(cap_bounds, cap.blend(line.opacity(0.12))).corner_radii(px(4.)));
    let mark = Bounds::new(point(cap_bounds.left(), y - px(1.)), size(px(CAP_WIDTH), px(2.)));
    window.paint_quad(fill(mark, line));
}

impl Render for Strip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let db = self.level(cx);
        let (mute, solo, follow) = (
            self.flag("mute", cx),
            self.flag("solo", cx),
            self.flag("follow", cx),
        );
        let fading = self
            .hub
            .fades
            .read(cx)
            .get(&self.channel)
            .map(|f| (f.progress, f.target));
        let silent = db.is_none_or(is_silent);
        let seconds = self.hub.settings.read(cx).get().fade_seconds;
        let (label, channel) = (self.label.clone(), self.channel.clone());
        let theme = cx.theme();

        div()
            .id("strip")
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(5.))
            .px_1()
            .py_1p5()
            .rounded(theme.radius)
            .border_1()
            .border_color(if self.channel.as_str() == "master" {
                theme.primary.opacity(0.4)
            } else {
                theme.border
            })
            .bg(theme.group_box)
            .child(
                div()
                    .id("name")
                    .w_full()
                    .truncate()
                    .text_center()
                    .text_size(px(11.))
                    .line_height(px(13.))
                    .font_medium()
                    .when(mute, |el| el.opacity(0.6))
                    .child(label.clone())
                    .tooltip(move |window, cx| {
                        Tooltip::new(format!("{label} ({channel})")).build(window, cx)
                    }),
            )
            .child(
                div()
                    .id("level")
                    .w_full()
                    .py(px(2.))
                    .rounded(px(4.))
                    .bg(theme.background)
                    .text_center()
                    .text_size(px(11.))
                    .line_height(px(14.))
                    .font_family(theme.mono_font_family.clone())
                    .child(db.map_or("—".into(), fmt_db))
                    .tooltip(|window, cx| Tooltip::new("Double-click for 0 dB").build(window, cx))
                    .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                        if event.click_count() == 2 {
                            this.set_level(0., cx);
                        }
                    })),
            )
            .child(self.fader(db, window, cx))
            .child(
                div()
                    .flex()
                    .w_full()
                    .gap(px(2.))
                    .child(
                        Key::new("mute", "M")
                            .tooltip("Mute")
                            .flex_1()
                            .lit(mute, color::RED, color::WHITE)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.send(Shortcut::Mute(this.channel.clone(), !mute), cx);
                            })),
                    )
                    .child(
                        Key::new("solo", "S")
                            .tooltip("Solo")
                            .flex_1()
                            .lit(solo, color::AMBER, color::BLACK)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.send(Shortcut::Solo(this.channel.clone(), !solo), cx);
                            })),
                    ),
            )
            .child(
                Key::new("fade", if fading.is_some() { "STOP" } else { "FADE" })
                    .w_full()
                    .tooltip(match fading {
                        Some((_, target)) => format!("Fading to {} · click to stop", fmt_db(target)),
                        None => format!("Fade to -∞ over {seconds} s"),
                    })
                    .fading(fading.map(|(progress, _)| progress))
                    .disabled(silent && fading.is_none())
                    .on_click(cx.listener(move |this, _, _, cx| match fading {
                        Some(_) => this.stop_fade(cx),
                        None => fade_channel(&this.hub, &this.channel, FLOOR_DB, cx),
                    })),
            )
            .when(self.kind == Kind::Input, |el| {
                el.child(
                    Key::new("follow", "AFV")
                        .w_full()
                        .tooltip("Audio follows video")
                        .lit(follow, color::SKY, color::WHITE)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.send(Shortcut::Follow(this.channel.clone(), !follow), cx);
                        })),
                )
            })
            // Keeps every fader the same height, so levels line up.
            .when(self.kind != Kind::Input, |el| {
                el.child(div().flex_shrink_0().h(px(20.)))
            })
            .context_menu(self.menu())
    }
}
