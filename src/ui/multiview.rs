//! Multiview: a grid of live pictures, as a page or in its own window.

use std::collections::HashMap;

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme as _, Selectable as _, Sizable as _, StyledExt as _, TitleBar,
        button::{Button, ButtonVariants as _},
        checkbox::Checkbox,
        menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem},
    },
    prelude::FluentBuilder as _,
    *,
};

use super::{
    CloseWindow, OpenMultiviewWindow, Windows,
    ddr::video,
    focus_existing,
    main_window::counts_as_visible,
    player::DragLabel,
    widgets::{Key, caption, color, divider, rate_picker, stepper, toolbar},
};
use crate::{
    model::{Hub, MAX_GRID, MultiviewSettings, Placed, Preview},
    tricaster::{
        sources::{Group, default_name, in_tally},
        video::Request,
    },
};

const PRESETS: [(usize, usize); 4] = [(2, 2), (3, 3), (4, 3), (4, 4)];
const GAP: f32 = 4.;

pub struct Multiview {
    hub: Hub,
    previews: HashMap<usize, Feed>,
    editing: bool,
    paused: bool,
    /// Hides the toolbar; the grid fills the window.
    bare: bool,
    in_own_window: bool,
}

#[derive(Default)]
struct Feed {
    preview: Option<Entity<Preview>>,
    _changes: Option<Subscription>,
}

#[derive(Clone)]
struct DraggedTile {
    index: usize,
    name: SharedString,
}

impl Multiview {
    pub fn new(in_own_window: bool, cx: &mut Context<Self>) -> Self {
        let hub = Hub::get(cx);
        cx.observe(&hub.settings, |this, _, cx| this.sync(cx)).detach();
        cx.observe(&hub.device, |this, _, cx| this.sync(cx)).detach();
        let mut this = Self {
            hub,
            previews: HashMap::new(),
            editing: false,
            paused: false,
            bare: false,
            in_own_window,
        };
        this.sync(cx);
        this
    }

    /// Stops the pictures while nobody can see them.
    pub fn set_paused(&mut self, paused: bool, cx: &mut Context<Self>) {
        self.paused = paused;
        self.sync(cx);
    }

    /// Shows only the grid, for full screen.
    pub fn set_bare(&mut self, bare: bool, cx: &mut Context<Self>) {
        if self.bare != bare {
            self.bare = bare;
            cx.notify();
        }
    }

