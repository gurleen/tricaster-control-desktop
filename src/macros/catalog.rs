//! Everything a macro can tell the TriCaster to do, grouped for browsing:
//! category → group → action. An action is a shortcut name with blanks
//! (`{bus}{layer}_auto`) and the parameters that fill them in.
//!
//! Macros store an action's id and its arguments as text, so ids must not
//! change once released. A test checks every name against
//! `config/shortcuts_cfg.xml`.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, LazyLock},
};

use crate::tricaster::shortcut::{Value, Wire};

pub struct Catalog {
    pub categories: Vec<Category>,
    by_id: HashMap<String, (usize, usize, usize)>,
}

pub struct Category {
    pub name: &'static str,
    pub groups: Vec<Group>,
}

pub struct Group {
    pub name: &'static str,
    pub actions: Vec<Action>,
}

pub struct Action {
    /// Stored in macros; never change it.
    pub id: &'static str,
    pub label: &'static str,
    /// Shortcut name, with `{key}` for each parameter whose role is `Name`.
    pub name: &'static str,
    pub params: Vec<Param>,
    pub note: Option<&'static str>,
}

#[derive(Clone)]
pub struct Param {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    pub role: Role,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Role {
    /// Fills `{key}` in the shortcut name.
    Name,
    /// The shortcut's value.
    Value,
    /// A dictionary entry, sent as XML.
    Entry(&'static str),
}

#[derive(Clone)]
pub enum Kind {
    /// One of a list. With `int`, the choice's id is sent as a number, and an
    /// empty id sends no value at all.
    Choice {
        options: Arc<[Choice]>,
        int: bool,
    },
    /// A position the operator counts from 1; the TriCaster counts from 0.
    Index {
        max: usize,
    },
    Int {
        min: usize,
        max: usize,
        default: usize,
    },
    Number {
        min: f64,
        max: f64,
        default: f64,
        step: f64,
        unit: &'static str,
    },
    Bool {
        default: bool,
    },
    /// With `optional`, empty text sends no value.
    Text {
        placeholder: &'static str,
        optional: bool,
    },
    /// Not shown; always this value.
    Fixed(Value),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub id: String,
    pub label: String,
}

fn choice(id: impl Into<String>, label: impl Into<String>) -> Choice {
    Choice {
        id: id.into(),
        label: label.into(),
    }
}

impl Kind {
    pub fn default_arg(&self) -> String {
        match self {
            Self::Choice { options, .. } => options.first().map(|c| c.id.clone()).unwrap_or_default(),
            Self::Index { .. } => "1".into(),
            Self::Int { default, .. } => default.to_string(),
            Self::Number { default, .. } => fmt_number(*default),
            Self::Bool { default } => default.to_string(),
            Self::Text { .. } => String::new(),
            Self::Fixed(value) => value.to_string(),
        }
    }

    /// What goes on the wire for a stored argument. `None` sends nothing.
    pub fn value(&self, arg: &str) -> Option<Value> {
        let arg = arg.trim();
        match self {
            Self::Choice { int: false, .. } => Some(Value::Text(arg.into())),
            Self::Choice { int: true, .. } => arg.parse().ok().map(Value::Int),
            Self::Index { max } => Some(Value::Int(arg.parse::<usize>().unwrap_or(1).clamp(1, *max) - 1)),
            Self::Int { min, max, default } => Some(Value::Int(
                arg.parse::<usize>().unwrap_or(*default).clamp(*min, *max),
            )),
            Self::Number {
                min, max, default, ..
            } => {
                let n = arg
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .unwrap_or(*default);
                Some(Value::Double(n.clamp(*min, *max)))
            }
            Self::Bool { .. } => Some(Value::Bool(arg == "true")),
            Self::Text { optional: true, .. } if arg.is_empty() => None,
            Self::Text { .. } => Some(Value::Text(arg.into())),
            Self::Fixed(value) => Some(value.clone()),
        }
    }

    /// The argument as the operator reads it.
    pub fn show(&self, arg: &str) -> String {
        match self {
            Self::Choice { options, .. } => options
                .iter()
                .find(|c| c.id == arg)
                .map_or_else(|| arg.to_string(), |c| c.label.clone()),
            Self::Number { unit, .. } => format!("{arg}{unit}"),
            Self::Bool { .. } => if arg == "true" { "On" } else { "Off" }.into(),
            Self::Text { .. } => format!("“{arg}”"),
            Self::Index { .. } | Self::Int { .. } | Self::Fixed(_) => arg.into(),
        }
    }

    pub fn is_shown(&self) -> bool {
        !matches!(self, Self::Fixed(_))
    }
}

/// `1.5`, `-6`, `0.25`: no trailing zeros.
pub fn fmt_number(n: f64) -> String {
    let s = format!("{:.3}", (n * 1000.).round() / 1000.);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

impl Action {
    fn arg<'a>(&self, param: &Param, args: &'a BTreeMap<String, String>) -> std::borrow::Cow<'a, str> {
        match args.get(param.key) {
            Some(arg) => arg.into(),
            None => param.kind.default_arg().into(),
        }
    }

