//! The TriCaster's media library (`filebrowser` dictionary).

use super::{player::base_name, xml};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Clip,
    Audio,
    Still,
}

impl Kind {
    pub const ALL: [Self; 3] = [Self::Clip, Self::Audio, Self::Still];

    pub fn label(self) -> &'static str {
        match self {
            Self::Clip => "Video",
            Self::Audio => "Audio",
            Self::Still => "Stills",
        }
    }

    fn section(self) -> &'static str {
        match self {
            Self::Clip => "clips",
            Self::Audio => "audio",
            Self::Still => "stills",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub path: String,
    pub name: String,
    /// Containing folder, for display and search.
    pub folder: String,
    pub kind: Kind,
}

impl File {
    /// `query` must be lowercase.
    pub fn matches(&self, query: &str) -> bool {
        self.name.to_lowercase().contains(query) || self.folder.to_lowercase().contains(query)
    }
}

pub fn parse(text: &str) -> anyhow::Result<Vec<File>> {
    let doc = xml::parse(text)?;
    let mut files = vec![];
    for kind in Kind::ALL {
        let Some(section) = xml::find(doc.root(), kind.section()) else {
            continue;
        };
        files.extend(xml::all(section, "file").filter_map(|f| {
            let path = xml::text(f, "path")?;
            Some(File {
                path: path.to_string(),
                name: xml::text(f, "name").map_or_else(|| base_name(path), str::to_string),
                folder: path.rsplit(['\\', '/']).nth(1).unwrap_or_default().to_string(),
                kind,
            })
        }));
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_section() {
        let files = parse(
            r#"<filebrowser><stills><file path="D:\Stills\Logo.png"/></stills>
               <clips><file path="D:\Clips\Show\Open.mov" name="Opening"/><file path=""/></clips></filebrowser>"#,
        )
        .unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(
            (files[0].name.as_str(), files[0].folder.as_str()),
            ("Opening", "Show")
        );
        assert_eq!((files[1].name.as_str(), files[1].kind), ("Logo", Kind::Still));
        assert!(files[0].matches("show"));
    }
}