    fn config<'a>(&self, cx: &'a App) -> &'a MultiviewSettings {
        &self.hub.settings.read(cx).get().multiview
    }

    /// Opens, changes and closes feeds to match the grid.
    fn sync(&mut self, cx: &mut Context<Self>) {
        let fps = self.config(cx).fps;
        let placed = self.config(cx).layout();
        let endpoint = self.hub.device.read(cx).endpoint();
        self.previews
            .retain(|index, _| placed.iter().any(|p| p.index == *index));
        for tile in placed {
            let source = tile.tile.source.filter(|_| fps > 0 && !self.paused);
            let request = source.map(|source| Request {
                source,
                fps,
                size: if tile.span == 2 { (640, 360) } else { (320, 180) },
            });
            let feed = self.previews.entry(tile.index).or_default();
            let before = feed.preview.as_ref().map(Entity::entity_id);
            Preview::sync(&mut feed.preview, endpoint.clone(), request, cx);
            if feed.preview.as_ref().map(Entity::entity_id) != before {
                feed._changes = feed
                    .preview
                    .as_ref()
                    .map(|p| cx.observe(p, |_, _, cx| cx.notify()));
            }
        }
        cx.notify();
    }

    fn edit(&self, cx: &mut App, change: impl FnOnce(&mut MultiviewSettings)) {
        self.hub
            .settings
            .update(cx, |s, cx| s.edit(cx, |s| change(&mut s.multiview)));
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let config = self.config(cx).clone();
        let feeds = self.previews.values().filter(|f| f.preview.is_some()).count();
        let size =
            |id: &'static str, name: &'static str, value: usize, set: fn(&mut MultiviewSettings, usize)| {
                let this = cx.weak_entity();
                stepper(
                    id,
                    name,
                    value.to_string(),
                    (value > 1, value < MAX_GRID),
                    move |up, _, cx| {
                        let n = if up { value + 1 } else { value - 1 };
                        let _ = this.update(cx, |this, cx| this.edit(cx, |m| set(m, n)));
                    },
                )
            };
        let check =
            |id: &'static str, label: &'static str, on: bool, set: fn(&mut MultiviewSettings, bool)| {
                Checkbox::new(id)
                    .xsmall()
                    .label(label)
                    .checked(on)
                    .on_click(cx.listener(move |this, on, _, cx| this.edit(cx, |m| set(m, *on))))
            };
        let this = cx.weak_entity();
        toolbar(cx)
            .child(caption("Grid", cx))
            .child(size("cols", "columns", config.cols, |m, n| m.cols = n))
            .child(caption("×", cx))
            .child(size("rows", "rows", config.rows, |m, n| m.rows = n))
            .children(PRESETS.map(|(cols, rows)| {
                Button::new(SharedString::from(format!("{cols}x{rows}")))
                    .label(format!("{cols}×{rows}"))
                    .xsmall()
                    .ghost()
                    .selected((config.cols, config.rows) == (cols, rows))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit(cx, |m| (m.cols, m.rows) = (cols, rows));
                    }))
            }))
            .child(divider(cx))
            .child(caption("Rate", cx))
            .child(rate_picker("rate", config.fps, move |fps, _, cx| {
                let _ = this.update(cx, |this, cx| this.edit(cx, |m| m.fps = fps));
            }))
            .child(divider(cx))
            .child(check("labels", "Labels", config.labels, |m, on| m.labels = on))
            .child(check("tally", "Tally", config.tally, |m, on| m.tally = on))
            .child(caption(
                format!("{feeds} {}", if feeds == 1 { "feed" } else { "feeds" }),
                cx,
            ))
            .child(div().flex_1())
            .child(
                Button::new("edit")
                    .icon(IconName::Pencil)
                    .label(if self.editing { "Done" } else { "Edit tiles" })
                    .xsmall()
                    .ghost()
                    .selected(self.editing)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.editing ^= true;
                        cx.notify();
                    })),
            )
            .when(!self.in_own_window, |el| {
                el.child(
                    Button::new("own-window")
                        .icon(IconName::AppWindow)
                        .xsmall()
                        .ghost()
                        .tooltip("Open the multiview in its own window, for a second display")
                        .on_click(|_, _, cx| cx.dispatch_action(&OpenMultiviewWindow)),
                )
            })
            .child(
                Button::new("fullscreen")
                    .icon(IconName::Maximize)
                    .xsmall()
                    .ghost()
                    .tooltip("Full screen")
                    .on_click(|_, window, _| window.toggle_fullscreen()),
            )
    }

    fn name(&self, source: &str, cx: &App) -> String {
        let given = self.hub.device.read(cx).source_name(source);
        given.map_or_else(|| default_name(source), str::to_string)
    }

    fn tile(&self, placed: Placed, config: &MultiviewSettings, cx: &mut Context<Self>) -> AnyElement {
        let Placed {
            index,
            tile,
            span,
            row,
            col,
        } = placed;
        let source = tile.source.as_deref();
        let device = self.hub.device.read(cx);
        let tally =
            |state: &str| config.tally && source.is_some_and(|source| in_tally(device.state(state), source));
        let program = tally("program_tally");
        let preview = !program && tally("preview_tally");
        let name = SharedString::from(source.map_or("Empty".into(), |s| self.name(s, cx)));
        let feed = self
            .previews
            .get(&index)
            .and_then(|f| f.preview.as_ref())
            .map(|p| p.read(cx));
        let picture = match source {
            Some(_) => video(feed, cx),
            None => div()
                .flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_size(px(11.))
                .text_color(cx.theme().muted_foreground.opacity(0.7))
                .child("Right-click to choose a source")
                .into_any_element(),
        };
        let (cols, rows) = (config.cols as f32, config.rows as f32);
        let accent = cx.theme().primary;
        div()
            .id(("tile", index))
            .absolute()
            .left(relative(col as f32 / cols))
            .top(relative(row as f32 / rows))
            .w(relative(span as f32 / cols))
            .h(relative(span as f32 / rows))
            .p(px(GAP / 2.))
            .child(
                div()
                    .relative()
                    .size_full()
                    .overflow_hidden()
                    .rounded(px(2.))
                    .bg(rgb(0x0a0a0a))
                    .child(picture)
                    .when(config.labels && source.is_some(), |el| {
                        el.child(label(name.clone(), program, preview))
                    })
                    .when(program || preview, |el| {
                        let colour = if program { color::RED } else { color::GREEN_BRIGHT };
                        el.child(div().absolute().inset_0().border_4().border_color(rgb(colour)))
                    })
                    .when(self.editing, |el| {
                        el.child(self.tile_tools(index, name.clone(), tile.big, config, cx))
                    }),
            )
            .when(self.editing, |el| {
                el.cursor_grab()
                    .on_drag(DraggedTile { index, name }, |tile, _, _, cx| {
                        cx.new(|_| DragLabel(tile.name.clone()))
                    })
                    .drag_over::<DraggedTile>(move |style, _, _, _| style.bg(accent))
                    .on_drop(cx.listener(move |this, from: &DraggedTile, _, cx| {
                        if from.index != index {
                            this.edit(cx, |m| m.swap(from.index, index));
                        }
                    }))
            })
            .context_menu(self.tile_menu(index, cx))
            .into_any_element()
    }

    fn tile_tools(
        &self,
        index: usize,
        name: SharedString,
        big: bool,
        config: &MultiviewSettings,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let menu = self.source_menu(index, cx);
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .flex()
            .items_center()
            .gap_1()
            .p_1()
            .bg(black().opacity(0.75))
            .child(
                div().flex_1().min_w_0().child(
                    Button::new("source")
                        .label(name)
                        .dropdown_caret(true)
                        .xsmall()
                        .outline()
                        .w_full()
                        .dropdown_menu(menu),
                ),
            )
            .child(
                Key::new("big", "2×2")
                    .tooltip("Make this tile 2×2")
                    .lit(big, color::SKY, color::WHITE)
                    .disabled(config.cols < 2 || config.rows < 2)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit(cx, |m| m.tile_mut(index).big ^= true);
                    })),
            )
            .child(
                Key::new("clear", "Clear tile")
                    .icon(IconName::X, 12.)
                    .px(px(4.))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.edit(cx, |m| m.tile_mut(index).source = None)),
                    ),
            )
    }

    /// Every source, grouped, with the operator's names next to the defaults.
    fn source_menu(
        &self,
        index: usize,
        cx: &Context<Self>,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + Clone + use<> {
        let this = cx.entity();
        move |mut menu, window, cx| {
            for group in Group::ALL {
                let this = this.clone();
                menu = menu.submenu(group.label(), window, cx, move |mut menu, _, cx| {
                    let view = this.read(cx);
                    let chosen = view.config(cx).tiles.get(index).and_then(|t| t.source.clone());
                    for (id, default) in group.sources() {
                        let name = view.name(&id, cx);
                        let label = if name == default {
                            default
                        } else {
                            format!("{default} · {name}")
                        };
                        let this = this.clone();
                        menu = menu.item(
                            PopupMenuItem::new(label)
                                .checked(chosen.as_ref() == Some(&id))
                                .on_click(move |_, _, cx| {
                                    let id = id.clone();
                                    this.read(cx).hub.settings.clone().update(cx, |s, cx| {
                                        s.edit(cx, |s| s.multiview.tile_mut(index).source = Some(id));
                                    });
                                }),
                        );
                    }
                    menu.scrollable(true).max_h(px(420.))
                });
            }
            menu
        }
    }

    fn tile_menu(
        &self,
        index: usize,
        cx: &Context<Self>,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + use<> {
        let (sources, this) = (self.source_menu(index, cx), cx.entity());
        move |menu, window, cx| {
            let config = this.read(cx).config(cx);
            let tile = config.tiles.get(index).cloned().unwrap_or_default();
            let fits = config.cols > 1 && config.rows > 1;
            let item = |label: &'static str, change: fn(&mut crate::model::Tile)| {
                let this = this.clone();
                PopupMenuItem::new(label).on_click(move |_, _, cx| {
                    this.update(cx, |this, cx| this.edit(cx, |m| change(m.tile_mut(index))));
                })
            };
            let (big, clear) = (
                item("Double Size (2×2)", |t| t.big ^= true)
                    .checked(tile.big)
                    .disabled(!fits),
                item("Clear Tile", |t| t.source = None).disabled(tile.source.is_none()),
            );
            sources(menu, window, cx).separator().item(big).item(clear)
        }
    }
}

