//! Stereo level meters, painted directly because they change many times a second.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{component::ActiveTheme as _, *};

use crate::{
    model::Hub,
    tricaster::{
        Channel,
        vu::{Level, VU_CEIL, VU_FLOOR},
    },
};

const GREEN: u32 = 0x22c55e;
const YELLOW: u32 = 0xeab308;
const RED: u32 = 0xdc2626;
/// Meter colours and the level each one starts at.
const BANDS: [(f32, u32); 3] = [(VU_FLOOR, GREEN), (0., YELLOW), (10., RED)];
const GAP: f32 = 1.;

/// Part of the meter that is lit at `db`.
fn lit(db: f32) -> f32 {
    ((db - VU_FLOOR) / (VU_CEIL - VU_FLOOR)).clamp(0., 1.)
}

/// Left and right level of one channel. Redraws itself as levels come in.
pub struct Meter {
    channel: Channel,
    axis: Axis,
    shown: Option<Shown>,
    /// Whether any of it was inside the visible area when last painted. A meter
    /// scrolled out of view is drawn afresh when it scrolls back in, so until
    /// then its changes need no redraw.
    in_view: Rc<Cell<bool>>,
    _levels: Subscription,
}

/// What is on screen, in whole steps, so changes too small to see cost nothing.
#[derive(Clone, Copy, PartialEq)]
struct Shown {
    level: [u16; 2],
    peak: [u16; 2],
    muted: bool,
}

const STEPS: f32 = 400.;

impl Shown {
    fn new(level: &Level) -> Self {
        let step = |db: f32| (lit(db) * STEPS) as u16;
        Self {
            level: level.db.map(step),
            peak: level.peak.map(step),
            muted: level.muted,
        }
    }
}

impl Meter {
    pub fn new(channel: Channel, axis: Axis, cx: &mut Context<Self>) -> Self {
        let levels = cx.observe(&Hub::get(cx).meters, |this, feed, cx| {
            let shown = feed.read(cx).level(&this.channel).map(Shown::new);
            if this.shown != shown {
                this.shown = shown;
                if this.in_view.get() {
                    cx.notify();
                }
            }
        });
        Self {
            channel,
            axis,
            shown: None,
            in_view: Rc::new(Cell::new(true)),
            _levels: levels,
        }
    }
}

impl Render for Meter {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (shown, axis, in_view) = (self.shown, self.axis, self.in_view.clone());
        let well = cx.theme().background.blend(black().opacity(0.5));
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                in_view.set(window.content_mask().bounds.intersects(&bounds));
                paint(bounds, axis, well, shown, window);
            },
        )
        .size_full()
    }
}

fn paint(bounds: Bounds<Pixels>, axis: Axis, well: Hsla, shown: Option<Shown>, window: &mut Window) {
    let vertical = axis == Axis::Vertical;
    let (length, width) = match vertical {
        true => (bounds.size.height, bounds.size.width),
        false => (bounds.size.width, bounds.size.height),
    };
    let bar = (width - px(GAP)) / 2.;
    // A stretch of one bar, from and to given as parts of its length.
    let stretch = |side: usize, from: f32, to: f32| {
        let across = (bar + px(GAP)) * side as f32;
        let (start, span) = (length * from, length * (to - from));
        if vertical {
            Bounds::new(
                point(bounds.left() + across, bounds.bottom() - start - span),
                size(bar, span),
            )
        } else {
            Bounds::new(
                point(bounds.left() + start, bounds.top() + across),
                size(span, bar),
            )
        }
    };
    for side in 0..2 {
        window.paint_quad(fill(stretch(side, 0., 1.), well));
        let Some(shown) = shown else { continue };
        let faded = if shown.muted { 0.35 } else { 1. };
        let level = shown.level[side] as f32 / STEPS;
        for (i, (from, colour)) in BANDS.into_iter().enumerate() {
            let start = lit(from);
            let end = BANDS.get(i + 1).map_or(1., |(next, _)| lit(*next)).min(level);
            if end > start {
                window.paint_quad(fill(stretch(side, start, end), rgb(colour).opacity(faded)));
            }
        }
        let peak = shown.peak[side] as f32 / STEPS;
        if peak > 0.01 {
            let (_, colour) = BANDS
                .into_iter()
                .rfind(|(from, _)| peak >= lit(*from))
                .unwrap_or(BANDS[0]);
            let tick = 2. / f32::from(length).max(1.);
            let mark = stretch(side, (peak - tick).max(0.), peak);
            window.paint_quad(fill(mark, rgb(colour).opacity(faded)));
        }
    }
}
