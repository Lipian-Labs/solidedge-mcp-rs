// SPDX-License-Identifier: MIT OR Apache-2.0
//! A small, tolerant element tree built from the `html5gum` token stream.
//!
//! `html5gum` is a WHATWG tokenizer, not a tree builder, so this module does the little tree
//! construction the help pages need: it drops comments, doctypes and the contents of `script`,
//! `style` and similar raw-text elements, knows the void elements, closes `p`, `li`, `dt`, `dd`,
//! `tr`, `td` and `th` implicitly, ignores end tags that match nothing, and caps the nesting depth
//! so that hostile input cannot make any later walk expensive. Every walk over the tree is
//! iterative, so deep input never overflows the stack.

use std::collections::HashMap;

use html5gum::{DefaultEmitter, Token, Tokenizer};

/// Index of a node in [`Document::nodes`].
pub(crate) type NodeId = usize;

/// The root node: a synthetic element that holds the whole document.
pub(crate) const ROOT: NodeId = 0;

/// Open elements deeper than this are still attached to the tree but get no children of their
/// own; their content goes to the deepest element still open.
const MAX_DEPTH: usize = 512;

/// One element: its lower-case name and its attributes (names lower-case, values decoded).
#[derive(Debug)]
pub(crate) struct Element {
    pub(crate) name: String,
    attrs: Vec<(String, String)>,
}

impl Element {
    /// The value of attribute `name` (lower case), if present.
    pub(crate) fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
    }

    /// The `class` attribute as written, or the empty string.
    pub(crate) fn class(&self) -> &str {
        self.attr("class").unwrap_or("")
    }

    /// Whether the whitespace-separated `class` list contains `class`.
    pub(crate) fn has_class(&self, class: &str) -> bool {
        self.class().split_ascii_whitespace().any(|c| c == class)
    }
}

/// What a node holds.
#[derive(Debug)]
pub(crate) enum NodeData {
    Element(Element),
    Text(String),
}

/// One node with its links to parent and children.
#[derive(Debug)]
pub(crate) struct Node {
    pub(crate) data: NodeData,
    pub(crate) parent: Option<NodeId>,
    pub(crate) children: Vec<NodeId>,
}

/// A parsed document. Node [`ROOT`] is a synthetic `#root` element.
#[derive(Debug)]
pub(crate) struct Document {
    nodes: Vec<Node>,
    ids: HashMap<String, NodeId>,
    /// Whether the nesting cap was hit while building.
    pub(crate) too_deep: bool,
}