/// Source name along the bottom of a tile, with its tally in words.
fn label(name: SharedString, program: bool, preview: bool) -> impl IntoElement {
    let badge = match (program, preview) {
        (true, _) => Some(("PGM", color::RED)),
        (_, true) => Some(("PVW", color::GREEN)),
        _ => None,
    };
    div()
        .absolute()
        .bottom_0()
        .left_0()
        .right_0()
        .flex()
        .items_center()
        .gap_1p5()
        .px_2()
        .pt_4()
        .pb_1p5()
        .bg(linear_gradient(
            0.,
            linear_color_stop(black().opacity(0.85), 0.),
            linear_color_stop(black().opacity(0.), 1.),
        ))
        .children(badge.map(|(text, colour)| {
            div()
                .px_1()
                .rounded(px(3.))
                .bg(rgb(colour))
                .text_size(px(9.))
                .font_bold()
                .text_color(white())
                .child(text)
        }))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(11.))
                .font_semibold()
                .text_color(white())
                .child(name),
        )
}

impl Render for Multiview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let config = self.config(cx).clone();
        let tiles: Vec<_> = config
            .layout()
            .into_iter()
            .map(|p| self.tile(p, &config, cx))
            .collect();
        div()
            .size_full()
            .flex()
            .flex_col()
            .when(!self.bare, |el| el.child(self.toolbar(cx)))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .p(px(GAP / 2.))
                    .bg(black())
                    .child(div().relative().size_full().children(tiles)),
            )
    }
}

