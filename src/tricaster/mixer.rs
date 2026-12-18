//! Audio mixer channels and their names.

use std::{fmt, sync::Arc};

use serde::{Deserialize, Serialize};

use super::xml;

/// Name of a mixer channel as used in shortcut names: "input1", "ddr1", "master".
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Channel(Arc<str>);

const MEDIA: [(&str, &str); 7] = [
    ("ddr1", "DDR 1"),
    ("ddr2", "DDR 2"),
    ("ddr3", "DDR 3"),
    ("ddr4", "DDR 4"),
    ("sound", "Sound"),
    ("effects", "Effects"),
    ("talkback", "Talkback"),
];
/// Screen order: Master first.
const OUTPUTS: [(&str, &str); 5] = [
    ("master", "Master"),
    ("aux1", "Aux 1"),
    ("aux2", "Aux 2"),
    ("aux3", "Aux 3"),
    ("phones", "Phones"),
];
/// Inputs on a TriCaster 2 Elite.
const FALLBACK_INPUTS: u32 = 32;

impl Channel {
    pub fn new(name: &str) -> Self {
        Self(name.to_ascii_lowercase().into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn input_number(&self) -> Option<u32> {
        self.0.strip_prefix("input")?.parse().ok()
    }

    /// Mixer order: inputs by number, then media, then outputs.
    pub fn order(&self) -> u32 {
        let at = |list: &[(&str, &str)]| list.iter().position(|(ch, _)| *ch == &*self.0);
        match (self.input_number(), at(&MEDIA), at(&OUTPUTS)) {
            (Some(n), ..) => n,
            (_, Some(i), _) => 1000 + i as u32,
            (.., Some(i)) => 2000 + i as u32,
            _ => 3000,
        }
    }

    pub fn default_label(&self) -> String {
        if let Some(n) = self.input_number() {
            return format!("In {n}");
        }
        MEDIA
            .iter()
            .chain(&OUTPUTS)
            .find(|(ch, _)| *ch == &*self.0)
            .map_or_else(|| self.0.to_string(), |(_, label)| label.to_string())
    }
}

impl fmt::Display for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Strip {
    pub channel: Channel,
    /// Name shown on the TriCaster's own mixer ("PxP 18").
    pub label: String,
}

impl Strip {
    fn new(name: &str, label: Option<&str>) -> Self {
        let channel = Channel::new(name);
        let label = label.map_or_else(|| channel.default_label(), str::to_string);
        Self { channel, label }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MixerLayout {
    pub inputs: Vec<Strip>,
    /// Non-camera input rows: DDRs, Sound, Effects, Talkback.
    pub media: Vec<Strip>,
    pub outputs: Vec<Strip>,
    /// Meter row number to channel, for input and output rows.
    pub rows: MeterRows,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeterRows {
    pub inputs: Vec<Option<Channel>>,
    pub outputs: Vec<Option<Channel>>,
}

/// Used until the TriCaster's own list has been read.
impl Default for MixerLayout {
    fn default() -> Self {
        let fixed = |list: &[(&str, &str)]| list.iter().map(|(ch, _)| Strip::new(ch, None)).collect();
        Self {
            inputs: (1..=FALLBACK_INPUTS)
                .map(|n| Strip::new(&format!("input{n}"), None))
                .collect(),
            media: fixed(&MEDIA),
            outputs: fixed(&OUTPUTS),
            rows: MeterRows::default(),
        }
    }
}

impl MixerLayout {
    /// Parses the `audiomixer` dictionary, the list LivePanel builds its mixer from.
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        let doc = xml::parse(text)?;
        let rows = |section: &str, tag: &'static str| {
            let mut rows: Vec<(usize, Strip)> = xml::find(doc.root(), section)
                .into_iter()
                .flat_map(|s| xml::all(s, tag))
                .filter_map(|n| {
                    let name = xml::text(n, "name")?;
                    let strip = Strip::new(name, xml::text(n, "display_name"));
                    Some((xml::index(n, "index"), strip))
                })
                .collect();
            rows.sort_by_key(|(i, _)| *i);
            rows
        };
        let (ins, outs) = (rows("inputs", "input"), rows("outputs", "output"));
        anyhow::ensure!(
            !ins.is_empty() || !outs.is_empty(),
            "audiomixer lists no channels"
        );

        let meter = |rows: &[(usize, Strip)]| {
            // Meter records number rows with 7 bits.
            let mut out = vec![None; 128];
            for (i, s) in rows.iter().filter(|(i, _)| *i < 128) {
                out[*i] = Some(s.channel.clone());
            }
            out
        };
        let meter_rows = MeterRows {
            inputs: meter(&ins),
            outputs: meter(&outs),
        };
        let strips = |rows: Vec<(usize, Strip)>| rows.into_iter().map(|(_, s)| s);
        let (inputs, mut media): (Vec<_>, Vec<_>) =
            strips(ins).partition(|s| s.channel.input_number().is_some());
        let mut outputs: Vec<_> = strips(outs).collect();
        media.sort_by_key(|s| s.channel.order());
        outputs.sort_by_key(|s| s.channel.order());
        Ok(Self {
            inputs,
            media,
            outputs,
            rows: meter_rows,
        })
    }

    pub fn label(&self, channel: &Channel) -> String {
        self.inputs
            .iter()
            .chain(&self.media)
            .chain(&self.outputs)
            .find(|s| s.channel == *channel)
            .map_or_else(|| channel.default_label(), |s| s.label.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_inputs_media_and_outputs() {
        let l = MixerLayout::parse(
            r#"<audiomixer><inputs>
                <input index="2" name="SOUND" display_name=""/>
                <input index="1" name="INPUT2" display_name="PxP"/>
                <input index="0" name="INPUT1" display_name=" "/>
                <input index="3" name="DDR1" display_name="Clips"/>
              </inputs><outputs>
                <output index="1" name="AUX1"/><output index="0" name="MASTER" display_name="PGM"/>
              </outputs></audiomixer>"#,
        )
        .unwrap();
        let labels = |v: &[Strip]| v.iter().map(|s| s.label.clone()).collect::<Vec<_>>();
        assert_eq!(labels(&l.inputs), ["In 1", "PxP"]);
        assert_eq!(labels(&l.media), ["Clips", "Sound"]);
        assert_eq!(labels(&l.outputs), ["PGM", "Aux 1"]);
        assert_eq!(l.rows.inputs[2], Some(Channel::new("sound")));
        assert_eq!(l.rows.outputs[1], Some(Channel::new("aux1")));
    }

    #[test]
    fn rejects_an_empty_list() {
        assert!(MixerLayout::parse("<audiomixer/>").is_err());
    }
}