/// Elements that never have content or an end tag.
fn is_void(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

/// Elements whose content is not part of the readable text and is dropped while building.
fn is_dropped(name: &str) -> bool {
    matches!(name, "script" | "style" | "noscript" | "template" | "iframe" | "object" | "xmp")
}

/// Elements whose start closes an open `p`.
fn closes_p(name: &str) -> bool {
    matches!(
        name,
        "p" | "div"
            | "table"
            | "ul"
            | "ol"
            | "dl"
            | "pre"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "blockquote"
            | "hr"
            | "section"
            | "article"
            | "header"
            | "footer"
            | "nav"
    )
}

/// Elements an implicit close never looks past.
fn is_scope_boundary(name: &str) -> bool {
    matches!(name, "#root" | "html" | "body" | "table" | "td" | "th" | "caption")
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

impl Document {
    /// Parse `html`. Never fails: whatever the tokenizer recovers from ends up in the tree.
    pub(crate) fn parse(html: &str) -> Self {
        let mut emitter = DefaultEmitter::default();
        emitter.naively_switch_states(true);
        let mut builder = Builder::new();
        for token in Tokenizer::new_with_emitter(html, emitter) {
            // Reading from a `&str` cannot fail (the error type is `Infallible`).
            let Ok(token) = token;
            match token {
                Token::StartTag(tag) => {
                    let name = lossy(&tag.name);
                    let attrs = tag
                        .attributes
                        .iter()
                        .map(|(key, value)| (lossy(key), lossy(&value.value)))
                        .collect();
                    builder.start(name, attrs, tag.self_closing);
                }
                Token::EndTag(tag) => builder.end(&lossy(&tag.name)),
                Token::String(text) => builder.text(&String::from_utf8_lossy(&text.value)),
                Token::Comment(_)
                | Token::Doctype(_)
                | Token::ProcessingInstruction(_)
                | Token::Error(_) => {}
            }
        }
        builder.finish()
    }

    pub(crate) fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(id)
    }

    pub(crate) fn element(&self, id: NodeId) -> Option<&Element> {
        match self.node(id).map(|node| &node.data) {
            Some(NodeData::Element(element)) => Some(element),
            _ => None,
        }
    }

    pub(crate) fn children(&self, id: NodeId) -> &[NodeId] {
        self.node(id).map_or(&[], |node| node.children.as_slice())
    }

    pub(crate) fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).and_then(|node| node.parent)
    }

    /// The first element whose `id` attribute is `id`.
    pub(crate) fn by_id(&self, id: &str) -> Option<NodeId> {
        self.ids.get(id).copied()
    }

    /// Every node below `id` (not `id` itself) in document order.
    pub(crate) fn descendants(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = self.children(id).iter().rev().copied().collect();
        while let Some(next) = stack.pop() {
            out.push(next);
            stack.extend(self.children(next).iter().rev().copied());
        }
        out
    }

    /// Every element below `id` named `name`, in document order.
    pub(crate) fn find_all(&self, id: NodeId, name: &str) -> Vec<NodeId> {
        self.descendants(id)
            .into_iter()
            .filter(|&n| self.element(n).is_some_and(|e| e.name == name))
            .collect()
    }

    /// The first element below `id` matching `pred`, in document order.
    pub(crate) fn find_first(&self, id: NodeId, pred: impl Fn(&Element) -> bool) -> Option<NodeId> {
        let mut stack: Vec<NodeId> = self.children(id).iter().rev().copied().collect();
        while let Some(next) = stack.pop() {
            if self.element(next).is_some_and(&pred) {
                return Some(next);
            }
            stack.extend(self.children(next).iter().rev().copied());
        }
        None
    }

    /// The element children of `id` named `name`.
    pub(crate) fn child_elements(&self, id: NodeId, name: &str) -> Vec<NodeId> {
        self.children(id)
            .iter()
            .copied()
            .filter(|&n| self.element(n).is_some_and(|e| e.name == name))
            .collect()
    }
}

struct Builder {
    nodes: Vec<Node>,
    /// Open elements; the root is always at the bottom.
    open: Vec<NodeId>,
    /// While inside a dropped element: its name, so its end tag can be recognised.
    dropping: Option<String>,
    too_deep: bool,
}

impl Builder {
    fn new() -> Self {
        let root = Node {
            data: NodeData::Element(Element { name: "#root".to_owned(), attrs: Vec::new() }),
            parent: None,
            children: Vec::new(),
        };
        Self { nodes: vec![root], open: vec![ROOT], dropping: None, too_deep: false }
    }

    fn current(&self) -> NodeId {
        self.open.last().copied().unwrap_or(ROOT)
    }

    fn name_of(&self, id: NodeId) -> &str {
        match self.nodes.get(id).map(|n| &n.data) {
            Some(NodeData::Element(e)) => e.name.as_str(),
            _ => "",
        }
    }

    fn append(&mut self, data: NodeData) -> NodeId {
        let parent = self.current();
        let id = self.nodes.len();
        self.nodes.push(Node { data, parent: Some(parent), children: Vec::new() });
        if let Some(node) = self.nodes.get_mut(parent) {
            node.children.push(id);
        }
        id
    }

    /// Close the nearest open element named in `targets`, looking no further down than an
    /// element named in `stops` or a scope boundary.
    fn close_nearest(&mut self, targets: &[&str], stops: &[&str]) {
        let mut found = None;
        for (pos, &id) in self.open.iter().enumerate().rev() {
            let name = self.name_of(id);
            if targets.contains(&name) {
                found = Some(pos);
                break;
            }
            if stops.contains(&name) || is_scope_boundary(name) {
                break;
            }
        }
        if let Some(pos) = found {
            self.open.truncate(pos.max(1));
        }
    }

