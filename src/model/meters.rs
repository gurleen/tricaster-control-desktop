use std::time::Instant;

use gpui_kit::*;

use super::{Device, DeviceEvent};
use crate::tricaster::{
    Channel,
    connection::TaskGuard,
    vu::{self, Level, Meters},
};

/// Live audio levels. Only connected while something shows meters.
pub struct MeterFeed {
    device: Entity<Device>,
    meters: Meters,
    wanted: bool,
    feed: Option<(TaskGuard, Task<()>)>,
}

impl MeterFeed {
    pub fn new(device: Entity<Device>, cx: &mut Context<Self>) -> Self {
        cx.subscribe(&device, |this, _, event, cx| {
            if matches!(event, DeviceEvent::Switched) {
                this.feed = None;
                this.meters.clear();
                this.sync(cx);
            }
        })
        .detach();
        Self {
            device,
            meters: Meters::default(),
            wanted: false,
            feed: None,
        }
    }

    pub fn set_wanted(&mut self, wanted: bool, cx: &mut Context<Self>) {
        if self.wanted != wanted {
            self.wanted = wanted;
            self.sync(cx);
        }
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        if !self.wanted {
            self.feed = None;
            self.meters.clear();
        } else if self.feed.is_none()
            && let Some(endpoint) = self.device.read(cx).endpoint()
        {
            let (guard, records) = vu::watch(endpoint);
            let task = cx.spawn(async move |this, cx| {
                while let Ok(records) = records.recv().await {
                    let updated = this.update(cx, |this, cx| {
                        let rows = &this.device.read(cx).layout().rows;
                        this.meters.apply(&records, rows, Instant::now());
                        cx.notify();
                    });
                    if updated.is_err() {
                        return;
                    }
                }
            });
            self.feed = Some((guard, task));
        }
    }

    pub fn level(&self, ch: &Channel) -> Option<&Level> {
        self.meters.get(ch)
    }
}
