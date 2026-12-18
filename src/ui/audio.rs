//! Audio page: the mixer, with the Sound player and snapshots docked around it.

use std::collections::HashMap;

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme as _, Selectable as _, Sizable as _,
        button::{Button, ButtonVariants as _},
        menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem},
        resizable::{ResizableState, h_resizable, resizable_panel, v_resizable},
        scroll::ScrollableElement as _,
        tooltip::Tooltip,
    },
    prelude::FluentBuilder as _,
    *,
};

use super::{
    snapshots::SnapshotsPanel,
    sound::SoundPanel,
    strip::{self, Kind, Strip},
    widgets::{Format, ValueChanged, ValueField, caption, divider, heading, stepper, toolbar},
};
use crate::{
    model::{Hub, Settings},
    tricaster::{Channel, Shortcut, mixer},
};

pub const MEMORIES: usize = 8;

pub struct AudioPage {
    hub: Hub,
    strips: HashMap<Channel, Entity<Strip>>,
    layout: mixer::MixerLayout,
    fade_seconds: Entity<ValueField>,
    snapshots: Entity<SnapshotsPanel>,
    sound: Entity<SoundPanel>,
    scroll: ScrollHandle,
}

impl AudioPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hub = Hub::get(cx);
        let seconds = hub.settings.read(cx).get().fade_seconds;
        let fade_seconds =
            cx.new(|cx| ValueField::new("Fade time in seconds", seconds, Format::SECONDS, window, cx));
        cx.subscribe(&fade_seconds, |this, _, ValueChanged(v), cx| {
            this.edit(cx, |s| s.fade_seconds = *v);
        })
        .detach();
        cx.observe_in(&hub.settings, window, |this, settings, window, cx| {
            let seconds = settings.read(cx).get().fade_seconds;
            this.fade_seconds.update(cx, |f, cx| f.sync(seconds, window, cx));
            cx.notify();
        })
        .detach();
        cx.observe(&hub.device, |this, device, cx| {
            if *device.read(cx).layout() != this.layout {
                this.load_layout(cx);
            }
        })
        .detach();
        let mut this = Self {
            hub,
            strips: HashMap::new(),
            layout: mixer::MixerLayout::default(),
            fade_seconds,
            snapshots: cx.new(|cx| SnapshotsPanel::new(window, cx)),
            sound: cx.new(|cx| SoundPanel::new(window, cx)),
            scroll: ScrollHandle::new(),
        };
        this.load_layout(cx);
        this
    }

    fn load_layout(&mut self, cx: &mut Context<Self>) {
        let layout = self.hub.device.read(cx).layout().clone();
        let mut old = std::mem::take(&mut self.strips);
        for (strips, kind) in [
            (&layout.inputs, Kind::Input),
            (&layout.media, Kind::Media),
            (&layout.outputs, Kind::Output),
        ] {
            for s in strips {
                let label = SharedString::from(s.label.clone());
                let strip = old
                    .remove(&s.channel)
                    .unwrap_or_else(|| cx.new(|cx| Strip::new(s.channel.clone(), label.clone(), kind, cx)));
                strip.update(cx, |strip, cx| strip.set_label(label, cx));
                self.strips.insert(s.channel.clone(), strip);
            }
        }
        self.layout = layout;
        cx.notify();
    }

    fn edit(&self, cx: &mut Context<Self>, change: impl FnOnce(&mut Settings)) {
        self.hub.settings.update(cx, |s, cx| s.edit(cx, change));
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.hub.settings.read(cx).get();
        let total = self.layout.inputs.len();
        let shown = settings.inputs_shown.unwrap_or(total).min(total);
        let (sound, snapshots) = (settings.show_sound, settings.show_snapshots);
        let media_shown = self
            .layout
            .media
            .iter()
            .filter(|s| settings.is_media_shown(&s.channel))
            .count();
        let (page, hub, media) = (cx.weak_entity(), self.hub.clone(), self.layout.media.clone());
        let stopped = self.hub.device.clone();

        toolbar(cx)
            .child(caption("Inputs", cx))
            .child(stepper(
                "inputs",
                "inputs",
                format!("{shown}/{total}"),
                (shown > 1, shown < total),
                move |up, _, cx| {
                    let n = if up {
                        shown + 1
                    } else {
                        shown.saturating_sub(1).max(1)
                    };
                    let _ = page.update(cx, |page, cx| {
                        page.edit(cx, |s| s.inputs_shown = (n < total).then_some(n));
                    });
                },
            ))
            .when(shown < total, |el| {
                el.child(
                    Button::new("all-inputs")
                        .label("All")
                        .xsmall()
                        .ghost()
                        .on_click(cx.listener(|this, _, _, cx| this.edit(cx, |s| s.inputs_shown = None))),
                )
            })
            .child(
                Button::new("media-strips")
                    .label(format!("Media {media_shown}/{}", media.len()))
                    .dropdown_caret(true)
                    .xsmall()
                    .ghost()
                    .tooltip("Choose which media strips to show")
                    .dropdown_menu(move |mut menu, _, cx| {
                        for strip in &media {
                            let (hub, ch) = (hub.clone(), strip.channel.clone());
                            let on = hub.settings.read(cx).get().is_media_shown(&ch);
                            menu = menu.item(PopupMenuItem::new(strip.label.clone()).checked(on).on_click(
                                move |_, _, cx| {
                                    hub.settings
                                        .update(cx, |s, cx| s.edit(cx, |s| s.toggle_media(&ch)));
                                },
                            ));
                        }
                        menu
                    }),
            )
            .child(divider(cx))
            .child(
                div()
                    .id("fade-caption")
                    .flex_shrink_0()
                    .child(caption("Fade", cx))
                    .tooltip(|window, cx| {
                        Tooltip::new("Time each strip's FADE key takes to reach -∞").build(window, cx)
                    }),
            )
            .child(div().flex_shrink_0().w(px(48.)).child(self.fade_seconds.clone()))
            .child(caption("s", cx))
            .child(div().flex_1())
            .child(caption("Memory", cx))
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .gap(px(2.))
                    .children((0..MEMORIES).map(memory_button)),
            )
            .child(divider(cx))
            .child(
                Button::new("clear-solo")
                    .label("Clear solo")
                    .xsmall()
                    .ghost()
                    .on_click(move |_, _, cx| stopped.update(cx, |d, cx| d.send(Shortcut::ClearSolo, cx))),
            )
            .child(
                Button::new("sound-panel")
                    .icon(IconName::PanelBottom)
                    .xsmall()
                    .ghost()
                    .selected(sound)
                    .tooltip("Show or hide the Sound player")
                    .on_click(cx.listener(|this, _, _, cx| this.edit(cx, |s| s.show_sound ^= true))),
            )
            .child(
                Button::new("snapshots-panel")
                    .icon(IconName::PanelRight)
                    .xsmall()
                    .ghost()
                    .selected(snapshots)
                    .tooltip("Show or hide snapshots")
                    .on_click(cx.listener(|this, _, _, cx| this.edit(cx, |s| s.show_snapshots ^= true))),
            )
    }

    fn section<'a>(
        &self,
        title: &str,
        strips: impl Iterator<Item = &'a mixer::Strip>,
        cx: &App,
    ) -> Option<Div> {
        let views: Vec<_> = strips
            .filter_map(|s| self.strips.get(&s.channel))
            .map(|strip| {
                strip.clone().cached(
                    StyleRefinement::default()
                        .flex_shrink_0()
                        .w(px(strip::WIDTH))
                        .h_full(),
                )
            })
            .collect();
        if views.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .h_full()
                .gap_1()
                .child(heading(title, cx))
                .child(div().flex().flex_1().min_h_0().gap_1().children(views)),
        )
    }

    fn mixer(&self, cx: &App) -> impl IntoElement {
        let settings = self.hub.settings.read(cx).get();
        let inputs = self
            .layout
            .inputs
            .iter()
            .take(settings.inputs_shown.unwrap_or(usize::MAX));
        let media = self
            .layout
            .media
            .iter()
            .filter(|s| settings.is_media_shown(&s.channel));
        div()
            .flex()
            .size_full()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(
                        div()
                            .id("strips")
                            .flex()
                            .size_full()
                            .gap_3()
                            .px_3()
                            .pt_2()
                            .pb(px(14.))
                            .overflow_x_scroll()
                            .track_scroll(&self.scroll)
                            .children(self.section("Inputs", inputs, cx))
                            .children(self.section("Media", media, cx)),
                    )
                    .horizontal_scrollbar(&self.scroll),
            )
            .child(
                // Master and the outputs stay in view however far the inputs scroll.
                div()
                    .flex_shrink_0()
                    .h_full()
                    .px_3()
                    .pt_2()
                    .pb(px(14.))
                    .border_l_1()
                    .border_color(cx.theme().border)
                    .children(self.section("Outputs", self.layout.outputs.iter(), cx)),
            )
    }
}

