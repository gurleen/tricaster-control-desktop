//! Small controls shared by the pages.

use std::rc::Rc;

use gpui_kit::{
    assets::IconName,
    base,
    component::{
        ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _, StyledExt as _,
        button::{Button, ButtonVariants as _},
        input::{Escape, Input, InputEvent, InputState, MoveDown, MoveUp},
        tooltip::Tooltip,
    },
    prelude::FluentBuilder as _,
    *,
};

use crate::model::PREVIEW_RATES;

/// Console colours. They keep their meaning in every theme, so they aren't
/// taken from it.
pub mod color {
    pub const RED: u32 = 0xdc2626;
    pub const AMBER: u32 = 0xfbbf24;
    pub const GREEN: u32 = 0x059669;
    pub const GREEN_BRIGHT: u32 = 0x10b981;
    pub const SKY: u32 = 0x0284c7;
    pub const VIOLET: u32 = 0x7c3aed;
    pub const VIOLET_DARK: u32 = 0x2e1065;
    pub const WHITE: u32 = 0xffffff;
    pub const BLACK: u32 = 0x000000;
}

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A console key: grey when off, filled with its colour when lit, with an
/// optional progress fill for fades.
#[derive(IntoElement)]
pub struct Key {
    id: ElementId,
    name: SharedString,
    icon: Option<IconName>,
    icon_size: f32,
    lit: Option<(u32, u32)>,
    progress: Option<f32>,
    tooltip: Option<SharedString>,
    disabled: bool,
    on_click: Option<ClickHandler>,
    style: StyleRefinement,
}

impl Key {
    pub fn new(id: impl Into<ElementId>, name: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            icon: None,
            icon_size: 16.,
            lit: None,
            progress: None,
            tooltip: None,
            disabled: false,
            on_click: None,
            style: StyleRefinement::default(),
        }
    }

    /// Shows an icon; the name becomes the tooltip.
    pub fn icon(mut self, icon: IconName, size: f32) -> Self {
        self.icon = Some(icon);
        self.icon_size = size;
        self.tooltip.get_or_insert(self.name.clone());
        self
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    /// Lights the key with a fill and a text colour.
    pub fn lit(mut self, on: bool, fill: u32, text: u32) -> Self {
        if on {
            self.lit = Some((fill, text));
        }
        self
    }

    /// Shows a running fade.
    pub fn fading(mut self, progress: Option<f32>) -> Self {
        self.progress = progress;
        self.lit(progress.is_some(), color::VIOLET_DARK, color::WHITE)
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl Styled for Key {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Key {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (fill, text, hover): (Hsla, Hsla, Hsla) = match self.lit {
            Some((fill, text)) => {
                let fill: Hsla = rgb(fill).into();
                (fill, rgb(text).into(), fill.opacity(0.85))
            }
            None => (theme.secondary, theme.muted_foreground, theme.accent),
        };
        let hover_text = if self.lit.is_some() {
            text
        } else {
            theme.foreground
        };
        let tooltip = self.tooltip;
        base::Button::new(self.id)
            .accessibility_label(self.name.clone())
            .disabled(self.disabled)
            .relative()
            .flex_shrink_0()
            .overflow_hidden()
            .h(px(20.))
            .px(px(6.))
            .rounded(px(4.))
            .text_size(px(10.))
            .font_semibold()
            .bg(fill)
            .text_color(text)
            .when(!self.disabled, |this| {
                this.hover(|s| s.bg(hover).text_color(hover_text))
            })
            .when(self.disabled, |this| this.opacity(0.4))
            .when_some(tooltip, |this, text| {
                this.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
            })
            .when_some(self.progress, |this, progress| {
                this.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .w(relative(progress))
                        .bg(rgb(color::VIOLET)),
                )
            })
            .child(match self.icon {
                Some(icon) => Icon::new(icon)
                    .size(px(self.icon_size))
                    .relative()
                    .into_any_element(),
                None => div().relative().child(self.name).into_any_element(),
            })
            .when_some(self.on_click, |this, f| {
                this.on_click(move |event, window, cx| f(event, window, cx))
            })
            .refine_style(&self.style)
    }
}

/// Strip of controls at the top of a page.
pub fn toolbar(cx: &App) -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap_2()
        .h(px(36.))
        .px_3()
        .border_b_1()
        .border_color(cx.theme().border)
        .text_xs()
        .overflow_hidden()
}