    pub fn default_args(&self) -> BTreeMap<String, String> {
        self.params
            .iter()
            .filter(|p| p.kind.is_shown())
            .map(|p| (p.key.to_string(), p.kind.default_arg()))
            .collect()
    }

    pub fn wire(&self, args: &BTreeMap<String, String>) -> Wire {
        let mut name = self.name.to_string();
        let mut value = None;
        let mut entries = vec![];
        for p in &self.params {
            let arg = self.arg(p, args);
            match p.role {
                Role::Name => name = name.replace(&format!("{{{}}}", p.key), arg.trim()),
                Role::Value => value = p.kind.value(&arg),
                Role::Entry(key) => entries.extend(p.kind.value(&arg).map(|v| (key.to_string(), v))),
            }
        }
        Wire {
            name: name.trim().to_string(),
            value,
            entries,
        }
    }

    /// "Auto · Main · Background"
    pub fn summary(&self, args: &BTreeMap<String, String>) -> String {
        let mut parts = vec![self.label.to_string()];
        for p in self.params.iter().filter(|p| p.kind.is_shown()) {
            let arg = self.arg(p, args);
            let shown = p.kind.show(&arg);
            parts.push(match p.kind {
                Kind::Index { .. } | Kind::Int { .. } => format!("{} {shown}", p.label),
                _ if shown.is_empty() => continue,
                _ => shown,
            });
        }
        parts.join(" · ")
    }
}

impl Catalog {
    pub fn get() -> &'static Self {
        static CATALOG: LazyLock<Catalog> = LazyLock::new(Catalog::build);
        &CATALOG
    }

    pub fn action(&self, id: &str) -> Option<&Action> {
        let &(c, g, a) = self.by_id.get(id)?;
        Some(&self.categories[c].groups[g].actions[a])
    }

    /// Category and group names of an action, for display.
    pub fn path(&self, id: &str) -> Option<(&'static str, &'static str)> {
        let &(c, g, _) = self.by_id.get(id)?;
        let category = &self.categories[c];
        Some((category.name, category.groups[g].name))
    }

    pub fn actions(&self) -> impl Iterator<Item = &Action> {
        self.categories
            .iter()
            .flat_map(|c| &c.groups)
            .flat_map(|g| &g.actions)
    }

    fn build() -> Self {
        let categories = categories();
        let mut by_id = HashMap::new();
        for (c, category) in categories.iter().enumerate() {
            for (g, group) in category.groups.iter().enumerate() {
                for (a, action) in group.actions.iter().enumerate() {
                    let clash = by_id.insert(action.id.to_string(), (c, g, a));
                    debug_assert!(clash.is_none(), "two actions are called {}", action.id);
                }
            }
        }
        Self { categories, by_id }
    }
}

// ---- building ---------------------------------------------------------------------

fn act(id: &'static str, label: &'static str, name: &'static str) -> Action {
    Action {
        id,
        label,
        name,
        params: vec![],
        note: None,
    }
}

impl Action {
    fn with(mut self, param: Param) -> Self {
        self.params.push(param);
        self
    }

    fn note(mut self, note: &'static str) -> Self {
        self.note = Some(note);
        self
    }
}

fn group(name: &'static str, actions: Vec<Action>) -> Group {
    Group { name, actions }
}

/// A part of the shortcut name, picked from a list.
fn pick(key: &'static str, label: &'static str, options: &Arc<[Choice]>) -> Param {
    Param {
        key,
        label,
        kind: Kind::Choice {
            options: options.clone(),
            int: false,
        },
        role: Role::Name,
    }
}

fn value(label: &'static str, kind: Kind) -> Param {
    Param {
        key: "value",
        label,
        kind,
        role: Role::Value,
    }
}

fn entry(key: &'static str, label: &'static str, kind: Kind) -> Param {
    Param {
        key,
        label,
        kind,
        role: Role::Entry(key),
    }
}

fn number(min: f64, max: f64, default: f64, step: f64, unit: &'static str) -> Kind {
    Kind::Number {
        min,
        max,
        default,
        step,
        unit,
    }
}

fn text(placeholder: &'static str) -> Kind {
    Kind::Text {
        placeholder,
        optional: false,
    }
}

fn on_off(default: bool) -> Kind {
    Kind::Bool { default }
}

fn options(list: Vec<Choice>) -> Arc<[Choice]> {
    list.into()
}

fn numbered(id: &str, label: &str, range: std::ops::RangeInclusive<usize>) -> Vec<Choice> {
    range
        .map(|i| choice(format!("{id}{i}"), format!("{label} {i}")))
        .collect()
}

/// Video inputs a TriCaster 2 Elite has.
const INPUTS: usize = 32;

/// Switcher sources by their internal names.
fn sources() -> Vec<Choice> {
    let mut list = numbered("input", "Input", 1..=INPUTS);
    list.extend(numbered("ddr", "DDR", 1..=4));
    list.extend(numbered("gfx", "GFX", 1..=2));
    list.extend(numbered("bfr", "Buffer", 1..=15));
    list.extend(numbered("v", "M/E", 1..=8));
    list.push(choice("black", "Black"));
    list
}

