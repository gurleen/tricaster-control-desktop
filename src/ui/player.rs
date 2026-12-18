//! Controls shared by the Sound player and the DDRs.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme as _,
        menu::{ContextMenuExt as _, PopupMenuItem},
        scroll::ScrollableElement as _,
        tooltip::Tooltip,
    },
    prelude::FluentBuilder as _,
    *,
};

use super::widgets::{Key, color, empty};
use crate::{
    model::{Hub, Playback},
    tricaster::{
        Player, PlayerCommand, Status,
        player::{Clip, fmt_clock},
    },
};

/// Click handler that sends a command to a player.
pub fn sends(
    player: Player,
    command: PlayerCommand,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    move |_, _, cx| send(player, command.clone(), cx)
}

pub fn send(player: Player, command: PlayerCommand, cx: &mut App) {
    Hub::get(cx)
        .media
        .update(cx, |media, cx| media.send(player, command, cx));
}

/// Plays a clip of the current bank. The Sound player fades unless `cut`.
pub fn play_clip(player: Player, index: usize, cut: bool, cx: &mut App) {
    if player == Player::Sound {
        Hub::get(cx)
            .sound
            .update(cx, |s, cx| s.play(Playback::Clip(index), cut, cx));
    } else {
        send(player, PlayerCommand::Cue(index), cx);
        send(player, PlayerCommand::Play, cx);
    }
}

/// Plays a file from the library, which also adds it to the bank.
pub fn play_file(player: Player, path: String, cut: bool, cx: &mut App) {
    if player == Player::Sound {
        Hub::get(cx)
            .sound
            .update(cx, |s, cx| s.play(Playback::File(path), cut, cx));
    } else {
        send(player, PlayerCommand::PlayFile(path), cx);
    }
}

/// Loop, autoplay and single switches.
pub fn modes(player: Player, cx: &App) -> Div {
    use PlayerCommand::*;
    let hub = Hub::get(cx);
    let device = hub.device.read(cx);
    let key = |label: &'static str, mode: &str, tip: &'static str, command| {
        Key::new(label, label)
            .tooltip(tip)
            .lit(
                device.flag(&format!("{player}_{mode}_mode_toggle")),
                color::SKY,
                color::WHITE,
            )
            .on_click(sends(player, command))
    };
    div()
        .flex()
        .gap(px(2.))
        .child(key("LOOP", "loop", "Loop", ToggleLoop))
        .child(key(
            "AUTO",
            "autoplay",
            "Autoplay: play when this is taken to program",
            ToggleAutoplay,
        ))
        .child(key(
            "SINGLE",
            "single",
            "Single: stop at the end of each clip (off: play through the bank)",
            ToggleSingle,
        ))
}

/// Switches between banks: arrows and a numbered key for each.
pub fn banks(player: Player, cx: &App) -> Div {
    let hub = Hub::get(cx);
    let current = hub.media.read(cx).bank(player);
    // The current bank always shows, even past the number asked for.
    let count = hub.settings.read(cx).get().bank_count.max(current + 1);
    let arrow = |id: &'static str, name: &'static str, icon, command| {
        Key::new(id, name)
            .icon(icon, 12.)
            .px(px(3.))
            .on_click(sends(player, command))
    };
    let theme = cx.theme();
    let (fill, text) = (theme.primary, theme.primary_foreground);
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(2.))
        .child(arrow(
            "previous-bank",
            "Previous bank",
            IconName::ChevronLeft,
            PlayerCommand::PreviousBank,
        ))
        .children((0..count).map(|i| {
            Key::new(("bank", i), format!("{}", i + 1))
                .tooltip(format!("Bank {}", i + 1))
                .min_w(px(20.))
                .px(px(4.))
                .when(i == current, |key| key.bg(fill).text_color(text))
                .on_click(sends(player, PlayerCommand::SelectBank(i)))
        }))
        .child(arrow(
            "next-bank",
            "Next bank",
            IconName::ChevronRight,
            PlayerCommand::NextBank,
        ))
}

