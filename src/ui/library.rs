//! "Add files": the TriCaster's media library in a popover.

use std::collections::HashSet;

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme as _, Disableable as _, Sizable as _,
        button::{Button, ButtonVariants as _},
        input::{Input, InputEvent, InputState},
        popover::Popover,
        scroll::ScrollableElement as _,
        tooltip::Tooltip,
    },
    prelude::FluentBuilder as _,
    *,
};

use super::{
    player::{play_file, send, thumbnail},
    widgets::{Key, color, empty, warning},
};
use crate::{
    model::Hub,
    tricaster::{
        Player, PlayerCommand,
        library::{File, Kind},
    },
};

/// Button that opens the library for one player.
pub struct LibraryButton {
    player: Player,
    open: bool,
    list: Entity<LibraryList>,
}

impl LibraryButton {
    pub fn new(player: Player, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let list = cx.new(|cx| LibraryList::new(player, window, cx));
        cx.subscribe(&list, |this, _, _: &DismissEvent, cx| {
            this.open = false;
            cx.notify();
        })
        .detach();
        Self {
            player,
            open: false,
            list,
        }
    }

    fn set_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.open = open;
        if open {
            self.list.update(cx, |list, cx| list.opened(window, cx));
        }
        cx.notify();
    }
}

impl Render for LibraryButton {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = self.list.clone();
        // Open towards the middle of the window.
        let anchor = match self.player {
            Player::Sound => Anchor::BottomRight,
            Player::Ddr1 | Player::Ddr2 => Anchor::TopLeft,
            _ => Anchor::TopRight,
        };
        Popover::new("library")
            .anchor(anchor)
            .open(self.open)
            .on_open_change(cx.listener(|this, open, window, cx| this.set_open(*open, window, cx)))
            .trigger(
                Button::new("add-files")
                    .icon(IconName::FolderOpen)
                    .label("Add files")
                    .xsmall()
                    .ghost(),
            )
            .content(move |_, _, _| list.clone())
    }
}

struct LibraryList {
    hub: Hub,
    player: Player,
    search: Entity<InputState>,
    kinds: Vec<Kind>,
    /// Files added since the popover was opened.
    added: HashSet<String>,
    scroll: UniformListScrollHandle,
}

impl EventEmitter<DismissEvent> for LibraryList {}

impl LibraryList {
    fn new(player: Player, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hub = Hub::get(cx);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search the TriCaster's media"));
        cx.subscribe(&search, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }
        })
        .detach();
        cx.observe(&hub.media, |_, _, cx| cx.notify()).detach();
        cx.observe(&hub.thumbnails, |_, _, cx| cx.notify()).detach();
        Self {
            hub,
            player,
            search,
            kinds: match player {
                Player::Sound => vec![Kind::Audio],
                _ => vec![Kind::Clip, Kind::Still],
            },
            added: HashSet::new(),
            scroll: UniformListScrollHandle::new(),
        }
    }

    fn opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.added.clear();
        self.hub.media.update(cx, |media, cx| media.load_library(cx));
        self.search.update(cx, |search, cx| {
            search.focus(window, cx);
            search.select_all(window, cx);
        });
    }

    fn matching(&self, cx: &App) -> Vec<File> {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let files = self.hub.media.read(cx).library();
        files
            .iter()
            .filter(|f| self.kinds.contains(&f.kind) && f.matches(&query))
            .cloned()
            .collect()
    }

    fn row(&self, index: usize, file: &File, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let player = self.player;
        let picture = (player != Player::Sound && file.kind != Kind::Audio)
            .then(|| thumbnail(&self.hub, &file.path, cx));
        let fades = player == Player::Sound && self.hub.settings.read(cx).get().sound_fade;
        let added = self.added.contains(&file.path);
        let theme = cx.theme();
        let (path, add_path, play_path) = (
            SharedString::from(file.path.clone()),
            file.path.clone(),
            file.path.clone(),
        );
        div()
            .id(("file", index))
            .flex()
            .items_center()
            .gap_2()
            .w_full()
            .h(px(36.))
            .px_2()
            .text_size(px(11.))
            .hover(|s| s.bg(theme.accent.opacity(0.5)))
            .children(picture)
            .child(
                div()
                    .id("name")
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(file.name.clone()))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(10.))
                            .text_color(theme.muted_foreground)
                            .child(format!("{} · {}", file.kind.label(), file.folder)),
                    )
                    .tooltip(move |window, cx| Tooltip::new(path.clone()).build(window, cx)),
            )
            .child(
                Button::new("add")
                    .xsmall()
                    .outline()
                    .icon(if added { IconName::Check } else { IconName::Plus })
                    .label(if added { "Added" } else { "Add" })
                    .tooltip("Add to the end of the current bank")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        send(player, PlayerCommand::AddFile(add_path.clone()), cx);
                        this.added.insert(add_path.clone());
                        cx.notify();
                    })),
            )
            .child(
                Key::new("play", "Play")
                    .h(px(22.))
                    .px_2()
                    .lit(true, color::GREEN, color::WHITE)
                    .tooltip(if fades {
                        "Play now with fade · Shift-click to cut"
                    } else {
                        "Play now"
                    })
                    .on_click(cx.listener(move |_, event: &ClickEvent, _, cx| {
                        play_file(player, play_path.clone(), event.modifiers().shift, cx);
                        cx.emit(DismissEvent);
                    })),
            )
    }
}

impl Render for LibraryList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let files = self.matching(cx);
        let media = self.hub.media.read(cx);
        let (loading, loaded) = (media.is_library_loading(), media.library_loaded);
        let (total, error) = (media.library().len(), media.library_error.clone());
        let count = files.len();
        let theme = cx.theme();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .w(px(480.))
            .h(px(416.))
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.search).small().cleanable(true)),
                    )
                    .children(Kind::ALL.map(|kind| {
                        Key::new(kind.label(), kind.label())
                            .tooltip(format!("Show {}", kind.label().to_lowercase()))
                            .h(px(22.))
                            .lit(self.kinds.contains(&kind), color::SKY, color::WHITE)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                match this.kinds.iter().position(|k| *k == kind) {
                                    Some(i) => drop(this.kinds.remove(i)),
                                    None => this.kinds.push(kind),
                                }
                                cx.notify();
                            }))
                    }))
                    .child(
                        Button::new("rescan")
                            .icon(IconName::RefreshCw)
                            .small()
                            .ghost()
                            .tooltip("Rescan the TriCaster's media folders")
                            .loading(loading)
                            .disabled(loading)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.hub.thumbnails.update(cx, |t, cx| t.clear(cx));
                                this.hub.media.update(cx, |m, cx| m.load_library(cx));
                            })),
                    ),
            )
            .children(error.map(|error| warning("error", error).text_size(px(11.))))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(theme.border)
                    .overflow_hidden()
                    .when(count == 0, |el| {
                        el.child(empty(
                            match (loaded, loading) {
                                (true, _) => "No matching files",
                                (false, true) => "Loading…",
                                (false, false) => "Not loaded",
                            },
                            cx,
                        ))
                    })
                    .child(
                        uniform_list(
                            "files",
                            count,
                            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                                range
                                    .filter_map(|i| Some(this.row(i, files.get(i)?, cx)))
                                    .collect::<Vec<_>>()
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .size_full(),
                    )
                    .vertical_scrollbar(&self.scroll),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground)
                    .child(format!(
                        "{count} of {total} files · Play adds the file to the bank if it isn't there yet."
                    )),
            )
    }
}