fn categories() -> Vec<Category> {
    vec![
        switcher(),
        mes(),
        positioning(),
        media(),
        audio(),
        record_stream(),
        ptz(),
        outputs(),
        livestory(),
        system(),
    ]
}

/// Main, the M/Es and Previz.
fn buses() -> Arc<[Choice]> {
    let mut list = vec![choice("main", "Main")];
    list.extend(numbered("v", "M/E", 1..=8));
    list.push(choice("previz", "Previz"));
    options(list)
}

fn switcher() -> Category {
    let buses = buses();
    let layers = options(vec![
        choice("", "Selected layers"),
        choice("_background", "Background"),
        choice("_dsk1", "DSK 1"),
        choice("_dsk2", "DSK 2"),
        choice("_dsk3", "DSK 3"),
        choice("_dsk4", "DSK 4"),
        choice("_ftb", "Fade to black"),
    ]);
    let keys = options(vec![
        choice("_dsk1", "DSK 1"),
        choice("_dsk2", "DSK 2"),
        choice("_dsk3", "DSK 3"),
        choice("_dsk4", "DSK 4"),
    ]);
    let source = || {
        value(
            "Source",
            Kind::Choice {
                options: options(sources()),
                int: false,
            },
        )
    };
    let bus = || pick("bus", "Bus", &buses);
    let layer = || pick("layer", "Layer", &layers);
    let both = |id, label, suffix| act(id, label, suffix).with(bus()).with(layer());
    let rows = options(vec![
        choice("a", "A (Program)"),
        choice("b", "B (Preview)"),
        choice("c", "C"),
        choice("d", "D"),
    ]);
    Category {
        name: "Switcher",
        groups: vec![
            group(
                "Program & Preview",
                vec![
                    act("switcher.program", "Set Program", "main_a_row_named_input").with(source()),
                    act("switcher.preview", "Set Preview", "main_b_row_named_input").with(source()),
                    act("switcher.row", "Set Row Source", "{bus}_{row}_row_named_input")
                        .with(bus())
                        .with(pick("row", "Row", &rows))
                        .with(source())
                        .note(
                            "On an M/E, rows A to D feed its layers. On Main, A is Program and B is Preview.",
                        ),
                    act(
                        "switcher.copy_main_to_previz",
                        "Copy Main to Previz",
                        "copy_main_to_previz",
                    ),
                    act(
                        "switcher.copy_previz_to_main",
                        "Copy Previz to Main",
                        "copy_previz_to_main",
                    ),
                    act(
                        "switcher.copy_me_to_previz",
                        "Copy M/E to Previz",
                        "copy_me_to_previz",
                    ),
                    act(
                        "switcher.copy_previz_to_me",
                        "Copy Previz to M/E",
                        "copy_previz_to_me",
                    ),
                ],
            ),
            group(
                "Transitions",
                vec![
                    both("switcher.auto", "Auto", "{bus}{layer}_auto"),
                    both("switcher.take", "Take", "{bus}{layer}_take"),
                    both(
                        "switcher.reversed_auto",
                        "Reversed Auto",
                        "{bus}{layer}_reversed_auto",
                    ),
                    both(
                        "switcher.select_transition",
                        "Select Transition",
                        "{bus}{layer}_select_index",
                    )
                    .with(value("Transition", Kind::Index { max: 99 })),
                    both(
                        "switcher.next_transition",
                        "Next Transition",
                        "{bus}{layer}_select_next",
                    ),
                    both(
                        "switcher.previous_transition",
                        "Previous Transition",
                        "{bus}{layer}_select_prev",
                    ),
                    both("switcher.select_fade", "Select Fade", "{bus}{layer}_select_fade"),
                    both("switcher.reverse", "Reverse", "{bus}{layer}_toggle_reverse")
                        .with(value("Reverse", on_off(true))),
                    both(
                        "switcher.ping_pong",
                        "Ping Pong",
                        "{bus}{layer}_toggle_autoreverse",
                    )
                    .with(value("Ping pong", on_off(true))),
                ],
            ),
            group(
                "Transition Speed",
                vec![
                    both("switcher.slow", "Slow", "{bus}{layer}_slow"),
                    both("switcher.medium", "Medium", "{bus}{layer}_medium"),
                    both("switcher.fast", "Fast", "{bus}{layer}_fast"),
                    both(
                        "switcher.next_speed",
                        "Next Speed",
                        "{bus}{layer}_speed_next_preset",
                    ),
                    both("switcher.duration", "Set Duration", "{bus}{layer}_speed")
                        .with(value("Duration", number(0., 60., 1., 0.1, " s"))),
                ],
            ),
            group(
                "T-Bar",
                vec![
                    both("switcher.tbar", "Set T-Bar", "{bus}{layer}_value")
                        .with(value("Position", number(0., 1., 0.5, 0.05, ""))),
                    both("switcher.tbar_top", "T-Bar to Top", "{bus}{layer}_goto_top"),
                    both(
                        "switcher.tbar_halfway",
                        "T-Bar Halfway",
                        "{bus}{layer}_goto_halfway",
                    ),
                    both(
                        "switcher.tbar_bottom",
                        "T-Bar to Bottom",
                        "{bus}{layer}_goto_bottom",
                    ),
                ],
            ),
            group(
                "Keys",
                vec![
                    act(
                        "switcher.key_source",
                        "Set Key Source",
                        "{bus}{key}_select_named_input",
                    )
                    .with(bus())
                    .with(pick("key", "Key", &keys))
                    .with(source()),
                ],
            ),
        ],
    }
}

