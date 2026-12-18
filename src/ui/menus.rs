//! Menu bar, keyboard shortcuts and what they do.

use gpui_kit::{component::input, *};

use super::{
    About, CaptureSnapshot, ClearSolo, CloseWindow, Minimize, OpenMultiviewWindow, OpenSettings, Quit,
    ShowAudio, ShowDdr, ShowMacros, ShowMultiview, StopDdrs, StopFades, StopMacros, ToggleFullscreen,
    ToggleSnapshots, ToggleSound, UseMemory, Zoom, audio, ddr, multiview, settings, snapshots,
};
use crate::{
    model::{Hub, Page, Settings},
    tricaster::Shortcut,
};

/// ⌘ on macOS, Ctrl elsewhere.
macro_rules! main_key {
    ($rest:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $rest)
        } else {
            concat!("ctrl-", $rest)
        }
    };
}

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(main_key!(","), OpenSettings, None),
        KeyBinding::new(main_key!("q"), Quit, None),
        KeyBinding::new(main_key!("w"), CloseWindow, None),
        KeyBinding::new(main_key!("m"), Minimize, None),
        KeyBinding::new(main_key!("1"), ShowAudio, None),
        KeyBinding::new(main_key!("2"), ShowDdr, None),
        KeyBinding::new(main_key!("3"), ShowMultiview, None),
        KeyBinding::new(main_key!("4"), ShowMacros, None),
        KeyBinding::new(main_key!("shift-m"), OpenMultiviewWindow, None),
        KeyBinding::new(main_key!("alt-s"), ToggleSnapshots, None),
        KeyBinding::new(main_key!("alt-p"), ToggleSound, None),
        KeyBinding::new(main_key!("shift-s"), CaptureSnapshot, None),
        KeyBinding::new(main_key!("."), StopFades, None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("ctrl-cmd-f", ToggleFullscreen, None),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("f11", ToggleFullscreen, None),
    ]);

    cx.on_action(|_: &About, cx| {
        in_active_window(cx, |window, cx| {
            let version = format!("Version {}", env!("CARGO_PKG_VERSION"));
            drop(window.prompt(
                PromptLevel::Info,
                "TriCaster Control",
                Some(&version),
                &["OK"],
                cx,
            ));
        });
    });
    cx.on_action(|_: &OpenSettings, cx| settings::open(cx));
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &Minimize, cx| in_active_window(cx, |window, _| window.minimize_window()));
    cx.on_action(|_: &Zoom, cx| in_active_window(cx, |window, _| window.zoom_window()));
    cx.on_action(|_: &ToggleFullscreen, cx| in_active_window(cx, |w, _| w.toggle_fullscreen()));
    cx.on_action(|_: &ShowAudio, cx| edit(cx, |s| s.page = Page::Audio));
    cx.on_action(|_: &ShowDdr, cx| edit(cx, |s| s.page = Page::Ddr));
    cx.on_action(|_: &ShowMultiview, cx| edit(cx, |s| s.page = Page::Multiview));
    cx.on_action(|_: &ShowMacros, cx| edit(cx, |s| s.page = Page::Macros));
    cx.on_action(|_: &OpenMultiviewWindow, cx| multiview::open_window(cx));
    // These belong to the mixer, so they bring it up.
    cx.on_action(|_: &ToggleSnapshots, cx| {
        edit(cx, |s| {
            s.show_snapshots = s.page != Page::Audio || !s.show_snapshots
        });
        edit(cx, |s| s.page = Page::Audio);
    });
    cx.on_action(|_: &ToggleSound, cx| {
        edit(cx, |s| s.show_sound = s.page != Page::Audio || !s.show_sound);
        edit(cx, |s| s.page = Page::Audio);
    });
    cx.on_action(|_: &CaptureSnapshot, cx| {
        edit(cx, |s| s.page = Page::Audio);
        in_active_window(cx, snapshots::capture);
    });
    cx.on_action(|_: &ClearSolo, cx| {
        Hub::get(cx)
            .device
            .update(cx, |d, cx| d.send(Shortcut::ClearSolo, cx));
    });
    cx.on_action(|_: &StopFades, cx| Hub::get(cx).fades.update(cx, |f, cx| f.stop_all(cx)));
    cx.on_action(|_: &StopDdrs, cx| ddr::stop_all(cx));
    cx.on_action(|_: &StopMacros, cx| Hub::get(cx).macros.update(cx, |m, cx| m.stop_all(cx)));
    cx.on_action(|action: &UseMemory, cx| audio::memory(action.slot, action.store, cx));

    // Check marks are part of the menu, so it is rebuilt when they change.
    let mut shown = None;
    let mut refresh = move |cx: &mut App| {
        let s = Hub::get(cx).settings.read(cx).get();
        let checks = (s.page, s.show_snapshots, s.show_sound);
        if shown.replace(checks) != Some(checks) {
            cx.set_menus(menus(checks));
        }
    };
    refresh(cx);
    cx.observe(&Hub::get(cx).settings, move |_, cx| refresh(cx))
        .detach();
}

