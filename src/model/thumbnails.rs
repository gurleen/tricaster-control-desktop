use std::{
    collections::HashMap,
    sync::{Arc, LazyLock},
};

use anyhow::Context as _;
use gpui_kit::*;
use tokio::sync::Semaphore;

use super::{Device, DeviceEvent, preview::render_image};
use crate::tricaster::{connection::request, video};

/// Pixels kept per thumbnail: twice the size it is drawn at.
const SIZE: (u32, u32) = (128, 72);
/// Requests at a time, so a long list doesn't swamp the TriCaster.
static SLOTS: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(4));

enum Thumbnail {
    Loading(#[expect(dead_code, reason = "dropping the task cancels it")] Task<()>),
    Ready(Arc<RenderImage>),
    Missing,
}

/// Pictures of media files, fetched when first shown.
pub struct Thumbnails {
    device: Entity<Device>,
    images: HashMap<String, Thumbnail>,
}

impl Thumbnails {
    pub fn new(device: Entity<Device>, cx: &mut Context<Self>) -> Self {
        cx.subscribe(&device, |this, _, event, cx| {
            if matches!(event, DeviceEvent::Switched) {
                this.clear(cx);
            }
        })
        .detach();
        Self {
            device,
            images: HashMap::new(),
        }
    }

    /// Forgets every picture, so files replaced on the TriCaster reload.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        for (_, thumbnail) in self.images.drain() {
            if let Thumbnail::Ready(image) = thumbnail {
                cx.drop_image(image, None);
            }
        }
        cx.notify();
    }

    pub fn get(&mut self, path: &str, cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
        match self.images.get(path) {
            Some(Thumbnail::Ready(image)) => return Some(image.clone()),
            Some(_) => return None,
            None => {}
        }
        let endpoint = self.device.read(cx).endpoint()?;
        let key = path.to_string();
        let task = cx.spawn(async move |this, cx| {
            let file = key.clone();
            let load = request(async move {
                let _slot = SLOTS.acquire().await?;
                video::thumbnail(endpoint, file, SIZE)
                    .await
                    .context("no thumbnail")
            });
            let thumbnail = match load.await {
                Ok(image) => Thumbnail::Ready(render_image(image)),
                Err(_) => Thumbnail::Missing,
            };
            let _ = this.update(cx, |this, cx| {
                this.images.insert(key, thumbnail);
                cx.notify();
            });
        });
        self.images.insert(path.to_string(), Thumbnail::Loading(task));
        None
    }
}
