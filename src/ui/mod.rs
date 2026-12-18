//! Windows, menus and pages.

mod audio;
mod ddr;
mod library;
mod macros;
mod main_window;
mod menus;
mod meter;
mod multiview;
mod player;
mod settings;
mod snapshots;
mod sound;
mod strip;
mod widgets;

use gpui_kit::{component::TitleBar, *};

use crate::model::{Hub, WindowPlace};

actions!(
    tricaster,
    [
        About,
        OpenSettings,
        Quit,
        CloseWindow,
        Minimize,
        Zoom,
        ToggleFullscreen,
        ShowAudio,
        ShowDdr,
        ShowMultiview,
        ShowMacros,
        OpenMultiviewWindow,
        ToggleSnapshots,
        ToggleSound,
        ClearSolo,
        CaptureSnapshot,
        StopFades,
        StopDdrs,
        StopMacros,
    ]
);

/// Recalls or stores one of the TriCaster's mixer memories.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = tricaster, no_json)]
pub struct UseMemory {
    pub slot: usize,
    pub store: bool,
}

/// Windows that are open at most once.
#[derive(Default)]
struct Windows {
    settings: Option<AnyWindowHandle>,
    multiview: Option<AnyWindowHandle>,
}

impl Global for Windows {}

pub fn start(cx: &mut App) {
    component::Theme::change(component::ThemeMode::Dark, None, cx);
    cx.set_global(Windows::default());
    Hub::init(cx);
    settings::connect_saved(cx);
    menus::init(cx);
    open_main_window(cx);
    cx.activate(true);
}

fn open_main_window(cx: &mut App) {
    let saved = Hub::get(cx).settings.read(cx).get().window;
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(main_window_bounds(saved, cx))),
        window_min_size: Some(size(px(980.), px(620.))),
        ..TitleBar::window_options()
    };
    let opened = gpui_kit::open_window(options, cx, |window, cx| {
        window.set_window_title("TriCaster Control");
        // The app is its main window: closing it quits.
        window.on_window_should_close(cx, |_, cx| {
            cx.quit();
            true
        });
        cx.new(|cx| main_window::MainWindow::new(window, cx))
    });
    cx.spawn(async move |cx| {
        if opened.await.is_ok() {
            cx.update(|cx| {
                if Hub::get(cx).settings.read(cx).get().address.trim().is_empty() {
                    settings::open(cx);
                }
            });
        }
    })
    .detach();
}

/// Where the window was last time, if that is still on a screen.
fn main_window_bounds(saved: Option<WindowPlace>, cx: &App) -> Bounds<Pixels> {
    saved
        .map(|p| Bounds::new(point(px(p.x), px(p.y)), size(px(p.width), px(p.height))))
        .filter(|bounds| cx.displays().iter().any(|d| d.bounds().intersects(bounds)))
        .unwrap_or_else(|| Bounds::centered(None, size(px(1440.), px(900.)), cx))
}

/// Brings `existing` forward. Returns false if it isn't open any more.
fn focus_existing(existing: Option<AnyWindowHandle>, cx: &mut App) -> bool {
    existing.is_some_and(|w| w.update(cx, |_, window, _| window.activate_window()).is_ok())
}