pub fn caption(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .flex_shrink_0()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

/// Vertical line between groups of toolbar items.
pub fn divider(cx: &App) -> Div {
    div()
        .flex_shrink_0()
        .w(px(1.))
        .h(px(16.))
        .mx_1()
        .bg(cx.theme().border)
}

/// Small uppercase heading.
pub fn heading(text: &str, cx: &App) -> Div {
    div()
        .flex_shrink_0()
        .text_size(px(10.))
        .font_medium()
        .text_color(cx.theme().muted_foreground)
        .child(SharedString::from(text.to_uppercase()))
}

/// Text that explains an empty area.
pub fn empty(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .p_4()
        .w_full()
        .text_center()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

/// A problem, in amber. Long text is cut and shown in full in a tooltip.
pub fn warning(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Stateful<Div> {
    let text = text.into();
    div()
        .id(id)
        .min_w_0()
        .truncate()
        .text_color(rgb(color::AMBER))
        .child(text.clone())
        .tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
}

pub fn dot(fill: impl Into<Hsla>) -> Div {
    div().flex_shrink_0().size(px(8.)).rounded_full().bg(fill.into())
}

/// `−  n  +`
pub fn stepper(
    id: &'static str,
    name: &str,
    text: String,
    (can_lower, can_raise): (bool, bool),
    on_step: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Div {
    let on_step = Rc::new(on_step);
    let button = |up: bool, enabled: bool| {
        let on_step = on_step.clone();
        let (icon, word) = if up {
            (IconName::Plus, "More")
        } else {
            (IconName::Minus, "Fewer")
        };
        let label = format!("{word} {name}");
        Button::new((id, up as usize))
            .icon(icon)
            .xsmall()
            .outline()
            .accessibility_label(label.clone())
            .tooltip(label)
            .disabled(!enabled)
            .on_click(move |_, window, cx| on_step(up, window, cx))
    };
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap_1()
        .child(button(false, can_lower))
        .child(div().min_w(px(18.)).text_center().child(text))
        .child(button(true, can_raise))
}

/// Off / 1 / 2 / 5 frames per second.
pub fn rate_picker(
    id: &'static str,
    fps: u32,
    on_pick: impl Fn(u32, &mut Window, &mut App) + 'static,
) -> Div {
    let on_pick = Rc::new(on_pick);
    div().flex().items_center().children(PREVIEW_RATES.map(|rate| {
        let on_pick = on_pick.clone();
        Button::new((id, rate as usize))
            .label(if rate == 0 {
                "Off".into()
            } else {
                format!("{rate} fps")
            })
            .xsmall()
            .ghost()
            .selected(rate == fps)
            .on_click(move |_, window, cx| on_pick(rate, window, cx))
    }))
}

// ---- number field ---------------------------------------------------------------

/// How a [`ValueField`] reads and shows its number.
#[derive(Clone, Copy)]
pub struct Format {
    pub parse: fn(&str) -> Option<f64>,
    pub show: fn(f64) -> String,
    /// Change per press of the up or down arrow key.
    pub step: f64,
}

impl Format {
    pub const SECONDS: Self = Self {
        parse: |text| {
            let n = text.trim().trim_end_matches('s').trim().parse::<f64>().ok()?;
            n.is_finite().then_some(n.clamp(0., 120.))
        },
        show: |n| format!("{}", (n * 10.).round() / 10.),
        step: 0.5,
    };
    pub const DB: Self = Self {
        parse: crate::audio::taper::parse_db,
        show: crate::audio::taper::fmt_db,
        step: 0.5,
    };
}

/// A text box for one number. Enter or leaving the box applies it, Escape puts
/// the old value back, and the up and down arrow keys step it.
pub struct ValueField {
    input: Entity<InputState>,
    name: SharedString,
    value: f64,
    format: Format,
    disabled: bool,
    _events: Subscription,
}

pub struct ValueChanged(pub f64);

impl EventEmitter<ValueChanged> for ValueField {}

impl ValueField {
    pub fn new(
        name: impl Into<SharedString>,
        value: f64,
        format: Format,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).default_value((format.show)(value)));
        let events = cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => {
                this.commit(window, cx);
                this.select_all(window, cx);
            }
            InputEvent::Blur => this.commit(window, cx),
            InputEvent::Focus => this.select_all(window, cx),
            InputEvent::Change => {}
        });
        Self {
            input,
            name: name.into(),
            value,
            format,
            disabled: false,
            _events: events,
        }
    }

    /// Shows a value set elsewhere, unless the box is being typed in.
    pub fn sync(&mut self, value: f64, window: &mut Window, cx: &mut Context<Self>) {
        if self.value != value {
            self.value = value;
            if !self.input.read(cx).focus_handle(cx).is_focused(window) {
                self.revert(window, cx);
            }
        }
    }

    pub fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        if self.disabled != disabled {
            self.disabled = disabled;
            cx.notify();
        }
    }

    fn select_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.select_all(window, cx));
    }

    fn revert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = (self.format.show)(self.value);
        self.input
            .update(cx, |input, cx| input.set_value(text, window, cx));
    }

    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.input.read(cx).value();
        // Leaving the box untouched must not round the value it shows.
        if typed != (self.format.show)(self.value)
            && let Some(value) = (self.format.parse)(&typed)
        {
            self.value = value;
            cx.emit(ValueChanged(value));
        }
        self.revert(window, cx);
    }

    fn step(&mut self, up: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.commit(window, cx);
        let by = if up { self.format.step } else { -self.format.step };
        let text = (self.format.show)(self.value + by);
        self.input
            .update(cx, |input, cx| input.set_value(text, window, cx));
        self.commit(window, cx);
        self.select_all(window, cx);
    }
}

impl Render for ValueField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w_full()
            .font_family(cx.theme().mono_font_family.clone())
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                cx.stop_propagation();
                this.step(true, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                cx.stop_propagation();
                this.step(false, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                this.revert(window, cx);
                window.blur(cx);
            }))
            .child(
                Input::new(&self.input)
                    .xsmall()
                    .aria_label(self.name.clone())
                    .disabled(self.disabled),
            )
    }
}
