//! Video sources the TriCaster can show a picture of (`/v1/image`,
//! `/v1/video_notifications`). Virtual inputs and M/Es aren't available this way.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Outputs,
    Inputs,
    Ddrs,
    Buffers,
}

impl Group {
    pub const ALL: [Self; 4] = [Self::Outputs, Self::Inputs, Self::Ddrs, Self::Buffers];

    pub fn label(self) -> &'static str {
        match self {
            Self::Outputs => "Outputs",
            Self::Inputs => "Inputs",
            Self::Ddrs => "DDRs",
            Self::Buffers => "Buffers",
        }
    }

    /// Source ids with their default names.
    pub fn sources(self) -> Vec<(String, String)> {
        let numbered = |id: &str, label: &str, n: u32| {
            (1..=n)
                .map(|i| (format!("{id}{i}"), format!("{label} {i}")))
                .collect::<Vec<_>>()
        };
        match self {
            Self::Outputs => {
                let mut v = vec![("preview".to_string(), "Preview".to_string())];
                v.extend(numbered("output", "Output", 8));
                v
            }
            Self::Inputs => numbered("input", "Input", 32),
            Self::Ddrs => numbered("ddr", "DDR", 4),
            Self::Buffers => numbered("bfr", "Buffer", 15),
        }
    }
}

pub fn default_name(id: &str) -> String {
    Group::ALL
        .into_iter()
        .flat_map(Group::sources)
        .find(|(i, _)| i == id)
        .map_or_else(|| id.to_string(), |(_, name)| name)
}

/// Whether `source` is listed in a tally state such as "INPUT13|INPUT25".
pub fn in_tally(tally: Option<&str>, source: &str) -> bool {
    tally.is_some_and(|t| t.split('|').any(|s| s.trim().eq_ignore_ascii_case(source)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tally_matches_whole_names() {
        assert!(in_tally(Some("INPUT13| INPUT25"), "input25"));
        assert!(!in_tally(Some("INPUT13"), "input1"));
        assert!(!in_tally(None, "input1"));
    }
}
