use std::sync::Arc;

use gpui_kit::*;
use image::RgbaImage;

use crate::tricaster::{
    Endpoint,
    connection::TaskGuard,
    video::{self, Request, Update},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picture {
    Connecting,
    Live,
    /// Fetching stills because the video socket is unavailable.
    Stills,
    Failed,
}

/// A live picture of one video source.
pub struct Preview {
    request: Request,
    pub image: Option<Arc<RenderImage>>,
    pub picture: Picture,
    _feed: TaskGuard,
    _updates: Task<()>,
}

impl Preview {
    pub fn new(endpoint: Endpoint, request: Request, cx: &mut Context<Self>) -> Self {
        let (feed, updates) = video::watch(endpoint, request.clone());
        let task = cx.spawn(async move |this, cx| {
            while let Ok(update) = updates.recv().await {
                if this.update(cx, |this, cx| this.apply(update, cx)).is_err() {
                    return;
                }
            }
        });
        cx.on_release(|this, cx| {
            if let Some(image) = this.image.take() {
                cx.drop_image(image, None);
            }
        })
        .detach();
        Self {
            request,
            image: None,
            picture: Picture::Connecting,
            _feed: feed,
            _updates: task,
        }
    }

    fn apply(&mut self, update: Update, cx: &mut Context<Self>) {
        match update {
            Update::Live => self.picture = Picture::Live,
            Update::Stills => self.picture = Picture::Stills,
            Update::Failed => self.picture = Picture::Failed,
            Update::Frame(frame) => {
                // Frames stay in the GPU atlas until they are dropped from it.
                if let Some(old) = self.image.replace(render_image(frame)) {
                    cx.drop_image(old, None);
                }
            }
        }
        cx.notify();
    }

    /// Keeps `slot` showing `request`, opening or closing the feed as needed.
    pub fn sync(
        slot: &mut Option<Entity<Self>>,
        endpoint: Option<Endpoint>,
        request: Option<Request>,
        cx: &mut App,
    ) {
        let (Some(endpoint), Some(request)) = (endpoint, request) else {
            *slot = None;
            return;
        };
        if slot.as_ref().is_none_or(|p| p.read(cx).request != request) {
            *slot = Some(cx.new(|cx| Self::new(endpoint, request, cx)));
        }
    }
}

/// GPUI wants BGRA.
pub fn render_image(mut image: RgbaImage) -> Arc<RenderImage> {
    for pixel in image.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Arc::new(RenderImage::new([image::Frame::new(image)]))
}
