// Release builds on Windows open no console window next to the app.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use gpui_kit::assets::AllAssets;

fn main() {
    tricaster_control::stay_awake();
    gpui_kit::application().with_assets(AllAssets).run(|cx| {
        gpui_kit::init(cx);
        tricaster_control::ui::start(cx);
    });
}