fn edit(cx: &mut App, change: impl FnOnce(&mut Settings)) {
    Hub::get(cx).settings.update(cx, |s, cx| s.edit(cx, change));
}

/// Runs once the window has finished handling the key or click that led here.
fn in_active_window(cx: &mut App, f: impl FnOnce(&mut Window, &mut App) + 'static) {
    cx.defer(|cx| {
        if let Some(window) = cx.active_window() {
            let _ = window.update(cx, |_, window, cx| f(window, cx));
        }
    });
}

fn menus((page, snapshots, sound): (Page, bool, bool)) -> Vec<Menu> {
    let memories = |name: &'static str, store: bool| {
        let item = |slot| MenuItem::action(format!("Memory {}", slot + 1), UseMemory { slot, store });
        MenuItem::submenu(Menu::new(name).items((0..audio::MEMORIES).map(item)))
    };
    vec![
        Menu::new("TriCaster Control").items([
            MenuItem::action("About TriCaster Control", About),
            MenuItem::separator(),
            MenuItem::action("Settings…", OpenSettings),
            MenuItem::separator(),
            MenuItem::action("Quit TriCaster Control", Quit),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", input::Undo, OsAction::Undo),
            MenuItem::os_action("Redo", input::Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", input::Cut, OsAction::Cut),
            MenuItem::os_action("Copy", input::Copy, OsAction::Copy),
            MenuItem::os_action("Paste", input::Paste, OsAction::Paste),
            MenuItem::os_action("Select All", input::SelectAll, OsAction::SelectAll),
        ]),
        Menu::new("View").items([
            MenuItem::action("Audio", ShowAudio).checked(page == Page::Audio),
            MenuItem::action("DDR", ShowDdr).checked(page == Page::Ddr),
            MenuItem::action("Multiview", ShowMultiview).checked(page == Page::Multiview),
            MenuItem::action("Macros", ShowMacros).checked(page == Page::Macros),
            MenuItem::separator(),
            MenuItem::action("Snapshots", ToggleSnapshots).checked(snapshots),
            MenuItem::action("Sound Player", ToggleSound).checked(sound),
            MenuItem::separator(),
            MenuItem::action("Multiview in New Window", OpenMultiviewWindow),
            MenuItem::action("Toggle Full Screen", ToggleFullscreen),
        ]),
        Menu::new("Mixer").items([
            memories("Recall Memory", false),
            memories("Store to Memory", true),
            MenuItem::separator(),
            MenuItem::action("Clear Solo", ClearSolo),
            MenuItem::separator(),
            MenuItem::action("Capture Snapshot", CaptureSnapshot),
            MenuItem::action("Stop All Fades", StopFades),
        ]),
        Menu::new("Playback").items([
            MenuItem::action("Stop All DDRs", StopDdrs),
            MenuItem::action("Stop All Macros", StopMacros),
        ]),
        Menu::new("Window").items([
            MenuItem::action("Minimize", Minimize),
            MenuItem::action("Zoom", Zoom),
            MenuItem::action("Close", CloseWindow),
        ]),
    ]
}
