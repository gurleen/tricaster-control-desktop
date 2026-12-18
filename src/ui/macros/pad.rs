//! The pad: pages of big buttons, each playing a macro. Press a lit key to
//! stop its macro. The pages are laid out like a Stream Deck, key for key, so
//! one can mirror them later.

use std::rc::Rc;

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _, StyledExt as _,
        button::{Button, ButtonVariants as _},
        input::{Input, InputEvent, InputState},
        menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem},
        scroll::ScrollableElement as _,
    },
    prelude::FluentBuilder as _,
    *,
};

use super::{DraggedStep, MacroItem, fmt_time, macro_color, macro_menu, view_switch};
use crate::{
    macros::{
        self, Entry, MAX_PAD_SIDE, Macro, Pad, PadKey, PadPage, Step, display_name,
        folders::{self, folder_name},
    },
    model::{Hub, MacroView, Settings},
    ui::{
        player::DragLabel,
        widgets::{caption, color, divider, dot, empty, stepper, toolbar},
    },
};

/// A key being moved to another place.
#[derive(Clone)]
struct DraggedKey {
    index: usize,
    label: SharedString,
}

pub struct PadView {
    hub: Hub,
    editing: bool,
    page_name: Entity<InputState>,
    _events: Vec<Subscription>,
}