fn mes() -> Category {
    let buses = buses();
    let no_previz: Arc<[Choice]> = buses.iter().filter(|c| c.id != "previz").cloned().collect();
    let bus = || pick("bus", "Bus", &buses);
    let slot = |label| value(label, Kind::Index { max: 99 });
    Category {
        name: "M/Es & Memories",
        groups: vec![
            group(
                "Memories",
                vec![
                    act("me.recall_memory", "Recall Memory", "{bus}_load_from_emem")
                        .with(bus())
                        .with(slot("Memory")),
                    act("me.store_memory", "Store Memory", "{bus}_save_to_emem")
                        .with(bus())
                        .with(slot("Memory")),
                    act("me.clear_memory", "Clear Memory", "{bus}_clear_emem")
                        .with(bus())
                        .with(slot("Memory")),
                ],
            ),
            group(
                "Comps & Presets",
                vec![
                    act("me.load_comp", "Load Comp", "{bus}_load_compbin")
                        .with(bus())
                        .with(slot("Comp")),
                    act("me.save_comp", "Save Comp", "{bus}_save_compbin")
                        .with(bus())
                        .with(slot("Comp")),
                    act("me.select_preset", "Select Preset", "{bus}_select_preset")
                        .with(bus())
                        .with(slot("Preset")),
                    act("me.background_mode", "Background Mode", "{bus}_select_bkgd_mode").with(bus()),
                    act("me.effect_mode", "Effect Mode", "{bus}_select_effect_mode").with(bus()),
                    act("me.toggle_zoom", "Animate Zoom", "{bus}_toggle_animate_zoom").with(bus()),
                    act("me.reset", "Reset to Defaults", "{bus}_reset_to_defaults")
                        .with(pick("bus", "Bus", &no_previz)),
                ],
            ),
        ],
    }
}

fn positioning() -> Category {
    let mut list = vec![choice("main_a", "Main · A"), choice("main_b", "Main · B")];
    list.extend(numbered("main_dsk", "Main · DSK", 1..=4));
    for (id, label) in (1..=8)
        .map(|i| (format!("v{i}"), format!("M/E {i}")))
        .chain([("previz".to_string(), "Previz".to_string())])
    {
        for row in ["a", "b", "c", "d"] {
            list.push(choice(
                format!("{id}_{row}"),
                format!("{label} · {}", row.to_uppercase()),
            ));
        }
        list.extend(numbered(&format!("{id}_dsk"), &format!("{label} · DSK"), 1..=4));
    }
    let layers = options(list);
    let layer = || pick("layer", "Layer", &layers);
    let set = |id, label, suffix, kind| act(id, label, suffix).with(layer()).with(value(label, kind));
    let pos = || number(-10., 10., 0., 0.01, "");
    let angle = || number(-360., 360., 0., 1., "°");
    Category {
        name: "Positioning",
        groups: vec![
            group(
                "Position",
                vec![
                    set("pos.x", "Position X", "{layer}_position_x", pos()),
                    set("pos.y", "Position Y", "{layer}_position_y", pos()),
                    set(
                        "pos.scale",
                        "Scale",
                        "{layer}_scale_all",
                        number(0., 10., 1., 0.01, ""),
                    ),
                    set(
                        "pos.scale_x",
                        "Scale X",
                        "{layer}_scale_x",
                        number(0., 10., 1., 0.01, ""),
                    ),
                    set(
                        "pos.scale_y",
                        "Scale Y",
                        "{layer}_scale_y",
                        number(0., 10., 1., 0.01, ""),
                    ),
                    set("pos.rotate_x", "Rotate X", "{layer}_rotation_x", angle()),
                    set("pos.rotate_y", "Rotate Y", "{layer}_rotation_y", angle()),
                    set("pos.rotate_z", "Rotate Z", "{layer}_rotation_z", angle()),
                ],
            ),
            group(
                "Reset",
                vec![
                    act("pos.reset_position", "Reset Position", "{layer}_position_reset").with(layer()),
                    act("pos.reset_scale", "Reset Scale", "{layer}_scale_reset").with(layer()),
                    act("pos.reset_rotation", "Reset Rotation", "{layer}_rotation_reset").with(layer()),
                    act("pos.reset_crop", "Reset Crop", "{layer}_crop_reset").with(layer()),
                    act("pos.reset_all", "Reset All", "{layer}_positioning_and_crop_reset").with(layer()),
                ],
            ),
            group(
                "Switches",
                vec![
                    set(
                        "pos.enable",
                        "Positioning",
                        "{layer}_positioning_enable",
                        on_off(true),
                    ),
                    set("pos.crop_enable", "Crop", "{layer}_crop_enable", on_off(true)),
                    set(
                        "pos.border_enable",
                        "Border",
                        "{layer}_border_enable",
                        on_off(true),
                    ),
                    set(
                        "pos.keep_aspect",
                        "Keep Aspect Ratio",
                        "{layer}_keep_aspectratio",
                        on_off(true),
                    ),
                ],
            ),
        ],
    }
}

