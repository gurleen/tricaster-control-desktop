//! The Macros page: an editor for macros on a timeline, and a pad of buttons
//! that play them.

mod browser;
mod editor;
mod inspector;
mod pad;
mod timeline;

use std::rc::Rc;

use gpui_kit::{
    component::{
        Sizable as _,
        menu::{PopupMenu, PopupMenuItem},
        tab::{Tab, TabBar},
    },
    *,
};

use super::player::DragLabel;
use crate::{
    macros::{
        Folder, Macro, Step,
        folders::{self, Entry, folder_name},
    },
    model::{Hub, MacroView},
};

/// Colours a macro can have on the pad.
pub const COLORS: [(&str, u32); 8] = [
    ("Grey", 0x475569),
    ("Red", 0xb91c1c),
    ("Orange", 0xc2410c),
    ("Yellow", 0xa16207),
    ("Green", 0x15803d),
    ("Teal", 0x0f766e),
    ("Blue", 0x1d4ed8),
    ("Violet", 0x6d28d9),
];

pub fn macro_color(index: usize) -> u32 {
    COLORS[index % COLORS.len()].1
}

/// An action or a macro on its way to a timeline or a pad key.
#[derive(Clone)]
pub struct DraggedStep {
    pub step: Step,
    pub label: SharedString,
}

impl DraggedStep {
    pub fn drag_view(&self, cx: &mut App) -> Entity<DragLabel> {
        cx.new(|_| DragLabel(self.label.clone()))
    }
}

/// "1:05.25", or "4.5 s" under a minute.
pub fn fmt_time(ms: u64) -> String {
    let seconds = ms as f64 / 1000.;
    if seconds < 60. {
        format!(
            "{} s",
            crate::macros::catalog::fmt_number((seconds * 100.).round() / 100.)
        )
    } else {
        let minutes = (seconds / 60.).floor();
        format!("{minutes}:{:05.2}", seconds - minutes * 60.)
    }
}

/// Editor | Pad, at the left of either view's toolbar.
pub fn view_switch(hub: &Hub, cx: &App) -> TabBar {
    let views = [(MacroView::Editor, "Editor"), (MacroView::Pad, "Pad")];
    let current = hub.settings.read(cx).get().macro_view;
    let hub = hub.clone();
    TabBar::new("macro-view")
        .segmented()
        .xsmall()
        .selected_index(views.iter().position(|(v, _)| *v == current).unwrap_or(0))
        .children(views.map(|(_, label)| Tab::new().label(label).px_2()))
        .on_click(move |index: &usize, _, cx| {
            let view = views[*index].0;
            hub.settings
                .update(cx, |s, cx| s.edit(cx, |s| s.macro_view = view));
        })
}

/// A folder on its way into another folder.
#[derive(Clone)]
pub struct DraggedFolder {
    pub id: String,
    pub label: SharedString,
}

impl DraggedFolder {
    pub fn drag_view(&self, cx: &mut App) -> Entity<DragLabel> {
        cx.new(|_| DragLabel(self.label.clone()))
    }
}

/// Makes the menu item for a macro, or leaves the macro out.
pub type MacroItem = Rc<dyn Fn(&Macro) -> Option<PopupMenuItem>>;

/// Macros as a menu, each folder a submenu. Folders with nothing to pick are
/// left out.
pub fn macro_menu(
    menu: PopupMenu,
    library: Rc<(Vec<Folder>, Vec<Macro>)>,
    parent: Option<String>,
    item: MacroItem,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let (all_folders, all_macros) = (&library.0, &library.1);
    let mut menu = menu;
    let subfolders = all_folders
        .iter()
        .filter(|f| folders::folder_parent(all_folders, f) == parent.as_deref());
    for f in subfolders {
        let any = all_macros.iter().any(|m| {
            folders::macro_parent(all_folders, m).is_some_and(|p| folders::is_within(all_folders, p, &f.id))
                && item(m).is_some()
        });
        if any {
            let (library, item, id) = (library.clone(), item.clone(), f.id.clone());
            menu = menu.submenu(folder_name(f).to_string(), window, cx, move |menu, window, cx| {
                macro_menu(menu, library.clone(), Some(id.clone()), item.clone(), window, cx)
            });
        }
    }
    for m in all_macros
        .iter()
        .filter(|m| folders::macro_parent(all_folders, m) == parent.as_deref())
    {
        if let Some(entry) = item(m) {
            menu = menu.item(entry);
        }
    }
    menu
}

/// Moves something into the folder picked (none: the top level).
pub type PickFolder = Rc<dyn Fn(Option<String>, &mut App)>;

/// "Top Level" and every folder by its path, to move something into.
/// `skip` leaves out a folder and what's inside it.
pub fn folder_choices(
    menu: PopupMenu,
    all: &[Folder],
    current: Option<&str>,
    skip: Option<&str>,
    pick: PickFolder,
) -> PopupMenu {
    let top = {
        let pick = pick.clone();
        PopupMenuItem::new("Top Level")
            .checked(current.is_none())
            .on_click(move |_, _, cx| pick(None, cx))
    };
    let mut menu = menu.item(top);
    for entry in folders::tree(all, &[], true) {
        let Entry::Folder(f, _) = entry else { continue };
        if skip.is_some_and(|s| folders::is_within(all, &f.id, s)) {
            continue;
        }
        let (pick, id) = (pick.clone(), f.id.clone());
        menu = menu.item(
            PopupMenuItem::new(folders::folder_path(all, &f.id))
                .checked(current == Some(f.id.as_str()))
                .on_click(move |_, _, cx| pick(Some(id.clone()), cx)),
        );
    }
    menu
}

pub struct MacrosPage {
    hub: Hub,
    editor: Entity<editor::MacroEditor>,
    pad: Entity<pad::PadView>,
}

impl MacrosPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hub = Hub::get(cx);
        cx.observe(&hub.settings, |_, _, cx| cx.notify()).detach();
        Self {
            editor: cx.new(|cx| editor::MacroEditor::new(window, cx)),
            pad: cx.new(|cx| pad::PadView::new(window, cx)),
            hub,
        }
    }
}

impl Render for MacrosPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view: AnyElement = match self.hub.settings.read(cx).get().macro_view {
            MacroView::Editor => self.editor.clone().into_any_element(),
            MacroView::Pad => self.pad.clone().into_any_element(),
        };
        div().size_full().child(view)
    }
}

#[cfg(test)]
mod tests {
    use super::fmt_time;

    #[test]
    fn times_read_naturally() {
        assert_eq!(fmt_time(0), "0 s");
        assert_eq!(fmt_time(4500), "4.5 s");
        assert_eq!(fmt_time(65_250), "1:05.25");
    }
}
