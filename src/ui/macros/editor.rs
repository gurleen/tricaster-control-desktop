//! The macro editor: macros and actions on the left, the open macro's
//! timeline in the middle, the selected item on the right.

use std::{any::Any, rc::Rc};

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _, StyledExt as _,
        WindowExt as _,
        button::{Button, ButtonVariants as _},
        input::{Input, InputEvent, InputState},
        menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem},
        notification::Notification,
        scroll::ScrollableElement as _,
    },
    prelude::FluentBuilder as _,
    *,
};

use super::{
    COLORS, DraggedFolder, DraggedStep, PickFolder,
    browser::{ActionBrowser, AddStep},
    fmt_time, folder_choices,
    inspector::Inspector,
    macro_color,
    timeline::{Timeline, ZOOM_MAX, ZOOM_MIN},
    view_switch,
};
use crate::{
    macros::{
        self, Entry, Folder, Macro, Step, display_name,
        folders::{self, folder_name},
        next_name,
    },
    model::{Hub, Settings},
    ui::widgets::{Key, caption, color, divider, dot, empty, toolbar},
};

const SIDEBAR_W: f32 = 248.;
const INSPECTOR_W: f32 = 280.;
/// How far each folder level is indented.
const INDENT: f32 = 14.;

/// Opens a folder and the folders around it, so what's put in it shows.
fn reveal(s: &mut Settings, folder: Option<&str>) {
    let mut at = folder.map(str::to_string);
    for _ in 0..=s.macro_folders.len() {
        let Some(f) = at.as_deref().and_then(|id| s.folder_mut(id)) else {
            return;
        };
        f.open = true;
        at = f.parent.clone();
    }
}

fn plural(n: usize, what: &str) -> String {
    if n == 1 {
        format!("1 {what}")
    } else {
        format!("{n} {what}s")
    }
}

pub struct MacroEditor {
    hub: Hub,
    timeline: Entity<Timeline>,
    inspector: Entity<Inspector>,
    browser: Entity<ActionBrowser>,
    name: Entity<InputState>,
    /// The macro whose name the box shows.
    name_of: Option<String>,
    /// Where New puts things; see `location()`.
    location: Option<String>,
    /// The folder whose name is being typed, in `folder_name`.
    renaming: Option<String>,
    folder_name: Entity<InputState>,
    _events: Vec<Subscription>,
}