fn media() -> Category {
    let mut list = numbered("ddr", "DDR", 1..=4);
    list.extend(numbered("gfx", "GFX", 1..=2));
    list.push(choice("sound", "Sound"));
    let players = options(list);
    let player = || pick("player", "Player", &players);
    let simple = |id, label, suffix| act(id, label, suffix).with(player());
    Category {
        name: "Media Players",
        groups: vec![
            group(
                "Transport",
                vec![
                    simple("media.play", "Play", "{player}_play"),
                    simple("media.stop", "Stop", "{player}_stop"),
                    simple("media.play_toggle", "Play / Pause", "{player}_play_toggle"),
                    simple("media.back", "Previous Clip", "{player}_back"),
                    simple("media.forward", "Next Clip", "{player}_forward"),
                    act(
                        "media.seek",
                        "Go to Time",
                        "{player}_scrub_to_time_from_beginning",
                    )
                    .with(player())
                    .with(value("Time", number(0., 36000., 0., 0.1, " s")))
                    .note("Counted from the clip's in-point."),
                    act(
                        "media.seek_end",
                        "Go to Time Before End",
                        "{player}_scrub_to_time_from_end",
                    )
                    .with(player())
                    .with(value("Time", number(0., 36000., 5., 0.1, " s"))),
                    act("media.speed", "Play Speed", "{player}_playspeed")
                        .with(player())
                        .with(value(
                            "Speed %",
                            Kind::Int {
                                min: 25,
                                max: 400,
                                default: 100,
                            },
                        )),
                ],
            ),
            group(
                "Clips",
                vec![
                    act("media.cue", "Cue Clip", "{player}_move_playhead_to_clip")
                        .with(player())
                        .with(value("Clip", Kind::Index { max: 999 })),
                    act("media.select_clip", "Select Clip", "{player}_select_clip")
                        .with(player())
                        .with(value("Clip", Kind::Index { max: 999 })),
                    act("media.play_file", "Play File", "{player}_play_file")
                        .with(player())
                        .with(entry("path", "File", text("D:\\Media\\Clips\\clip.mov")))
                        .note("A path on the TriCaster."),
                    act(
                        "media.add_file",
                        "Add File to Playlist",
                        "{player}_add_to_playlist",
                    )
                    .with(player())
                    .with(entry("filename", "File", text("D:\\Media\\Clips\\clip.mov")))
                    .with(entry("current", "Current", Kind::Fixed(Value::Bool(true))))
                    .with(entry("select", "Select", Kind::Fixed(Value::Bool(false)))),
                    simple("media.select_all", "Select All Clips", "{player}_selectall_clips"),
                    simple("media.deselect", "Deselect Clips", "{player}_deselect_clips"),
                    simple(
                        "media.remove_selected",
                        "Remove Selected Clips",
                        "{player}_remove_currently_selected_clips",
                    ),
                ],
            ),
            group(
                "Banks",
                vec![
                    act("media.bank", "Select Bank", "{player}_select_preset")
                        .with(player())
                        .with(value("Bank", Kind::Index { max: 40 })),
                    simple("media.next_bank", "Next Bank", "{player}_next_preset"),
                    simple("media.previous_bank", "Previous Bank", "{player}_previous_preset"),
                ],
            ),
            group(
                "Modes",
                vec![
                    simple("media.loop", "Toggle Loop", "{player}_loop_mode_toggle"),
                    simple(
                        "media.autoplay",
                        "Toggle Autoplay",
                        "{player}_autoplay_mode_toggle",
                    ),
                    simple("media.single", "Toggle Single", "{player}_single_mode_toggle"),
                    simple(
                        "media.playlist",
                        "Toggle Playlist Mode",
                        "{player}_playlist_mode_toggle",
                    ),
                ],
            ),
        ],
    }
}

