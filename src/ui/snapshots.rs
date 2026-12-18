//! Saved mixer levels, docked at the right of the mixer.

use std::collections::{BTreeMap, HashSet};

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        checkbox::Checkbox,
        input::{Input, InputEvent, InputState},
        menu::{ContextMenuExt as _, PopupMenuItem},
        notification::Notification,
        scroll::ScrollableElement as _,
    },
    prelude::FluentBuilder as _,
    *,
};

use super::widgets::{Format, Key, ValueChanged, ValueField, caption, color, empty, heading};
use crate::{
    audio::{
        fade::Group,
        snapshot::{Snapshot, next_name},
        taper::fmt_db,
    },
    model::{Hub, Settings},
    tricaster::{Channel, mixer::MixerLayout},
};

/// Saves the levels of the input and media strips on screen. Outputs are left
/// out: recalling a snapshot shouldn't move Master unless it is added on purpose.
pub fn capture(window: &mut Window, cx: &mut App) {
    let hub = Hub::get(cx);
    let layout = hub.device.read(cx).layout().clone();
    let settings = hub.settings.read(cx).get();
    let inputs = settings.inputs_shown.unwrap_or(usize::MAX);
    let shown: Vec<Channel> = layout
        .inputs
        .iter()
        .take(inputs)
        .chain(
            layout
                .media
                .iter()
                .filter(|s| settings.is_media_shown(&s.channel)),
        )
        .map(|s| s.channel.clone())
        .collect();
    let fade_ms = settings.fade_time().as_millis() as u32;
    let fades = hub.fades.read(cx);
    let levels: BTreeMap<_, _> = shown
        .into_iter()
        .filter_map(|ch| Some((ch.clone(), fades.level(&ch, cx)?)))
        .collect();
    if levels.is_empty() {
        let text = "No levels from the TriCaster yet, so there is nothing to capture.";
        window.push_notification(Notification::warning(text), cx);
        return;
    }
    hub.settings.update(cx, |store, cx| {
        store.edit(cx, |s| {
            let name = next_name(&s.snapshots);
            s.snapshots.push(Snapshot::new(name, fade_ms, levels));
            s.show_snapshots = true;
        });
    });
}

fn seconds(snapshot: &Snapshot) -> f64 {
    f64::from(snapshot.fade_ms) / 1000.
}

pub struct SnapshotsPanel {
    hub: Hub,
    /// Snapshots seen so far, to open new ones for editing.
    known: HashSet<String>,
    editor: Option<Editor>,
}

/// Fields for the one snapshot that is open.
struct Editor {
    id: String,
    name: Entity<InputState>,
    seconds: Entity<ValueField>,
    levels: BTreeMap<Channel, Entity<ValueField>>,
    /// Also lists channels that aren't in the snapshot.
    show_all: bool,
    _events: Vec<Subscription>,
}