impl PadView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hub = Hub::get(cx);
        let page_name = cx.new(|cx| InputState::new(window, cx).placeholder("Page name"));
        let events = vec![
            cx.observe_in(&hub.settings, window, |this, _, window, cx| this.sync(window, cx)),
            cx.observe(&hub.macros, |_, _, cx| cx.notify()),
            cx.subscribe(&page_name, |this, input, event, cx| {
                if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    let name = input.read(cx).value().trim().to_string();
                    this.edit(cx, |pad| {
                        let page = pad.current();
                        if let Some(p) = pad.pages.get_mut(page) {
                            p.name = if name.is_empty() {
                                format!("Page {}", page + 1)
                            } else {
                                name
                            };
                        }
                    });
                }
            }),
        ];
        let mut this = Self {
            hub,
            editing: false,
            page_name,
            _events: events,
        };
        this.sync(window, cx);
        this
    }

    fn pad<'a>(&self, cx: &'a App) -> &'a Pad {
        &self.hub.settings.read(cx).get().pad
    }

    fn edit(&self, cx: &mut App, change: impl FnOnce(&mut Pad)) {
        self.hub.settings.update(cx, |s, cx| {
            s.edit(cx, |s: &mut Settings| {
                if s.pad.pages.is_empty() {
                    s.pad.pages.push(PadPage::named("Page 1".into()));
                }
                change(&mut s.pad);
            })
        });
    }

    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pad = self.pad(cx);
        let name = pad
            .pages
            .get(pad.current())
            .map(|p| p.name.clone())
            .unwrap_or_default();
        let input = self.page_name.read(cx);
        if input.value() != name && !input.focus_handle(cx).is_focused(window) {
            self.page_name.update(cx, |i, cx| i.set_value(name, window, cx));
        }
        cx.notify();
    }

    fn assign(&self, index: usize, macro_id: Option<String>, cx: &mut App) {
        self.edit(cx, |pad| {
            let page = pad.current();
            pad.pages[page].key_mut(index).macro_id = macro_id;
        });
    }

    fn swap(&self, a: usize, b: usize, cx: &mut App) {
        self.edit(cx, |pad| {
            let page = pad.current();
            let keys = &mut pad.pages[page];
            keys.key_mut(a.max(b));
            keys.keys.swap(a, b);
        });
    }

    fn add_page(&self, cx: &mut App) {
        self.edit(cx, |pad| {
            pad.pages
                .push(PadPage::named(format!("Page {}", pad.pages.len() + 1)));
            pad.page = pad.pages.len() - 1;
        });
    }

    fn delete_page(&self, window: &mut Window, cx: &mut Context<Self>) {
        let pad = self.pad(cx);
        if pad.pages.len() <= 1 {
            return;
        }
        let name = pad.pages[pad.current()].name.clone();
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Delete the page “{name}”?"),
            Some("Its keys are cleared. The macros themselves are kept."),
            &["Delete", "Cancel"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    this.edit(cx, |pad| {
                        let page = pad.current();
                        pad.pages.remove(page);
                        pad.page = page.min(pad.pages.len() - 1);
                    });
                });
            }
        })
        .detach();
    }

    // ---- drawing --------------------------------------------------------------------

    fn top_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pad = self.pad(cx).clone();
        let (cols, rows) = pad.size();
        let current = pad.current();
        let running = self.hub.macros.read(cx).count();
        let pages = pad.pages.iter().enumerate().map(|(i, page)| {
            Button::new(("page", i))
                .label(page.name.clone())
                .xsmall()
                .ghost()
                .selected(i == current)
                .on_click(cx.listener(move |this, _, _, cx| this.edit(cx, |pad| pad.page = i)))
        });
        let side = |id: &'static str, name: &'static str, value: usize, set: fn(&mut Pad, usize)| {
            let this = cx.entity();
            stepper(
                id,
                name,
                value.to_string(),
                (value > 1, value < MAX_PAD_SIDE),
                move |up, _, cx| {
                    let to = if up { value + 1 } else { value - 1 };
                    this.update(cx, |this, cx| this.edit(cx, |pad| set(pad, to)));
                },
            )
        };
        toolbar(cx)
            .child(view_switch(&self.hub, cx))
            .child(divider(cx))
            .children(pages)
            .child(
                Button::new("add-page")
                    .icon(IconName::Plus)
                    .xsmall()
                    .ghost()
                    .tooltip("Add a page")
                    .on_click(cx.listener(|this, _, _, cx| this.add_page(cx))),
            )
            .when(self.editing, |bar| {
                bar.child(divider(cx))
                    .child(
                        div()
                            .w(px(140.))
                            .child(Input::new(&self.page_name).xsmall().aria_label("Page name")),
                    )
                    .child(
                        Button::new("delete-page")
                            .icon(IconName::Trash)
                            .xsmall()
                            .ghost()
                            .tooltip("Delete this page")
                            .disabled(pad.pages.len() <= 1)
                            .on_click(cx.listener(|this, _, window, cx| this.delete_page(window, cx))),
                    )
                    .child(divider(cx))
                    .child(caption("Columns", cx))
                    .child(side("cols", "columns", cols, |pad, n| pad.cols = n))
                    .child(caption("Rows", cx))
                    .child(side("rows", "rows", rows, |pad, n| pad.rows = n))
            })
            .child(div().flex_1())
            .when(running > 0, |bar| {
                bar.child(dot(rgb(color::GREEN_BRIGHT)))
                    .child(format!("{running} playing"))
                    .child(
                        Button::new("stop-all")
                            .icon(IconName::Square)
                            .label("Stop All")
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.hub.macros.update(cx, |r, cx| r.stop_all(cx));
                            })),
                    )
            })
            .child(
                Button::new("edit-pad")
                    .icon(if self.editing {
                        IconName::Check
                    } else {
                        IconName::Settings2
                    })
                    .label(if self.editing { "Done" } else { "Edit Pad" })
                    .xsmall()
                    .outline()
                    .selected(self.editing)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.editing = !this.editing;
                        cx.notify();
                    })),
            )
    }

    fn key(&self, index: usize, key: Option<&PadKey>, all: &[Macro], cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let editing = self.editing;
        let m = key
            .and_then(|k| k.macro_id.as_deref())
            .and_then(|id| macros::find(all, id))
            .cloned();
        let progress = m.as_ref().and_then(|m| self.hub.macros.read(cx).progress(&m.id));
        let base = div()
            .id(("key", index))
            .relative()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_1()
            .p_2()
            .overflow_hidden()
            .rounded(px(10.))
            .text_center();
        let menu = {
            let (view, hub, macro_id) = (cx.entity(), self.hub.clone(), m.as_ref().map(|m| m.id.clone()));
            let library = Rc::new((
                self.hub.settings.read(cx).get().macro_folders.clone(),
                all.to_vec(),
            ));
            move |menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>| {
                let menu = match macro_id.clone() {
                    Some(id) => {
                        let (hub, view) = (hub.clone(), view.clone());
                        menu.item(PopupMenuItem::new("Edit Macro").on_click(move |_, _, cx| {
                            let id = id.clone();
                            hub.settings.update(cx, |s, cx| {
                                s.edit(cx, |s| {
                                    s.open_macro = Some(id);
                                    s.macro_view = MacroView::Editor;
                                })
                            });
                        }))
                        .item(
                            PopupMenuItem::new("Clear Key")
                                .on_click(move |_, _, cx| view.update(cx, |v, cx| v.assign(index, None, cx))),
                        )
                        .separator()
                    }
                    None => menu,
                };
                let menu = menu.label("Play on this key");
                let pick: MacroItem = {
                    let (view, current) = (view.clone(), macro_id.clone());
                    Rc::new(move |m: &Macro| {
                        let (view, id) = (view.clone(), m.id.clone());
                        Some(
                            PopupMenuItem::new(display_name(m).to_string())
                                .checked(current.as_deref() == Some(m.id.as_str()))
                                .on_click(move |_, _, cx| {
                                    view.update(cx, |v, cx| v.assign(index, Some(id.clone()), cx))
                                }),
                        )
                    })
                };
                let menu = macro_menu(menu, library.clone(), None, pick, window, cx);
                menu.scrollable(true).max_h(px(400.))
            }
        };
        let key = match &m {
            Some(m) => {
                let fill: Hsla = rgb(macro_color(m.color)).into();
                let length = macros::length_ms(all, &m.id);
                let lit = progress.is_some();
                base.bg(if lit { fill } else { fill.opacity(0.28) })
                    .border_2()
                    .border_color(if lit { rgb(color::WHITE).into() } else { fill })
                    .text_color(if lit {
                        rgb(color::WHITE).into()
                    } else {
                        theme.foreground
                    })
                    .hover(|s| s.bg(fill.opacity(if lit { 0.9 } else { 0.45 })))
                    .child(
                        div()
                            .w_full()
                            .text_sm()
                            .font_semibold()
                            .line_clamp(3)
                            .child(display_name(m).to_string()),
                    )
                    .child(div().text_size(px(10.)).opacity(0.75).child(if lit {
                        "Playing · press to stop".to_string()
                    } else {
                        fmt_time(length)
                    }))
                    .when_some(progress, |el, p| {
                        el.child(
                            div()
                                .absolute()
                                .left_0()
                                .bottom_0()
                                .h(px(4.))
                                .w(relative(p))
                                .bg(rgb(color::WHITE)),
                        )
                    })
            }
            None => base
                .border_1()
                .border_color(theme.border)
                .bg(theme.secondary.opacity(0.4))
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(if editing { "Drop a macro here" } else { "" }),
        };
        let label: SharedString = m
            .as_ref()
            .map_or("Empty key".into(), |m| display_name(m).to_string().into());
        let macro_id = m.as_ref().map(|m| m.id.clone());
        key.when(!editing, |el| {
            el.when_some(macro_id, |el, id| {
                el.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                    this.hub.macros.update(cx, |r, cx| r.toggle(&id, cx));
                }))
            })
        })
        .when(editing, |el| {
            el.cursor_grab()
                .border_color(theme.ring.opacity(0.6))
                .on_drag(DraggedKey { index, label }, |key, _, _, cx| {
                    cx.new(|_| DragLabel(key.label.clone()))
                })
                .drag_over::<DraggedKey>(|s, _, _, cx| s.bg(cx.theme().accent))
                .drag_over::<DraggedStep>(|s, _, _, cx| s.bg(cx.theme().accent))
                .on_drop(cx.listener(move |this, from: &DraggedKey, _, cx| this.swap(from.index, index, cx)))
                .on_drop(cx.listener(move |this, dragged: &DraggedStep, _, cx| {
                    if let Step::Macro { id } = &dragged.step {
                        this.assign(index, Some(id.clone()), cx);
                    }
                }))
        })
        .context_menu(menu)
        .into_any_element()
    }

    /// Macros to drag onto keys while editing, in their folders.
    fn palette(&self, all: &[Macro], cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (accent, muted) = (theme.accent, theme.muted_foreground);
        let all_folders = self.hub.settings.read(cx).get().macro_folders.clone();
        let rows: Vec<AnyElement> = folders::tree(&all_folders, all, false)
            .into_iter()
            .map(|entry| match entry {
                Entry::Folder(f, depth) => {
                    let (hub, id) = (self.hub.clone(), f.id.clone());
                    div()
                        .id(SharedString::from(format!("palette-folder:{}", f.id)))
                        .flex()
                        .items_center()
                        .gap_1()
                        .h(px(28.))
                        .pl(px(4. + depth as f32 * 14.))
                        .pr_2()
                        .text_xs()
                        .hover(|s| s.bg(accent.opacity(0.6)))
                        .child(
                            Icon::new(if f.open {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            })
                            .size(px(12.))
                            .text_color(muted),
                        )
                        .child(
                            Icon::new(if f.open {
                                IconName::FolderOpen
                            } else {
                                IconName::Folder
                            })
                            .size(px(14.))
                            .text_color(muted),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_medium()
                                .child(folder_name(f).to_string()),
                        )
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(muted)
                                .child(folders::macro_count(&all_folders, all, &f.id).to_string()),
                        )
                        .on_click(move |_, _, cx| {
                            hub.settings.update(cx, |s, cx| {
                                s.edit(cx, |s| {
                                    if let Some(f) = s.folder_mut(&id) {
                                        f.open = !f.open;
                                    }
                                })
                            })
                        })
                        .into_any_element()
                }
                Entry::Macro(m, depth) => {
                    let dragged = DraggedStep {
                        step: Step::Macro { id: m.id.clone() },
                        label: display_name(m).to_string().into(),
                    };
                    div()
                        .id(SharedString::from(format!("palette:{}", m.id)))
                        .flex()
                        .items_center()
                        .gap_2()
                        .h(px(30.))
                        .pl(px(8. + depth as f32 * 14.))
                        .pr_2()
                        .text_xs()
                        .cursor_grab()
                        .hover(|s| s.bg(accent.opacity(0.6)))
                        .child(dot(rgb(macro_color(m.color))).size(px(10.)))
                        .child(div().truncate().child(display_name(m).to_string()))
                        .on_drag(dragged, |step, _, _, cx| step.drag_view(cx))
                        .into_any_element()
                }
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(220.))
            .h_full()
            .border_r_1()
            .border_color(theme.border)
            .bg(theme.group_box)
            .child(
                div()
                    .p_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("Drag a macro onto a key. Drag keys to move them. Right-click a key for more."),
            )
            .child(
                div().flex_1().min_h_0().child(
                    div()
                        .id("pad-macros")
                        .size_full()
                        .when(all.is_empty(), |el| {
                            el.child(empty("No macros yet. Make some in the Editor.", cx))
                        })
                        .children(rows)
                        .overflow_y_scrollbar(),
                ),
            )
    }
}

impl Render for PadView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.hub.settings.read(cx).get();
        let all = s.macros.clone();
        let pad = s.pad.clone();
        let (cols, rows) = pad.size();
        let page = pad.pages.get(pad.current()).cloned().unwrap_or_default();
        let grid = (0..rows).map(|r| {
            let keys: Vec<_> = (0..cols)
                .map(|c| {
                    let index = r * cols + c;
                    self.key(index, page.key(index), &all, cx)
                })
                .collect();
            div().flex().flex_1().min_h_0().gap_2().children(keys)
        });
        let grid: Vec<_> = grid.collect();
        let assigned = page.keys.iter().any(|k| k.macro_id.is_some());
        div().size_full().flex().flex_col().child(self.top_bar(cx)).child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .when(self.editing, |el| el.child(self.palette(&all, cx)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .p_3()
                        .children(grid)
                        .when(!assigned && !self.editing, |el| {
                            el.child(empty(
                                "This page is empty. Press Edit Pad, then drag macros onto the keys.",
                                cx,
                            ))
                        }),
                ),
        )
    }
}