fn memory_button(slot: usize) -> impl IntoElement {
    div()
        .id(("memory-slot", slot))
        .child(
            Button::new(("memory", slot))
                .label(format!("{}", slot + 1))
                .xsmall()
                .outline()
                .tooltip(format!(
                    "Click to recall memory {0} · Shift-click to store",
                    slot + 1
                ))
                .on_click(move |event, _, cx| memory(slot, event.modifiers().shift, cx)),
        )
        .context_menu(move |menu, _, _| {
            let item = |label: String, store| {
                PopupMenuItem::new(label).on_click(move |_, _, cx| memory(slot, store, cx))
            };
            menu.item(item(format!("Recall Memory {}", slot + 1), false))
                .item(item(format!("Store to Memory {}", slot + 1), true))
        })
}

pub fn memory(slot: usize, store: bool, cx: &mut App) {
    let shortcut = if store {
        Shortcut::StoreMemory(slot)
    } else {
        Shortcut::RecallMemory(slot)
    };
    Hub::get(cx).device.update(cx, |d, cx| d.send(shortcut, cx));
}

fn second_panel(state: &Entity<ResizableState>, cx: &App) -> Option<f32> {
    state
        .read(cx)
        .sizes()
        .get(1)
        .map(|s| f32::from(*s))
        .filter(|s| *s > 0.)
}