/// Number of clips and their total length.
pub fn totals(player: Player, cx: &App) -> String {
    let hub = Hub::get(cx);
    let clips = hub.media.read(cx).clips(player);
    let total: f64 = clips.iter().map(|c| c.length).sum();
    let noun = if clips.len() == 1 { "clip" } else { "clips" };
    format!("{} {noun} · {}", clips.len(), fmt_clock(total))
}

/// Position in the clip. Click to jump.
#[derive(IntoElement)]
pub struct Progress(pub Player);

impl RenderOnce for Progress {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let player = self.0;
        let hub = Hub::get(cx);
        let media = hub.media.read(cx);
        let (elapsed, remaining) = media
            .timecode(player)
            .map_or((0., 0.), |t| (t.elapsed, t.remaining));
        let playing = media.is_playing(player, cx);
        let total = elapsed + remaining;
        let part = if total > 0. { (elapsed / total) as f32 } else { 0. };
        let bounds = window
            .use_keyed_state(("progress", player as usize), cx, |_, _| {
                Rc::new(Cell::new(Bounds::<Pixels>::default()))
            })
            .read(cx)
            .clone();
        let track = bounds.clone();
        let theme = cx.theme();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .id("track")
                    .relative()
                    .h(px(8.))
                    .w_full()
                    .rounded(px(4.))
                    .overflow_hidden()
                    .bg(theme.secondary)
                    .child(
                        canvas(move |b, _, _| track.set(b), |_, _, _, _| {})
                            .absolute()
                            .size_full(),
                    )
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left_0()
                            .w(relative(part.clamp(0., 1.)))
                            .bg(if playing {
                                rgb(color::GREEN_BRIGHT).into()
                            } else {
                                theme.muted_foreground
                            }),
                    )
                    .tooltip(|window, cx| Tooltip::new("Click to jump").build(window, cx))
                    .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                        let bounds = bounds.get();
                        if total > 0. && bounds.size.width > px(0.) {
                            let at = (event.position.x - bounds.left()) / bounds.size.width;
                            let seconds = (f64::from(at).clamp(0., 1.) * total * 100.).round() / 100.;
                            send(player, PlayerCommand::Seek(seconds), cx);
                        }
                    }),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(px(11.))
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.muted_foreground)
                    .child(fmt_clock(elapsed))
                    .child(format!("-{}", fmt_clock(remaining))),
            )
    }
}

// ---- clip list ------------------------------------------------------------------

/// Clips in a player's bank. Click cues, double-click plays, dragging reorders.
pub struct ClipList {
    hub: Hub,
    player: Player,
    thumbnails: bool,
    scroll: UniformListScrollHandle,
    current: Option<usize>,
    /// Gap the dragged clip would go into.
    drop_at: Option<usize>,
}

#[derive(Clone)]
struct DraggedClip {
    player: Player,
    index: usize,
    name: SharedString,
}

/// Follows the pointer during a drag.
pub struct DragLabel(pub SharedString);

impl Render for DragLabel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .px_2()
            .py_1()
            .rounded(theme.radius)
            .bg(theme.popover)
            .border_1()
            .border_color(theme.border)
            .text_xs()
            .text_color(theme.popover_foreground)
            .child(self.0.clone())
    }
}

impl ClipList {
    pub fn new(player: Player, cx: &mut Context<Self>) -> Self {
        let hub = Hub::get(cx);
        cx.observe(&hub.media, |this, media, cx| {
            let current = media.read(cx).current_clip(this.player);
            let exists = current < media.read(cx).clips(this.player).len();
            if exists && this.current.replace(current) != Some(current) {
                this.scroll.scroll_to_item(current, ScrollStrategy::Nearest);
            }
            cx.notify();
        })
        .detach();
        cx.observe(&hub.device, |_, _, cx| cx.notify()).detach();
        Self {
            hub,
            player,
            thumbnails: false,
            scroll: UniformListScrollHandle::new(),
            current: None,
            drop_at: None,
        }
    }

    pub fn set_thumbnails(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.thumbnails != on {
            self.thumbnails = on;
            if on {
                cx.observe(&self.hub.thumbnails, |_, _, cx| cx.notify()).detach();
            }
            cx.notify();
        }
    }

    fn move_clip(&self, from: usize, to: usize, cx: &mut Context<Self>) {
        self.hub
            .media
            .update(cx, |media, cx| media.move_clip(self.player, from, to, cx));
    }