    fn start(&mut self, name: String, attrs: Vec<(String, String)>, self_closing: bool) {
        if self.dropping.is_some() {
            return;
        }
        if is_dropped(&name) {
            if !self_closing {
                self.dropping = Some(name);
            }
            return;
        }
        if closes_p(&name) {
            self.close_nearest(&["p"], &[]);
        }
        match name.as_str() {
            "li" => self.close_nearest(&["li"], &["ul", "ol"]),
            "dt" | "dd" => self.close_nearest(&["dt", "dd"], &["dl"]),
            "tr" => {
                // A new row closes the open cell and row of the same table.
                self.close_nearest(&["td", "th"], &["tr"]);
                self.close_nearest(&["tr"], &["thead", "tbody", "tfoot"]);
            }
            "td" | "th" => self.close_nearest(&["td", "th"], &["tr"]),
            _ => {}
        }
        let void = is_void(&name) || self_closing;
        let id = self.append(NodeData::Element(Element { name, attrs }));
        if void {
            return;
        }
        if self.open.len() >= MAX_DEPTH {
            self.too_deep = true;
            return;
        }
        self.open.push(id);
    }

    fn end(&mut self, name: &str) {
        if let Some(dropping) = &self.dropping {
            if dropping == name {
                self.dropping = None;
            }
            return;
        }
        if is_void(name) {
            return;
        }
        let found = self.open.iter().rposition(|&id| self.name_of(id) == name);
        if let Some(pos) = found {
            // Position 0 is the root, which no end tag closes.
            if pos > 0 {
                self.open.truncate(pos);
            }
        }
    }

    fn text(&mut self, text: &str) {
        if self.dropping.is_some() || text.is_empty() {
            return;
        }
        let parent = self.current();
        let last_text =
            self.nodes.get(parent).and_then(|p| p.children.last().copied()).filter(|&last| {
                matches!(self.nodes.get(last).map(|n| &n.data), Some(NodeData::Text(_)))
            });
        if let Some(last) = last_text
            && let Some(Node { data: NodeData::Text(existing), .. }) = self.nodes.get_mut(last)
        {
            existing.push_str(text);
            return;
        }
        self.append(NodeData::Text(text.to_owned()));
    }

    fn finish(self) -> Document {
        let mut ids = HashMap::new();
        for (index, node) in self.nodes.iter().enumerate() {
            if let NodeData::Element(element) = &node.data
                && let Some(id) = element.attr("id")
            {
                ids.entry(id.to_owned()).or_insert(index);
            }
        }
        Document { nodes: self.nodes, ids, too_deep: self.too_deep }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(doc: &Document, id: NodeId) -> Vec<String> {
        doc.children(id)
            .iter()
            .map(|&c| match &doc.node(c).unwrap().data {
                NodeData::Element(e) => e.name.clone(),
                NodeData::Text(t) => format!("'{t}'"),
            })
            .collect()
    }

    #[test]
    fn implicit_closes_and_stray_end_tags() {
        let doc = Document::parse("<ul><li>a<li>b</ul></p><dl><dt>x<dd>y</dl>");
        let ul = doc.find_all(ROOT, "ul")[0];
        assert_eq!(names(&doc, ul), ["li", "li"]);
        let dl = doc.find_all(ROOT, "dl")[0];
        assert_eq!(names(&doc, dl), ["dt", "dd"]);
    }

    #[test]
    fn comments_and_scripts_are_dropped() {
        let doc = Document::parse("<p>a<!-- %%x%% -->b<script>var s = '<p>';</script>c</p>");
        let p = doc.find_all(ROOT, "p")[0];
        assert_eq!(names(&doc, p), ["'abc'"]);
    }

    #[test]
    fn depth_is_capped() {
        let html = "<div>".repeat(2000);
        let doc = Document::parse(&html);
        assert!(doc.too_deep);
    }
}