// ---- own window -----------------------------------------------------------------

/// A window with only the multiview in it.
struct MultiviewWindow {
    view: Entity<Multiview>,
    focus: FocusHandle,
}

pub fn open_window(cx: &mut App) {
    if focus_existing(cx.global::<Windows>().multiview, cx) {
        return;
    }
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(1120.), px(720.)), cx)),
        window_min_size: Some(size(px(760.), px(420.))),
        ..TitleBar::window_options()
    };
    let opened = gpui_kit::open_window(options, cx, |window, cx| {
        window.set_window_title("Multiview");
        cx.new(|cx| MultiviewWindow::new(window, cx))
    });
    cx.spawn(async move |cx| {
        if let Ok((handle, _)) = opened.await {
            cx.update(|cx| cx.global_mut::<Windows>().multiview = Some(handle));
        }
    })
    .detach();
}

impl MultiviewWindow {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_window_visibility(window, |this, _, window, cx| {
            let paused = !counts_as_visible(window);
            this.view.update(cx, |view, cx| view.set_paused(paused, cx));
        })
        .detach();
        cx.observe_window_bounds(window, |_, _, cx| cx.notify()).detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            view: cx.new(|cx| Multiview::new(true, cx)),
            focus,
        }
    }
}

impl Render for MultiviewWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bare = window.is_fullscreen();
        self.view.update(cx, |view, cx| view.set_bare(bare, cx));
        div()
            .id("multiview-window")
            .track_focus(&self.focus)
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .when(bare, |el| {
                el.on_key_down(|event, window, _| {
                    if event.keystroke.key == "escape" {
                        window.toggle_fullscreen();
                    }
                })
            })
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .when(!bare, |el| {
                el.child(
                    TitleBar::new().child(
                        div()
                            .flex_1()
                            .pr(px(80.))
                            .text_center()
                            .text_sm()
                            .font_semibold()
                            .child("Multiview"),
                    ),
                )
            })
            .child(div().flex_1().min_h_0().child(self.view.clone()))
    }
}
