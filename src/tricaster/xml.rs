use roxmltree::{Document, Node};

/// First element named `tag` anywhere below `node`.
pub fn find<'a, 'i>(node: Node<'a, 'i>, tag: &str) -> Option<Node<'a, 'i>> {
    node.descendants().find(|n| n.has_tag_name(tag))
}

pub fn all<'a, 'i: 'a>(node: Node<'a, 'i>, tag: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    node.descendants().filter(move |n| n.has_tag_name(tag))
}

pub fn number(node: Node, attr: &str) -> Option<f64> {
    node.attribute(attr)?
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
}

pub fn index(node: Node, attr: &str) -> usize {
    number(node, attr).map_or(0, |n| n.max(0.) as usize)
}

/// A non-blank attribute, trimmed.
pub fn text<'a>(node: Node<'a, '_>, attr: &str) -> Option<&'a str> {
    node.attribute(attr).map(str::trim).filter(|s| !s.is_empty())
}

pub fn parse(xml: &str) -> anyhow::Result<Document<'_>> {
    Ok(Document::parse(xml.trim_start_matches('\u{feff}').trim())?)
}

pub fn escape(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '<' | '>' | '&' | '"' | '\'' => format!("&#{};", c as u32),
            c => c.to_string(),
        })
        .collect()
}