impl MacroEditor {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hub = Hub::get(cx);
        let timeline = cx.new(Timeline::new);
        let inspector = cx.new(|cx| Inspector::new(timeline.clone(), window, cx));
        let browser = cx.new(|cx| ActionBrowser::new(window, cx));
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Macro name"));
        let folder_name = cx.new(|cx| InputState::new(window, cx).placeholder("Folder name"));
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
            cx.subscribe(&folder_name, |this, _, event, cx| {
                if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    this.finish_rename(cx);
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
            location: None,
            renaming: None,
            folder_name,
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

    /// Where New puts things: the folder last clicked, or the open macro's.
    fn location(&self, cx: &App) -> Option<String> {
        let all = &self.hub.settings.read(cx).get().macro_folders;
        self.location
            .clone()
            .filter(|id| folders::find_folder(all, id).is_some())
    }

    fn open(&mut self, id: &str, cx: &mut Context<Self>) {
        let s = self.hub.settings.read(cx).get();
        self.location = macros::find(&s.macros, id)
            .and_then(|m| folders::macro_parent(&s.macro_folders, m))
            .map(str::to_string);
        let id = id.to_string();
        self.edit(cx, |s| s.open_macro = Some(id));
    }

    fn new_macro(&mut self, folder: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let s = self.hub.settings.read(cx).get();
        let mut m = Macro::named(next_name(&s.macros));
        m.color = s.macros.len() % COLORS.len();
        m.folder = folder.clone();
        let id = m.id.clone();
        self.location = folder.clone();
        self.edit(cx, |s| {
            s.macros.push(m);
            s.open_macro = Some(id);
            reveal(s, folder.as_deref());
        });
        self.sync(window, cx);
        self.name.update(cx, |i, cx| {
            i.focus(window, cx);
            i.select_all(window, cx);
        });
    }

    fn new_folder(&mut self, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let all = &self.hub.settings.read(cx).get().macro_folders;
        let f = Folder::named(folders::next_folder_name(all, parent.as_deref()), parent.clone());
        let id = f.id.clone();
        self.edit(cx, |s| {
            s.macro_folders.push(f);
            reveal(s, parent.as_deref());
        });
        self.location = Some(id.clone());
        self.start_rename(&id, window, cx);
    }

    fn start_rename(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let all = &self.hub.settings.read(cx).get().macro_folders;
        let name = folders::find_folder(all, id)
            .map(|f| f.name.clone())
            .unwrap_or_default();
        self.renaming = Some(id.to_string());
        self.folder_name.update(cx, |i, cx| {
            i.set_value(name, window, cx);
            i.focus(window, cx);
            i.select_all(window, cx);
        });
        cx.notify();
    }

    fn finish_rename(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.renaming.take() else {
            return;
        };
        let name = self.folder_name.read(cx).value().trim().to_string();
        if !name.is_empty() {
            self.edit(cx, |s| {
                if let Some(f) = s.folder_mut(&id) {
                    f.name = name;
                }
            });
        }
        cx.notify();
    }

    fn toggle_folder(&mut self, id: &str, cx: &mut Context<Self>) {
        self.location = Some(id.to_string());
        let id = id.to_string();
        self.edit(cx, |s| {
            if let Some(f) = s.folder_mut(&id) {
                f.open = !f.open;
            }
        });
    }

    fn move_macro_to(&self, id: &str, folder: Option<String>, before: Option<String>, cx: &mut App) {
        let id = id.to_string();
        self.edit(cx, |s| {
            folders::move_macro(&mut s.macros, &id, folder.clone(), before.as_deref());
            reveal(s, folder.as_deref());
        });
    }

    /// False when that would put the folder inside itself.
    fn move_folder_to(&self, id: &str, parent: Option<String>, before: Option<String>, cx: &mut App) -> bool {
        let all = &self.hub.settings.read(cx).get().macro_folders;
        if parent.as_deref().is_some_and(|p| folders::is_within(all, p, id)) {
            return false;
        }
        let id = id.to_string();
        self.edit(cx, |s| {
            folders::move_folder(&mut s.macro_folders, &id, parent.clone(), before.as_deref());
            reveal(s, parent.as_deref());
        });
        true
    }

    fn drop_folder(&self, id: &str, parent: Option<String>, window: &mut Window, cx: &mut App) {
        if !self.move_folder_to(id, parent, None, cx) {
            window.push_notification(Notification::warning("A folder can't go inside itself."), cx);
        }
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
            if let Some((i, j)) = folders::macro_neighbour(&s.macro_folders, &s.macros, id, down) {
                s.macros.swap(i, j);
            }
        });
    }

