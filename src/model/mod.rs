//! App state shared by every window. Views read these entities and call them
//! to change things; they never talk to the network themselves.

mod device;
mod fades;
mod macros;
mod media;
mod meters;
mod preview;
mod settings;
mod sound;
mod thumbnails;

use gpui_kit::*;

pub use device::{Device, DeviceEvent};
pub use fades::{FadeCompleted, Fades};
pub use macros::MacroRunner;
pub use media::Media;
pub use meters::MeterFeed;
pub use preview::{Picture, Preview};
pub use settings::{
    MAX_BANKS, MAX_GRID, MacroView, MultiviewSettings, PREVIEW_RATES, Page, Placed, Settings, SettingsStore,
    Tile, WindowPlace,
};
pub use sound::{Playback, SoundTransport};
pub use thumbnails::Thumbnails;

/// Handles to the shared state.
#[derive(Clone)]
pub struct Hub {
    pub settings: Entity<SettingsStore>,
    pub device: Entity<Device>,
    pub fades: Entity<Fades>,
    pub macros: Entity<MacroRunner>,
    pub media: Entity<Media>,
    pub meters: Entity<MeterFeed>,
    pub sound: Entity<SoundTransport>,
    pub thumbnails: Entity<Thumbnails>,
}

impl Global for Hub {}

impl Hub {
    pub fn init(cx: &mut App) {
        let settings = cx.new(|_| SettingsStore::load());
        let device = cx.new(|_| Device::default());
        let fades = cx.new(|_| Fades::new(device.clone()));
        let macros = cx.new(|_| MacroRunner::new(device.clone(), settings.clone()));
        let media = cx.new(|cx| Media::new(device.clone(), cx));
        let meters = cx.new(|cx| MeterFeed::new(device.clone(), cx));
        let sound = cx.new(|cx| SoundTransport::new(device.clone(), fades.clone(), settings.clone(), cx));
        let thumbnails = cx.new(|cx| Thumbnails::new(device.clone(), cx));
        cx.on_app_quit({
            let settings = settings.clone();
            move |cx| {
                settings.update(cx, |s, _| s.save_now());
                async {}
            }
        })
        .detach();
        cx.set_global(Self {
            settings,
            device,
            fades,
            macros,
            media,
            meters,
            sound,
            thumbnails,
        });
    }

    pub fn get(cx: &App) -> Self {
        cx.global::<Self>().clone()
    }
}