impl Render for AudioPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.hub.settings.read(cx).get();
        let (show_sound, sound_height) = (settings.show_sound, settings.sound_height);
        let (show_snapshots, snapshots_width) = (settings.show_snapshots, settings.snapshots_width);
        let store = self.hub.settings.clone();
        let left = v_resizable("mixer-and-sound")
            .child(
                resizable_panel()
                    .size_range(px(260.)..Pixels::MAX)
                    .child(self.mixer(cx)),
            )
            .child(
                resizable_panel()
                    .size(px(sound_height))
                    .size_range(px(196.)..px(480.))
                    .fixed()
                    .visible(show_sound)
                    .child(self.sound.clone()),
            )
            .on_resize({
                let store = store.clone();
                move |state, _, cx| {
                    if let Some(height) = second_panel(state, cx) {
                        store.update(cx, |s, cx| s.edit(cx, |s| s.sound_height = height));
                    }
                }
            });
        div().size_full().flex().flex_col().child(self.toolbar(cx)).child(
            div().flex_1().min_h_0().child(
                h_resizable("mixer-and-snapshots")
                    .child(resizable_panel().size_range(px(420.)..Pixels::MAX).child(left))
                    .child(
                        resizable_panel()
                            .size(px(snapshots_width))
                            .size_range(px(260.)..px(560.))
                            .fixed()
                            .visible(show_snapshots)
                            .child(self.snapshots.clone()),
                    )
                    .on_resize(move |state, _, cx| {
                        if let Some(width) = second_panel(state, cx) {
                            store.update(cx, |s, cx| s.edit(cx, |s| s.snapshots_width = width));
                        }
                    }),
            ),
        )
    }
}