    fn shift_folder(&self, id: &str, down: bool, cx: &mut App) {
        self.edit(cx, |s| {
            if let Some((i, j)) = folders::folder_neighbour(&s.macro_folders, id, down) {
                s.macro_folders.swap(i, j);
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

    /// Deletes a folder but keeps what's in it: that moves up a level.
    fn delete_folder(&self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let s = self.hub.settings.read(cx).get();
        let all = &s.macro_folders;
        let Some(f) = folders::find_folder(all, id) else {
            return;
        };
        let macros = folders::macro_count(all, &s.macros, id);
        let inner = all
            .iter()
            .filter(|o| o.id != id && folders::is_within(all, &o.id, id))
            .count();
        let to = folders::folder_parent(all, f).map_or("the top level".to_string(), |p| {
            format!("“{}”", folders::folder_path(all, p))
        });
        let title = format!("Delete the folder “{}”?", folder_name(f));
        let id = id.to_string();
        if macros == 0 && inner == 0 {
            self.edit(cx, |s| {
                folders::delete_folder(&mut s.macro_folders, &mut s.macros, &id)
            });
            return;
        }
        let contents = match (macros, inner) {
            (m, 0) => plural(m, "macro"),
            (0, f) => plural(f, "folder"),
            (m, f) => format!("{} and {}", plural(m, "macro"), plural(f, "folder")),
        };
        let detail = format!("The {contents} in it move to {to}. No macros are deleted.");
        let answer = window.prompt(
            PromptLevel::Warning,
            &title,
            Some(&detail),
            &["Delete Folder", "Cancel"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    this.edit(cx, |s| {
                        folders::delete_folder(&mut s.macro_folders, &mut s.macros, &id)
                    })
                });
            }
        })
        .detach();
    }

    // ---- drawing --------------------------------------------------------------------

    fn folder_row(
        &self,
        f: &Folder,
        depth: usize,
        all: &Rc<Vec<Folder>>,
        list: &[Macro],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let (accent, muted) = (theme.accent, theme.muted_foreground);
        let id = f.id.clone();
        let renaming = self.renaming.as_deref() == Some(id.as_str());
        let here = self.location(cx).as_deref() == Some(id.as_str());
        let count = folders::macro_count(all, list, &id);
        let (up, down) = (
            folders::folder_neighbour(all, &id, false).is_some(),
            folders::folder_neighbour(all, &id, true).is_some(),
        );
        let menu = {
            let (editor, id, all) = (cx.entity(), id.clone(), all.clone());
            let parent = folders::find_folder(&all, &id)
                .and_then(|f| folders::folder_parent(&all, f))
                .map(str::to_string);
            move |menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>| {
                let item = |label: &'static str, act: fn(&mut MacroEditor, &str, &mut Window, &mut Context<MacroEditor>)| {
                    let (editor, id) = (editor.clone(), id.clone());
                    PopupMenuItem::new(label).on_click(move |_, window, cx| editor.update(cx, |e, cx| act(e, &id, window, cx)))
                };
                let pick: PickFolder = {
                    let (editor, id) = (editor.clone(), id.clone());
                    Rc::new(move |to, cx| {
                        editor.update(cx, |e, cx| e.move_folder_to(&id, to, None, cx));
                    })
                };
                let (all, parent, id) = (all.clone(), parent.clone(), id.clone());
                menu.item(item("New Macro Here", |e, id, window, cx| {
                    e.new_macro(Some(id.into()), window, cx)
                }))
                .item(item("New Folder Inside", |e, id, window, cx| {
                    e.new_folder(Some(id.into()), window, cx)
                }))
                .item(item("Rename", |_, id, window, cx| {
                    let id = id.to_string();
                    cx.defer_in(window, move |e, window, cx| e.start_rename(&id, window, cx));
                }))
                .separator()
                .item(item("Move Up", |e, id, _, cx| e.shift_folder(id, false, cx)).disabled(!up))
                .item(item("Move Down", |e, id, _, cx| e.shift_folder(id, true, cx)).disabled(!down))
                .submenu("Move To", window, cx, move |menu, _, _| {
                    folder_choices(menu, &all, parent.as_deref(), Some(&id), pick.clone())
                })
                .separator()
                .item(
                    item("Delete Folder…", |e, id, window, cx| {
                        e.delete_folder(id, window, cx)
                    })
                    .danger(),
                )
            }
        };
        let name: AnyElement = if renaming {
            div()
                .flex_1()
                .min_w_0()
                .child(Input::new(&self.folder_name).xsmall().aria_label("Folder name"))
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_medium()
                .child(folder_name(f).to_string())
                .into_any_element()
        };
        let dragged = DraggedFolder {
            id: id.clone(),
            label: folder_name(f).to_string().into(),
        };
        let (on_step, on_folder, on_click) = (id.clone(), id.clone(), id.clone());
        let droppable = {
            let (all, id) = (all.clone(), id.clone());
            move |value: &dyn Any, _: &mut Window, _: &mut App| {
                if let Some(d) = value.downcast_ref::<DraggedStep>() {
                    matches!(d.step, Step::Macro { .. })
                } else if let Some(d) = value.downcast_ref::<DraggedFolder>() {
                    !folders::is_within(&all, &id, &d.id)
                } else {
                    false
                }
            }
        };
        div()
            .id(SharedString::from(format!("folder:{id}")))
            .flex()
            .items_center()
            .gap_1()
            .h(px(28.))
            .pl(px(4. + depth as f32 * INDENT))
            .pr_2()
            .text_xs()
            .when(here, |el| el.bg(accent.opacity(0.25)))
            .hover(|s| s.bg(accent.opacity(0.5)))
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
            .child(name)
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(muted)
                    .child(count.to_string()),
            )
            .when(!renaming, |el| {
                el.on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                    // A double-click's second click undoes its first, then renames.
                    this.toggle_folder(&on_click, cx);
                    if e.click_count() == 2 {
                        this.start_rename(&on_click, window, cx);
                    }
                }))
                .on_drag(dragged, |f, _, _, cx| f.drag_view(cx))
            })
            .drag_over::<DraggedStep>(move |s, _, _, _| s.bg(accent))
            .drag_over::<DraggedFolder>(move |s, _, _, _| s.bg(accent))
            .can_drop(droppable)
            .on_drop(cx.listener(move |this, d: &DraggedStep, _, cx| {
                if let Step::Macro { id } = &d.step {
                    this.move_macro_to(id, Some(on_step.clone()), None, cx);
                }
            }))
            .on_drop(cx.listener(move |this, d: &DraggedFolder, window, cx| {
                this.drop_folder(&d.id, Some(on_folder.clone()), window, cx);
            }))
            .context_menu(menu)
            .into_any_element()
    }

    fn macro_row(
        &self,
        m: &Macro,
        depth: usize,
        all: &Rc<Vec<Folder>>,
        list: &[Macro],
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let (accent, primary) = (theme.accent, theme.primary);
        let length = macros::length_ms(list, &m.id);
        let runner = self.hub.macros.read(cx);
        let progress = runner.progress(&m.id);
        let id = m.id.clone();
        let folder = folders::macro_parent(all, m).map(str::to_string);
        let (up, down) = (
            folders::macro_neighbour(all, list, &id, false).is_some(),
            folders::macro_neighbour(all, list, &id, true).is_some(),
        );
        let dragged = DraggedStep {
            step: Step::Macro { id: id.clone() },
            label: display_name(m).to_string().into(),
        };
        let menu = {
            let (editor, id, all, folder) = (cx.entity(), id.clone(), all.clone(), folder.clone());
            move |menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>| {
                let item = |label: &'static str, act: fn(&mut MacroEditor, &str, &mut Window, &mut Context<MacroEditor>)| {
                    let (editor, id) = (editor.clone(), id.clone());
                    PopupMenuItem::new(label).on_click(move |_, window, cx| editor.update(cx, |e, cx| act(e, &id, window, cx)))
                };
                let pick: PickFolder = {
                    let (editor, id) = (editor.clone(), id.clone());
                    Rc::new(move |to, cx| editor.update(cx, |e, cx| e.move_macro_to(&id, to, None, cx)))
                };
                let (all, folder) = (all.clone(), folder.clone());
                menu.item(item("Play", |e, id, _, cx| {
                    e.hub.macros.update(cx, |r, cx| r.play(id, cx))
                }))
                .item(item("Stop", |e, id, _, cx| {
                    e.hub.macros.update(cx, |r, cx| r.stop(id, cx))
                }))
                .separator()
                .item(item("Duplicate", |e, id, _, cx| e.duplicate(id, cx)))
                .item(item("Move Up", |e, id, _, cx| e.shift(id, false, cx)).disabled(!up))
                .item(item("Move Down", |e, id, _, cx| e.shift(id, true, cx)).disabled(!down))
                .submenu("Move To", window, cx, move |menu, _, _| {
                    folder_choices(menu, &all, folder.as_deref(), None, pick.clone())
                })
                .separator()
                .item(item("Delete…", |e, id, window, cx| e.delete(id, window, cx)).danger())
            }
        };
        let (on_step, on_folder, on_click) = (id.clone(), folder.clone(), id.clone());
        let step_folder = folder.clone();
        div()
            .id(SharedString::from(format!("macro:{id}")))
            .flex()
            .items_center()
            .gap_2()
            .h(px(36.))
            .pl(px(8. + depth as f32 * INDENT))
            .pr_2()
            .text_xs()
            .border_t_2()
            .border_color(transparent_black())
            .when(open, |el| el.bg(accent))
            .hover(|s| s.bg(accent.opacity(0.6)))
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
            // A macro dropped here goes just above this one; a folder, into this one's folder.
            .drag_over::<DraggedStep>(move |s, _, _, _| s.border_color(primary))
            .drag_over::<DraggedFolder>(move |s, _, _, _| s.bg(accent.opacity(0.6)))
            .can_drop(|value, _, _| {
                value
                    .downcast_ref::<DraggedStep>()
                    .is_none_or(|d| matches!(d.step, Step::Macro { .. }))
            })
            .on_drop(cx.listener(move |this, d: &DraggedStep, _, cx| {
                if let Step::Macro { id } = &d.step {
                    this.move_macro_to(id, step_folder.clone(), Some(on_step.clone()), cx);
                }
            }))
            .on_drop(cx.listener(move |this, d: &DraggedFolder, window, cx| {
                this.drop_folder(&d.id, on_folder.clone(), window, cx);
            }))
            .on_click(cx.listener(move |this, _, _, cx| this.open(&on_click, cx)))
            .context_menu(menu)
            .into_any_element()
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.hub.settings.read(cx).get();
        let all = Rc::new(s.macro_folders.clone());
        let list = s.macros.clone();
        let open = self.open_id(cx);
        let rows: Vec<_> = folders::tree(&all, &list, false)
            .into_iter()
            .map(|entry| match entry {
                Entry::Folder(f, depth) => self.folder_row(f, depth, &all, &list, cx),
                Entry::Macro(m, depth) => {
                    self.macro_row(m, depth, &all, &list, open.as_deref() == Some(&m.id), cx)
                }
            })
            .collect();
        let location = self.location(cx);
        let place = location
            .as_deref()
            .map(|id| format!(" in “{}”", folders::folder_path(&all, id)))
            .unwrap_or_default();
        let theme = cx.theme();
        let accent = theme.accent;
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
        let empty_list = list.is_empty() && all.is_empty();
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
                header("Macros")
                    .child(
                        Button::new("new-folder")
                            .icon(IconName::Folder)
                            .xsmall()
                            .ghost()
                            .tooltip(format!("New folder{place}"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.new_folder(this.location(cx), window, cx)
                            })),
                    )
                    .child(
                        Button::new("new-macro")
                            .icon(IconName::Plus)
                            .label("New")
                            .xsmall()
                            .ghost()
                            .tooltip(format!("New macro{place}"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.new_macro(this.location(cx), window, cx)
                            })),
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
                            .flex()
                            .flex_col()
                            .when(empty_list, |el| {
                                el.child(empty("No macros yet. Press New to make one.", cx))
                            })
                            .children(rows)
                            .child(
                                // Below the rows: click to make new things at the top
                                // level, drop to move things there.
                                div()
                                    .id("macro-list-end")
                                    .flex_1()
                                    .min_h(px(36.))
                                    .drag_over::<DraggedStep>(move |s, _, _, _| s.bg(accent.opacity(0.4)))
                                    .drag_over::<DraggedFolder>(move |s, _, _, _| s.bg(accent.opacity(0.4)))
                                    .can_drop(|value, _, _| {
                                        value
                                            .downcast_ref::<DraggedStep>()
                                            .is_none_or(|d| matches!(d.step, Step::Macro { .. }))
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.location = None;
                                        cx.notify();
                                    }))
                                    .on_drop(cx.listener(|this, d: &DraggedStep, _, cx| {
                                        if let Step::Macro { id } = &d.step {
                                            this.move_macro_to(id, None, None, cx);
                                        }
                                    }))
                                    .on_drop(cx.listener(|this, d: &DraggedFolder, window, cx| {
                                        this.drop_folder(&d.id, None, window, cx);
                                    })),
                            )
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
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.new_macro(this.location(cx), window, cx)
                        })),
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
