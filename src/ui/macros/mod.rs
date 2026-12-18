//! The Macros page: an editor for macros on a timeline, and a pad of buttons
//! that play them.

mod browser;
mod editor;
mod inspector;
mod pad;
mod timeline;

use gpui_kit::{
    component::{
        Sizable as _,
        tab::{Tab, TabBar},
    },
    *,
};

use super::player::DragLabel;
use crate::{
    macros::Step,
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