    fn drag_over(&mut self, index: usize, event: &DragMoveEvent<DraggedClip>, cx: &mut Context<Self>) {
        let pointer = event.event.position;
        if event.drag(cx).player != self.player || !event.bounds.contains(&pointer) {
            return;
        }
        let gap = if pointer.y < event.bounds.center().y {
            index
        } else {
            index + 1
        };
        if self.drop_at.replace(gap) != Some(gap) {
            cx.notify();
        }
    }

    fn drop_clip(&mut self, clip: &DraggedClip, cx: &mut Context<Self>) {
        if let Some(gap) = self.drop_at.take()
            && clip.player == self.player
        {
            let to = if gap > clip.index { gap - 1 } else { gap };
            self.move_clip(clip.index, to, cx);
        }
        cx.notify();
    }

    fn row(
        &self,
        index: usize,
        clip: &Clip,
        count: usize,
        playing: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let player = self.player;
        let is_current = self.current == Some(index);
        let live = is_current && playing;
        let fades = player == Player::Sound && self.hub.settings.read(cx).get().sound_fade;
        let picture = self.thumbnails.then(|| thumbnail(&self.hub, &clip.path, cx));
        let gap = self.drop_at.filter(|_| cx.has_active_drag());
        let theme = cx.theme();
        let group = SharedString::from(format!("clip-{index}"));
        let name = SharedString::from(clip.name.clone());
        let path = clip.path.clone();
        let nudge = |id: &'static str, name: &'static str, icon, to: Option<usize>| {
            Key::new(id, name)
                .icon(icon, 11.)
                .h(px(16.))
                .px(px(2.))
                .disabled(to.is_none())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(to) = to {
                        this.move_clip(index, to, cx);
                    }
                }))
        };
        let (earlier, later) = (index.checked_sub(1), Some(index + 1).filter(|i| *i < count));
        div()
            .id(("clip", index))
            .group(group.clone())
            .relative()
            .flex()
            .items_center()
            .gap_2()
            .w_full()
            .h(px(if self.thumbnails { 36. } else { 24. }))
            .px_2()
            .text_size(px(11.))
            .text_color(if is_current {
                theme.foreground
            } else {
                theme.muted_foreground
            })
            .when(live, |el| el.bg(rgb(color::GREEN_BRIGHT).opacity(0.15)))
            .when(is_current && !live, |el| el.bg(theme.primary.opacity(0.1)))
            .when(!is_current, |el| {
                el.hover(|s| s.bg(theme.accent.opacity(0.5)).text_color(theme.foreground))
            })
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(20.))
                    .text_right()
                    .font_family(theme.mono_font_family.clone())
                    .child(format!("{}", index + 1)),
            )
            .children(picture.map(|picture| {
                picture.when(is_current, |el| {
                    el.border_2().border_color(if live {
                        rgb(color::GREEN_BRIGHT).into()
                    } else {
                        theme.primary
                    })
                })
            }))
            .child(div().flex_1().min_w_0().truncate().child(name.clone()))
            .child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .font_family(theme.mono_font_family.clone())
                    .child(fmt_clock(clip.length))
                    .child(
                        // Over the end of the name, so it takes no room until it shows.
                        div()
                            .absolute()
                            .right(relative(1.))
                            .top(px(-4.))
                            .py(px(2.))
                            .flex()
                            .gap(px(2.))
                            .px_1()
                            .rounded(px(4.))
                            .bg(theme.background)
                            .invisible()
                            .group_hover(group.clone(), |s| s.visible())
                            .child(nudge("up", "Move up", IconName::ChevronUp, earlier))
                            .child(nudge("down", "Move down", IconName::ChevronDown, later))
                            .child(
                                Key::new("play", "Play")
                                    .icon(IconName::Play, 11.)
                                    .h(px(16.))
                                    .px(px(4.))
                                    .when(fades, |key| key.tooltip("Play with fade · Shift-click to cut"))
                                    .on_click(move |event, _, cx| {
                                        cx.stop_propagation();
                                        play_clip(player, index, event.modifiers().shift, cx);
                                    }),
                            ),
                    ),
            )
            .when_some(gap, |el, gap| {
                let line = div().absolute().left_0().right_0().h(px(2.)).bg(theme.primary);
                el.when(gap == index, |el| el.child(line.top_0())).when(
                    gap == count && index + 1 == count,
                    |el| {
                        el.child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom_0()
                                .h(px(2.))
                                .bg(theme.primary),
                        )
                    },
                )
            })
            .on_click(move |event, _, cx| match event.click_count() {
                1 => send(player, PlayerCommand::Cue(index), cx),
                2 => play_clip(player, index, event.modifiers().shift, cx),
                _ => {}
            })
            .on_drag(DraggedClip { player, index, name }, |clip, _, _, cx| {
                cx.new(|_| DragLabel(clip.name.clone()))
            })
            .on_drag_move(cx.listener(move |this, event, _, cx| this.drag_over(index, event, cx)))
            .context_menu({
                let list = cx.entity();
                move |menu, _, _| {
                    let item = |label: &'static str, act: Rc<dyn Fn(&mut App)>| {
                        PopupMenuItem::new(label).on_click(move |_, _, cx| act(cx))
                    };
                    let shift = |to: Option<usize>| -> Rc<dyn Fn(&mut App)> {
                        let list = list.clone();
                        Rc::new(move |cx| {
                            if let Some(to) = to {
                                list.update(cx, |list, cx| list.move_clip(index, to, cx));
                            }
                        })
                    };
                    let path = path.clone();
                    menu.item(item(
                        "Cue",
                        Rc::new(move |cx| send(player, PlayerCommand::Cue(index), cx)),
                    ))
                    .item(item(
                        "Play",
                        Rc::new(move |cx| play_clip(player, index, false, cx)),
                    ))
                    .when(player == Player::Sound, |menu| {
                        menu.item(item(
                            "Play Without Fade",
                            Rc::new(move |cx| play_clip(player, index, true, cx)),
                        ))
                    })
                    .separator()
                    .item(item("Move Up", shift(earlier)).disabled(earlier.is_none()))
                    .item(item("Move Down", shift(later)).disabled(later.is_none()))
                    .item(item("Move to Top", shift(earlier.map(|_| 0))).disabled(earlier.is_none()))
                    .item(item("Move to Bottom", shift(later.map(|_| count - 1))).disabled(later.is_none()))
                    .separator()
                    .item(item(
                        "Copy File Path",
                        Rc::new(move |cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
                        }),
                    ))
                }
            })
    }
}