impl SnapshotsPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hub = Hub::get(cx);
        cx.observe_in(&hub.settings, window, |this, _, window, cx| {
            this.settings_changed(window, cx)
        })
        .detach();
        cx.observe(&hub.device, |_, _, cx| cx.notify()).detach();
        cx.observe(&hub.fades, |_, _, cx| cx.notify()).detach();
        let known = hub
            .settings
            .read(cx)
            .get()
            .snapshots
            .iter()
            .map(|s| s.id.clone())
            .collect();
        Self {
            hub,
            known,
            editor: None,
        }
    }

    fn snapshots<'a>(&self, cx: &'a App) -> &'a [Snapshot] {
        &self.hub.settings.read(cx).get().snapshots
    }

    fn find<'a>(&self, id: &str, cx: &'a App) -> Option<&'a Snapshot> {
        self.snapshots(cx).iter().find(|s| s.id == id)
    }

    fn edit(&self, cx: &mut Context<Self>, change: impl FnOnce(&mut Settings)) {
        self.hub.settings.update(cx, |s, cx| s.edit(cx, change));
    }

    fn settings_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.snapshots(cx).iter().map(|s| s.id.clone()).collect();
        if let Some(new) = ids.iter().find(|id| !self.known.contains(*id)) {
            self.open(new.clone(), window, cx);
        }
        self.known = ids.into_iter().collect();
        self.sync_editor(window, cx);
        cx.notify();
    }

    fn open(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snapshot) = self.find(&id, cx).cloned() else {
            return;
        };
        let name = cx.new(|cx| InputState::new(window, cx).default_value(snapshot.name.clone()));
        let time = cx.new(|cx| {
            ValueField::new(
                "Fade time in seconds",
                seconds(&snapshot),
                Format::SECONDS,
                window,
                cx,
            )
        });
        let events = vec![
            cx.subscribe(&name, {
                let id = id.clone();
                move |this, input, event, cx| {
                    if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                        let name = input.read(cx).value().trim().to_string();
                        this.edit(cx, |s| {
                            let unnamed = next_name(&s.snapshots);
                            if let Some(s) = s.snapshot_mut(&id) {
                                s.name = if name.is_empty() { unnamed } else { name };
                            }
                        });
                    }
                }
            }),
            cx.subscribe(&time, {
                let id = id.clone();
                move |this, _, ValueChanged(v), cx| {
                    this.edit(cx, |s| {
                        if let Some(s) = s.snapshot_mut(&id) {
                            s.fade_ms = (v * 1000.).round() as u32;
                        }
                    });
                }
            }),
        ];
        self.editor = Some(Editor {
            id,
            name,
            seconds: time,
            levels: BTreeMap::new(),
            show_all: false,
            _events: events,
        });
        self.sync_editor(window, cx);
        cx.notify();
    }

    /// Makes the open editor's fields follow the stored snapshot.
    fn sync_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.editor.as_ref().map(|e| e.id.clone()) else {
            return;
        };
        let snapshot = self.find(&id, cx).cloned();
        let (Some(snapshot), Some(editor)) = (snapshot, &mut self.editor) else {
            self.editor = None;
            return;
        };
        editor
            .seconds
            .update(cx, |f, cx| f.sync(seconds(&snapshot), window, cx));
        let name = editor.name.clone();
        if name.read(cx).value() != snapshot.name && !name.read(cx).focus_handle(cx).is_focused(window) {
            name.update(cx, |input, cx| input.set_value(snapshot.name.clone(), window, cx));
        }
        editor.levels.retain(|ch, _| snapshot.levels.contains_key(ch));
        for (ch, db) in &snapshot.levels {
            if let Some(field) = editor.levels.get(ch) {
                field.update(cx, |f, cx| f.sync(*db, window, cx));
                continue;
            }
            let field =
                cx.new(|cx| ValueField::new(format!("{ch} level in dB"), *db, Format::DB, window, cx));
            let (id, channel) = (id.clone(), ch.clone());
            editor
                ._events
                .push(cx.subscribe(&field, move |this, _, ValueChanged(db), cx| {
                    this.set_level(&id, &channel, Some(*db), cx);
                }));
            editor.levels.insert(ch.clone(), field);
        }
    }

    // ---- actions --------------------------------------------------------------

    fn go(&self, id: &str, cut: bool, cx: &mut Context<Self>) {
        let Some(snapshot) = self.find(id, cx).cloned() else {
            return;
        };
        let time = std::time::Duration::from_millis(if cut { 0 } else { snapshot.fade_ms.into() });
        let group = Group::Snapshot(snapshot.id);
        self.hub.fades.update(cx, |fades, cx| {
            fades.start(snapshot.levels, time, group, cx);
        });
    }

    fn stop(&self, id: &str, cx: &mut Context<Self>) {
        let group = Group::Snapshot(id.into());
        self.hub
            .fades
            .update(cx, |fades, cx| fades.stop_group(&group, cx));
    }

    fn set_level(&self, id: &str, ch: &Channel, db: Option<f64>, cx: &mut Context<Self>) {
        self.edit(cx, |s| {
            if let Some(s) = s.snapshot_mut(id) {
                match db {
                    Some(db) => drop(s.levels.insert(ch.clone(), db)),
                    None => drop(s.levels.remove(ch)),
                }
            }
        });
    }

    /// Replaces every saved level with the fader's current one.
    fn recapture(&self, id: &str, cx: &mut Context<Self>) {
        let Some(snapshot) = self.find(id, cx) else { return };
        let fades = self.hub.fades.read(cx);
        let live: Vec<_> = snapshot
            .levels
            .keys()
            .filter_map(|ch| Some((ch.clone(), fades.level(ch, cx)?)))
            .collect();
        self.edit(cx, |s| {
            if let Some(s) = s.snapshot_mut(id) {
                s.levels.extend(live);
            }
        });
    }

    fn duplicate(&self, id: &str, cx: &mut Context<Self>) {
        self.edit(cx, |s| {
            if let Some(i) = s.snapshots.iter().position(|s| s.id == id) {
                s.snapshots.insert(i + 1, s.snapshots[i].duplicate());
            }
        });
    }

    fn shift(&self, id: &str, down: bool, cx: &mut Context<Self>) {
        self.edit(cx, |s| {
            let Some(i) = s.snapshots.iter().position(|s| s.id == id) else {
                return;
            };
            let to = if down { i + 1 } else { i.wrapping_sub(1) };
            if to < s.snapshots.len() {
                s.snapshots.swap(i, to);
            }
        });
    }

    fn delete(&self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snapshot) = self.find(id, cx) else { return };
        let id = snapshot.id.clone();
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Delete “{}”?", snapshot.name),
            Some("This can't be undone."),
            &["Delete", "Cancel"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    this.stop(&id, cx);
                    this.edit(cx, |s| s.snapshots.retain(|s| s.id != id));
                });
            }
        })
        .detach();
    }

    // ---- drawing --------------------------------------------------------------

    fn header(&self, current: &[&Snapshot], cx: &mut Context<Self>) -> impl IntoElement {
        let names = current
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .h(px(36.))
            .px_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .text_xs()
            .child(div().font_medium().child("Snapshots"))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap_1()
                    .text_color(rgb(color::GREEN_BRIGHT))
                    .when(!names.is_empty(), |el| {
                        el.child(Icon::new(IconName::Check).size(px(12.)))
                            .child(div().truncate().child(names))
                    }),
            )
            .child(
                Button::new("capture")
                    .icon(IconName::Camera)
                    .label("Capture")
                    .xsmall()
                    .outline()
                    .tooltip("Save the levels of the input and media strips on screen")
                    .on_click(|_, window, cx| capture(window, cx)),
            )
    }

    fn row(
        &self,
        index: usize,
        last: bool,
        matches: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let snapshot = self.snapshots(cx)[index].clone();
        let id = snapshot.id.clone();
        let open = self.editor.as_ref().filter(|e| e.id == id);
        let is_open = open.is_some();
        let progress = self
            .hub
            .fades
            .read(cx)
            .group_progress(&Group::Snapshot(id.clone()));
        let count = snapshot.levels.len();
        let time = seconds(&snapshot);
        let editor = open.map(|editor| {
            self.editor_body(editor, &snapshot, index, last, cx)
                .into_any_element()
        });
        let theme = cx.theme();
        let menu = {
            let (panel, id) = (cx.entity(), id.clone());
            move |menu: component::menu::PopupMenu,
                  _: &mut Window,
                  _: &mut Context<component::menu::PopupMenu>| {
                let item =
                    |label: &'static str, act: fn(&mut Self, &str, &mut Window, &mut Context<Self>)| {
                        let (panel, id) = (panel.clone(), id.clone());
                        PopupMenuItem::new(label)
                            .on_click(move |_, window, cx| panel.update(cx, |p, cx| act(p, &id, window, cx)))
                    };
                menu.item(item("Fade to This Snapshot", |p, id, _, cx| p.go(id, false, cx)))
                    .item(item("Cut to This Snapshot", |p, id, _, cx| p.go(id, true, cx)))
                    .separator()
                    .item(item("Edit", |p, id, window, cx| p.open(id.into(), window, cx)))
                    .item(item("Update to Current Levels", |p, id, _, cx| {
                        p.recapture(id, cx)
                    }))
                    .item(item("Duplicate", |p, id, _, cx| p.duplicate(id, cx)))
                    .item(item("Move Up", |p, id, _, cx| p.shift(id, false, cx)).disabled(index == 0))
                    .item(item("Move Down", |p, id, _, cx| p.shift(id, true, cx)).disabled(last))
                    .separator()
                    .item(item("Delete…", |p, id, window, cx| p.delete(id, window, cx)).danger())
            }
        };
        let summary = div()
            .id("summary")
            .flex()
            .items_center()
            .gap_1p5()
            .px_2()
            .py_1p5()
            .hover(|s| s.bg(theme.accent.opacity(0.4)))
            .child(
                Icon::new(if is_open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .size(px(14.))
                .text_color(theme.muted_foreground),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .gap_1p5()
                            .text_xs()
                            .font_medium()
                            .child(
                                div()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_color(theme.muted_foreground)
                                    .child(format!("{}", index + 1)),
                            )
                            .child(div().min_w_0().truncate().child(snapshot.name.clone())),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .text_size(px(10.))
                            .text_color(theme.muted_foreground)
                            .child(format!("{count} ch · {time} s"))
                            .when(matches, |el| {
                                el.child(
                                    div()
                                        .font_semibold()
                                        .text_color(rgb(color::GREEN_BRIGHT))
                                        .child("Current"),
                                )
                            }),
                    ),
            )
            .child(
                Key::new("go", if progress.is_some() { "STOP" } else { "GO" })
                    .w(px(56.))
                    .h(px(28.))
                    .text_size(px(11.))
                    .lit(true, color::VIOLET, color::WHITE)
                    .fading(progress)
                    .disabled(count == 0)
                    .tooltip(match progress {
                        Some(_) => "Stop this fade where it is".into(),
                        None => format!("Fade to this snapshot over {time} s · Shift-click to cut"),
                    })
                    .on_click(cx.listener({
                        let id = id.clone();
                        move |this, event: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            match progress {
                                Some(_) => this.stop(&id, cx),
                                None => this.go(&id, event.modifiers().shift, cx),
                            }
                        }
                    })),
            )
            .on_click(cx.listener({
                let id = id.clone();
                move |this, _, window, cx| {
                    if is_open {
                        this.editor = None;
                        cx.notify();
                    } else {
                        this.open(id.clone(), window, cx);
                    }
                }
            }))
            .context_menu(menu);
        div()
            .id(SharedString::from(id))
            .flex_shrink_0()
            .border_b_1()
            .border_color(theme.border)
            .relative()
            .when(matches, |el| {
                el.bg(rgb(color::GREEN_BRIGHT).opacity(0.06)).child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(2.))
                        .bg(rgb(color::GREEN_BRIGHT)),
                )
            })
            .child(summary)
            .children(editor)
    }

    fn editor_body(
        &self,
        editor: &Editor,
        snapshot: &Snapshot,
        index: usize,
        last: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = snapshot.id.clone();
        let tool = |key: &'static str,
                    icon: IconName,
                    tip: &'static str,
                    act: fn(&mut Self, &str, &mut Window, &mut Context<Self>)| {
            let id = id.clone();
            Button::new(key)
                .icon(icon)
                .xsmall()
                .ghost()
                .tooltip(tip)
                .on_click(cx.listener(move |this, _, window, cx| act(this, &id, window, cx)))
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .px_2()
            .pb_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&editor.name).xsmall().aria_label("Snapshot name")),
                    )
                    .child(div().w(px(48.)).child(editor.seconds.clone()))
                    .child(caption("s", cx).text_xs()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        tool(
                            "update",
                            IconName::RefreshCw,
                            "Replace every level with the fader's current level",
                            |p, id, _, cx| p.recapture(id, cx),
                        )
                        .label("Update")
                        .outline(),
                    )
                    .child(tool("duplicate", IconName::Copy, "Duplicate", |p, id, _, cx| {
                        p.duplicate(id, cx)
                    }))
                    .child(
                        tool("up", IconName::ArrowUp, "Move up", |p, id, _, cx| {
                            p.shift(id, false, cx)
                        })
                        .disabled(index == 0),
                    )
                    .child(
                        tool("down", IconName::ArrowDown, "Move down", |p, id, _, cx| {
                            p.shift(id, true, cx)
                        })
                        .disabled(last),
                    )
                    .child(div().flex_1())
                    .child(tool("delete", IconName::Trash, "Delete", |p, id, window, cx| {
                        p.delete(id, window, cx);
                    })),
            )
            .child(self.levels(editor, snapshot, cx))
    }

    fn levels(
        &self,
        editor: &Editor,
        snapshot: &Snapshot,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let layout: MixerLayout = self.hub.device.read(cx).layout().clone();
        let shown = self
            .hub
            .settings
            .read(cx)
            .get()
            .inputs_shown
            .unwrap_or(usize::MAX);
        let mut channels: Vec<Channel> = snapshot.levels.keys().cloned().collect();
        if editor.show_all {
            let more = layout
                .inputs
                .iter()
                .take(shown)
                .chain(&layout.media)
                .chain(&layout.outputs);
            channels.extend(more.map(|s| s.channel.clone()));
        }
        channels.sort_by_key(Channel::order);
        channels.dedup();
        let rows: Vec<_> = channels
            .into_iter()
            .enumerate()
            .map(|(i, ch)| self.level_row(i, ch, &layout, editor, cx).into_any_element())
            .collect();
        let show_all = editor.show_all;
        let theme = cx.theme();
        div()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .px_2()
                    .py_1()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(heading("Channel", cx))
                    .child(heading("Saved dB · Live", cx)),
            )
            .when(rows.is_empty(), |el| {
                el.child(empty("No channels in this snapshot", cx).p_2())
            })
            .children(rows)
            .child(
                div().flex().justify_center().p(px(2.)).child(
                    Button::new("more")
                        .icon(if show_all { IconName::Minus } else { IconName::Plus })
                        .label(if show_all {
                            "Hide channels not in snapshot"
                        } else {
                            "Add channels"
                        })
                        .xsmall()
                        .ghost()
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(editor) = &mut this.editor {
                                editor.show_all = !editor.show_all;
                                cx.notify();
                            }
                        })),
                ),
            )
    }

    fn level_row(
        &self,
        index: usize,
        ch: Channel,
        layout: &MixerLayout,
        editor: &Editor,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let field = editor.levels.get(&ch).cloned();
        let included = field.is_some();
        let live = self.hub.fades.read(cx).level(&ch, cx);
        let use_live = {
            let (id, ch) = (editor.id.clone(), ch.clone());
            move |this: &mut Self, cx: &mut Context<Self>| {
                // A channel can be added before its level is known.
                this.set_level(&id, &ch, Some(live.unwrap_or(0.)), cx);
            }
        };
        let include = {
            let (id, ch, use_live) = (editor.id.clone(), ch.clone(), use_live.clone());
            cx.listener(move |this, on: &bool, _, cx| match on {
                true => use_live(this, cx),
                false => this.set_level(&id, &ch, None, cx),
            })
        };
        div()
            .id(("level", index))
            .flex()
            .items_center()
            .gap_1p5()
            .px_2()
            .py(px(2.))
            .text_size(px(11.))
            .child(
                Checkbox::new("include")
                    .xsmall()
                    .accessibility_label(format!("Include {ch}"))
                    .checked(included)
                    .on_click(include),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(!included, |el| el.opacity(0.5))
                    .child(layout.label(&ch)),
            )
            .child(match field {
                Some(field) => div().w(px(60.)).child(field),
                None => div().w(px(60.)).text_center().opacity(0.5).child("—"),
            })
            .child(
                Key::new("live", live.map_or("—".into(), fmt_db))
                    .tooltip("Live level · click to use it")
                    .w(px(44.))
                    .font_family(cx.theme().mono_font_family.clone())
                    .disabled(live.is_none())
                    .on_click(cx.listener(move |this, _, _, cx| use_live(this, cx))),
            )
    }
}

impl Render for SnapshotsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Compared with the levels the TriCaster reports, so a snapshot is
        // current only once the mixer has landed there.
        let device = self.hub.device.read(cx);
        let snapshots = self.snapshots(cx).to_vec();
        let matches: Vec<bool> = snapshots
            .iter()
            .map(|s| s.matches(|ch| device.volume(ch)))
            .collect();
        let current: Vec<_> = snapshots
            .iter()
            .zip(&matches)
            .filter(|(_, m)| **m)
            .map(|(s, _)| s)
            .collect();
        let header = self.header(&current, cx).into_any_element();
        let rows: Vec<_> = (0..snapshots.len())
            .map(|i| {
                self.row(i, i + 1 == snapshots.len(), matches[i], cx)
                    .into_any_element()
            })
            .collect();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().group_box)
            .child(header)
            .child(
                div().flex_1().min_h_0().child(
                    div()
                        .id("rows")
                        .size_full()
                        .when(rows.is_empty(), |el| {
                            el.child(empty(
                                "Set the faders, then press Capture. Press GO on a snapshot to fade the mixer to it.",
                                cx,
                            ))
                        })
                        .children(rows)
                        .overflow_y_scrollbar(),
                ),
            )
    }
}