fn audio() -> Category {
    let mut list = numbered("input", "Input", 1..=INPUTS);
    list.extend(numbered("ddr", "DDR", 1..=4));
    list.extend([
        choice("sound", "Sound"),
        choice("effects", "Effects"),
        choice("talkback", "Talkback"),
        choice("master", "Master"),
    ]);
    list.extend(numbered("aux", "Aux", 1..=3));
    list.extend([choice("phones", "Phones"), choice("stream", "Stream")]);
    let channels = options(list);
    let channel = || pick("channel", "Channel", &channels);
    let switch = |id, label, suffix| {
        act(id, label, suffix)
            .with(channel())
            .with(value(label, on_off(true)))
    };
    let memory = || value("Memory", Kind::Index { max: 99 });
    Category {
        name: "Audio",
        groups: vec![
            group(
                "Levels",
                vec![
                    act("audio.volume", "Set Volume", "{channel}_volume")
                        .with(channel())
                        .with(value("Level", number(-100., 12., 0., 0.5, " dB"))),
                    act(
                        "audio.adjust_volume",
                        "Change Volume By",
                        "{channel}_adjust_volume",
                    )
                    .with(channel())
                    .with(value("Change", number(-100., 100., -3., 0.5, " dB"))),
                    act("audio.pan", "Pan", "{channel}_pan_0")
                        .with(channel())
                        .with(value("Pan", number(-1., 1., 0., 0.05, ""))),
                ],
            ),
            group(
                "Switches",
                vec![
                    switch("audio.mute", "Mute", "{channel}_mute"),
                    switch("audio.solo", "Solo", "{channel}_solo"),
                    switch("audio.follow", "Follow Video", "{channel}_follow"),
                    switch("audio.talk", "Talk", "{channel}_talk"),
                    switch("audio.eq", "Equalizer", "{channel}_enable_equalizer"),
                    switch("audio.compressor", "Compressor", "{channel}_enable_compressor"),
                    switch("audio.noisegate", "Noise Gate", "{channel}_enable_noisegate"),
                    switch(
                        "audio.voice_isolation",
                        "Voice Isolation",
                        "{channel}_enable_voiceisolation",
                    ),
                ],
            ),
            group(
                "Mixer",
                vec![
                    act("audio.clear_solo", "Clear Solo", "audiomixer_solo")
                        .with(value("", Kind::Fixed(Value::Text(String::new())))),
                    act(
                        "audio.recall_memory",
                        "Recall Mixer Memory",
                        "audiomixer_load_from_emem",
                    )
                    .with(memory()),
                    act(
                        "audio.store_memory",
                        "Store Mixer Memory",
                        "audiomixer_save_to_emem",
                    )
                    .with(memory()),
                    act(
                        "audio.default_memory",
                        "Restore Default Memory",
                        "audiomixer_restore_default_emem",
                    )
                    .with(memory()),
                ],
            ),
        ],
    }
}

fn record_stream() -> Category {
    let set = |id, label, name| {
        act(id, label, name).with(value(
            "State",
            Kind::Choice {
                options: options(vec![choice("", "Toggle"), choice("1", "On"), choice("0", "Off")]),
                int: true,
            },
        ))
    };
    Category {
        name: "Record & Stream",
        groups: vec![
            group(
                "Record",
                vec![
                    act("record.start", "Start Recording", "record_start"),
                    act("record.stop", "Stop Recording", "record_stop"),
                    set("record.toggle", "Record", "record_toggle"),
                    act("record.chop", "Chop", "record_chop")
                        .note("Starts recording if stopped, or splits the recording into a new file."),
                    act("record.filename", "Set File Name", "record_filename")
                        .with(value("Name", text("Show"))),
                ],
            ),
            group(
                "Replay",
                vec![
                    act("replay.speed", "Replay Speed", "replay_clip_speed").with(value(
                        "Speed %",
                        Kind::Int {
                            min: 25,
                            max: 400,
                            default: 50,
                        },
                    )),
                    act("replay.duration", "Replay Duration", "replay_clip_duration")
                        .with(value("Duration", number(0., 600., 8., 0.5, " s"))),
                ],
            ),
            group("Stream", vec![set("stream.toggle", "Stream", "streaming_toggle")]),
        ],
    }
}

fn ptz() -> Category {
    let cameras = options(numbered("ptz_input", "Input", 1..=INPUTS));
    let camera = || pick("camera", "Camera", &cameras);
    let set = |id, label, suffix, kind| act(id, label, suffix).with(camera()).with(value(label, kind));
    let unit = || number(-1., 1., 0., 0.05, "");
    Category {
        name: "PTZ",
        groups: vec![
            group(
                "Presets",
                vec![
                    set(
                        "ptz.preset",
                        "Recall Preset",
                        "{camera}_select_preset",
                        Kind::Index { max: 99 },
                    ),
                    set(
                        "ptz.save_preset",
                        "Save Preset",
                        "{camera}_save_preset",
                        Kind::Index { max: 99 },
                    ),
                    set(
                        "ptz.preset_speed",
                        "Preset Speed",
                        "{camera}_set_preset_speed",
                        Kind::Int {
                            min: 0,
                            max: 100,
                            default: 50,
                        },
                    ),
                ],
            ),
            group(
                "Move",
                vec![
                    set("ptz.pan", "Pan", "{camera}_set_pan_value", unit()),
                    set("ptz.tilt", "Tilt", "{camera}_set_tilt_value", unit()),
                    set("ptz.zoom", "Zoom", "{camera}_set_zoom_value", unit()),
                    set(
                        "ptz.speed",
                        "Speed",
                        "{camera}_set_speed_value",
                        number(0., 1., 0.5, 0.05, ""),
                    ),
                    act("ptz.reset_speeds", "Reset Speeds", "{camera}_reset_speeds").with(camera()),
                ],
            ),
            group(
                "Lens",
                vec![
                    set(
                        "ptz.auto_focus",
                        "Auto Focus",
                        "{camera}_set_auto_focus",
                        on_off(true),
                    ),
                    set(
                        "ptz.focus",
                        "Focus",
                        "{camera}_set_focus_value",
                        number(0., 1., 0.5, 0.05, ""),
                    ),
                    set(
                        "ptz.auto_iris",
                        "Auto Iris",
                        "{camera}_set_auto_iris",
                        on_off(true),
                    ),
                    set(
                        "ptz.iris",
                        "Iris",
                        "{camera}_set_iris_value",
                        number(0., 1., 0.5, 0.05, ""),
                    ),
                ],
            ),
            group(
                "Connection",
                vec![
                    act("ptz.connect", "Connect", "{camera}_connect").with(camera()),
                    act("ptz.disconnect", "Disconnect", "{camera}_disconnect").with(camera()),
                ],
            ),
        ],
    }
}