/// Small picture of a media file, black until it loads.
pub fn thumbnail(hub: &Hub, path: &str, cx: &mut App) -> Div {
    let picture = hub.thumbnails.update(cx, |t, cx| t.get(path, cx));
    div()
        .flex_shrink_0()
        .w(px(48.))
        .h(px(27.))
        .rounded(px(2.))
        .overflow_hidden()
        .bg(black().opacity(0.6))
        .children(picture.map(|p| img(p).size_full().object_fit(ObjectFit::Cover)))
}

impl Render for ClipList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let media = self.hub.media.read(cx);
        let (count, loaded) = (
            media.clips(self.player).len(),
            media.playlist(self.player).is_some(),
        );
        let root = div()
            .id("clips")
            .relative()
            .size_full()
            .on_drop(cx.listener(|this, clip: &DraggedClip, _, cx| this.drop_clip(clip, cx)));
        if count == 0 {
            let text = match (loaded, media.playlist_error.is_some()) {
                (true, _) => "This bank is empty",
                (false, true) => "",
                (false, false) if self.hub.device.read(cx).status() == Status::Idle => "Not connected",
                (false, false) => "Loading…",
            };
            return root.child(empty(text, cx)).into_any_element();
        }
        root.child(
            uniform_list(
                "list",
                count,
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    let media = this.hub.media.read(cx);
                    let playing = media.is_playing(this.player, cx);
                    let clips = media.clips(this.player).to_vec();
                    range
                        .filter_map(|i| Some(this.row(i, clips.get(i)?, clips.len(), playing, cx)))
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.scroll)
            .size_full(),
        )
        .vertical_scrollbar(&self.scroll)
        .into_any_element()
    }
}