fn outputs() -> Category {
    let mut list = vec![
        choice("program", "Program"),
        choice("preview", "Preview"),
        choice("program_clean", "Program (clean)"),
    ];
    list.extend(sources());
    let feeds = options(list);
    let mixes = options(numbered("mix", "Mix", 1..=8));
    let outs = options(numbered("out", "Output", 1..=8));
    let feed = || {
        value(
            "Source",
            Kind::Choice {
                options: feeds.clone(),
                int: false,
            },
        )
    };
    Category {
        name: "Outputs",
        groups: vec![group(
            "Routing",
            vec![
                act("output.mix_source", "Set Mix Source", "{mix}_output_source")
                    .with(pick("mix", "Mix", &mixes))
                    .with(feed()),
                act(
                    "output.crosspoint",
                    "Set Output Crosspoint",
                    "{out}_crosspoint_source",
                )
                .with(pick("out", "Output", &outs))
                .with(feed()),
            ],
        )],
    }
}

fn livestory() -> Category {
    Category {
        name: "LiveStory",
        groups: vec![group(
            "Script",
            vec![
                act("livestory.play", "Play", "livestory_play"),
                act("livestory.stop", "Stop", "livestory_stop"),
                act("livestory.next", "Next Segment", "livestory_next_segment"),
                act("livestory.previous", "Previous Segment", "livestory_prev_segment"),
                act("livestory.goto", "Go to Segment", "livestory_goto_segment")
                    .with(value("Segment", Kind::Index { max: 999 })),
                act("livestory.load", "Load Script", "livestory_load_script")
                    .with(value("Script", text("Show script"))),
                act("livestory.reload", "Reload Script", "livestory_reload_script"),
                act("livestory.unload", "Unload Script", "livestory_unload_script"),
                act(
                    "livestory.stop_dsk_timers",
                    "Stop All DSK Timers",
                    "livestory_stop_all_dsk_timers",
                ),
            ],
        )],
    }
}

fn system() -> Category {
    let tabs = options(
        [
            ("ddr1", "DDR 1"),
            ("ddr2", "DDR 2"),
            ("ddr3", "DDR 3"),
            ("ddr4", "DDR 4"),
            ("gfx1", "GFX 1"),
            ("gfx2", "GFX 2"),
            ("sound", "Sound"),
            ("ptz", "PTZ"),
            ("buffers", "Buffers"),
            ("livestory", "LiveStory"),
            ("v1", "M/E 1"),
            ("v2", "M/E 2"),
            ("v3", "M/E 3"),
            ("v4", "M/E 4"),
            ("v5", "M/E 5"),
            ("v6", "M/E 6"),
            ("v7", "M/E 7"),
            ("v8", "M/E 8"),
            ("previz", "Previz"),
            ("out1", "Output 1"),
            ("out2", "Output 2"),
        ]
        .map(|(id, label)| choice(id, label))
        .to_vec(),
    );
    Category {
        name: "TriCaster",
        groups: vec![
            group(
                "TriCaster Macros",
                vec![
                    act("tc.play_macro", "Play Macro", "play_macro_byname")
                        .with(value("Name", text("Macro name")))
                        .note("Plays a macro saved on the TriCaster, by its name there."),
                    act("tc.stop_macro", "Stop Macro", "stop_macro_byname")
                        .with(value("Name", text("Macro name"))),
                    act("tc.stop_all_macros", "Stop All Macros", "stop_all_macros"),
                    act(
                        "tc.continue_macro",
                        "Continue Paused Macro",
                        "continue_pausedmacro",
                    ),
                ],
            ),
            group(
                "DataLink",
                vec![
                    act("tc.datalink", "Set DataLink Value", "datalink_set")
                        .with(entry("key", "Key", text("%Score Home%")))
                        .with(entry("value", "Value", text("0"))),
                    act("tc.global_var", "Set Variable", "set_global_var")
                        .with(value("Assignment", text("DdrNumber=3"))),
                ],
            ),
            group(
                "Interface",
                vec![
                    act("tc.show_tab", "Show Tab", "show_{tab}_tab").with(pick("tab", "Tab", &tabs)),
                    act("tc.show_mixer", "Show Audio Mixer", "show_audiomixer"),
                    act("tc.toggle_me_pane", "Toggle M/E Pane", "me_pane_toggle"),
                ],
            ),
            group(
                "Media",
                vec![
                    act("tc.rescan_media", "Rescan Media", "request_filebrowser_update"),
                    act("tc.refresh_ndi", "Refresh NDI Sources", "refresh_ndi_sources"),
                ],
            ),
            group(
                "Any Shortcut",
                vec![
                    act("tc.custom", "Custom Shortcut", "{name}")
                        .with(Param {
                            key: "name",
                            label: "Shortcut",
                            kind: text("main_auto"),
                            role: Role::Name,
                        })
                        .with(value(
                            "Value",
                            Kind::Text {
                                placeholder: "Leave empty for none",
                                optional: true,
                            },
                        ))
                        .note("Any shortcut the TriCaster knows, by name. See its shortcuts_cfg.xml."),
                ],
            ),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tricaster::shortcut::tests::{accepts, config};

    /// Every combination of an action's name parts.
    fn names(action: &Action) -> Vec<BTreeMap<String, String>> {
        let mut all = vec![action.default_args()];
        for p in action.params.iter().filter(|p| p.role == Role::Name) {
            let Kind::Choice { options, .. } = &p.kind else {
                continue;
            };
            all = all
                .into_iter()
                .flat_map(|args| {
                    options.iter().map(move |c| {
                        let mut args = args.clone();
                        args.insert(p.key.into(), c.id.clone());
                        args
                    })
                })
                .collect();
        }
        all
    }

    #[test]
    fn every_action_is_in_the_config() {
        let config = config();
        let mut wrong = vec![];
        let mut count = 0;
        for action in Catalog::get().actions().filter(|a| a.id != "tc.custom") {
            for args in names(action) {
                count += 1;
                let wire = action.wire(&args);
                let ok = config.get(&wire.name).is_some_and(|specs| {
                    specs.iter().any(|spec| {
                        // Triggers such as `main_auto` take a bool that only lights a button.
                        let value_ok = accepts(&spec.value, wire.value.as_ref())
                            || (wire.value.is_none() && spec.value == "bool")
                            || (wire.value.is_none() && spec.value == "int")
                            || spec.value == "dynamic";
                        value_ok
                            && wire
                                .entries
                                .iter()
                                .all(|(k, v)| spec.entries.get(k).is_some_and(|t| accepts(t, Some(v))))
                    })
                });
                if !ok {
                    wrong.push(format!("{}: {wire:?}", action.id));
                }
            }
        }
        assert!(count > 1000, "only {count} shortcuts checked");
        assert!(
            wrong.is_empty(),
            "not in shortcuts_cfg.xml:\n{}",
            wrong.join("\n")
        );
    }

    #[test]
    fn ids_are_unique() {
        let ids: std::collections::HashSet<_> = Catalog::get().actions().map(|a| a.id).collect();
        assert_eq!(ids.len(), Catalog::get().actions().count());
    }

    #[test]
    fn wire_fills_in_the_name_and_value() {
        let c = Catalog::get();
        let auto = c.action("switcher.auto").unwrap();
        let args = BTreeMap::from([("bus".into(), "v2".into()), ("layer".into(), "_dsk1".into())]);
        assert_eq!(auto.wire(&args).query(), "name=v2_dsk1_auto");
        assert_eq!(auto.summary(&args), "Auto · M/E 2 · DSK 1");

        let bank = c.action("media.bank").unwrap();
        let args = BTreeMap::from([("player".into(), "ddr3".into()), ("value".into(), "4".into())]);
        assert_eq!(bank.wire(&args).query(), "name=ddr3_select_preset&value=3");
        assert_eq!(bank.summary(&args), "Select Bank · DDR 3 · Bank 4");

        let volume = c.action("audio.volume").unwrap();
        let args = BTreeMap::from([
            ("channel".into(), "master".into()),
            ("value".into(), "-200".into()),
        ]);
        assert_eq!(volume.wire(&args).query(), "name=master_volume&value=-100");

        let record = c.action("record.toggle").unwrap();
        assert_eq!(record.wire(&record.default_args()).query(), "name=record_toggle");

        let custom = c.action("tc.custom").unwrap();
        let args = BTreeMap::from([("name".into(), " ddr1_play ".into()), ("value".into(), "".into())]);
        assert_eq!(custom.wire(&args).query(), "name=ddr1_play");
    }

    #[test]
    fn numbers_print_short() {
        assert_eq!(fmt_number(1.5), "1.5");
        assert_eq!(fmt_number(-6.), "-6");
        assert_eq!(fmt_number(0.1 + 0.2), "0.3");
        assert_eq!(fmt_number(-0.0001), "0");
    }
}
