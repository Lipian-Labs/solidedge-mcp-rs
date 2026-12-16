// SPDX-License-Identifier: MIT OR Apache-2.0
//! Parsing one help page into a [`HelpPage`].

use super::MAX_PAGE_BYTES;
use super::dom::{Document, Element, NodeId, ROOT};
use super::name::{PageKind, PageName, classify_file_name};
use super::text::{
    Block, code_text, decode, inline, language_label, prose, render_blocks, resolve_href,
};

/// The programming language of a code block, from the label the page gives it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Language {
    /// Classic Visual Basic (labels `VB`, `Visual Basic`).
    VisualBasic,
    /// Visual Basic .NET (label `VB.NET`).
    VisualBasicNet,
    /// C# (labels `CS`, `C#`).
    CSharp,
    /// C++ (labels `CPP`, `C++`).
    Cpp,
    /// Any other label, as written.
    Other(String),
    /// The page gave no label.
    Unspecified,
}

impl Language {
    /// Map a page label (a tab class suffix or a heading) to a language. Case-insensitive.
    #[must_use]
    pub fn from_label(label: &str) -> Self {
        let trimmed = label.trim();
        match trimmed.to_ascii_lowercase().as_str() {
            "" => Self::Unspecified,
            "vb" | "visual basic" | "vb6" | "vba" => Self::VisualBasic,
            "vb.net" | "vbnet" | "visual basic .net" => Self::VisualBasicNet,
            "cs" | "c#" | "csharp" => Self::CSharp,
            "cpp" | "c++" => Self::Cpp,
            _ => Self::Other(trimmed.to_owned()),
        }
    }

    /// A short tag for fenced code in plain text: `vb`, `vbnet`, `csharp`, `cpp`, the label in
    /// lower case for other languages, empty when unspecified.
    #[must_use]
    pub fn fence_tag(&self) -> &str {
        match self {
            Self::VisualBasic => "vb",
            Self::VisualBasicNet => "vbnet",
            Self::CSharp => "csharp",
            Self::Cpp => "cpp",
            Self::Other(label) => label,
            Self::Unspecified => "",
        }
    }
}

/// A block of code with its language. Line structure and indentation are kept; line ends are
/// `\n`, no-break spaces are plain spaces, trailing whitespace on each line and blank lines at the
/// start and end are removed.
#[derive(Debug, Clone, PartialEq)]
pub struct CodeBlock {
    /// The language the page labels the code with.
    pub language: Language,
    /// The code.
    pub code: String,
}

/// A hyperlink on a page.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    /// The link text.
    pub text: String,
    /// The `href` as written (entities decoded).
    pub href: String,
    /// The local file the link points to (fragment and query dropped, percent-decoded), or `None`
    /// for external links and pure fragments.
    pub target: Option<String>,
}

/// One parameter of a method or event.
#[derive(Debug, Clone, PartialEq)]
pub struct Parameter {
    /// The parameter name.
    pub name: String,
    /// Its description; empty when the page has none.
    pub description: String,
}

/// One row of a listing: a member of a type on a member-list page, or a type on a library page.
#[derive(Debug, Clone, PartialEq)]
pub struct ListEntry {
    /// The heading of the listing the row is in, e.g. `Public Methods` or `Events`.
    pub group: String,
    /// The listed name.
    pub name: String,
    /// The file the name links to, when it is a link.
    pub target: Option<String>,
    /// The one-line description; empty when the page has none.
    pub description: String,
}

/// One constant of an enumeration.
#[derive(Debug, Clone, PartialEq)]
pub struct EnumConstant {
    /// The constant name.
    pub name: String,
    /// The value as written on the page; empty when the page has none.
    pub value: String,
    /// Its description; empty when the page has none.
    pub description: String,
}

/// One field of a structure (user-defined type).
#[derive(Debug, Clone, PartialEq)]
pub struct StructField {
    /// The field name.
    pub name: String,
    /// The field type as written on the page.
    pub type_text: String,
    /// Its description; empty when the page has none.
    pub description: String,
}

/// What an API page documents, from the page kind and the last word of its title.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ApiKind {
    /// A type-library page.
    Library,
    /// A member-list page.
    MembersList,
    /// An object type.
    Object,
    /// A collection type.
    Collection,
    /// An enumeration.
    Enumeration,
    /// A structure (user-defined type).
    Structure,
    /// A property.
    Property,
    /// A method.
    Method,
    /// An event.
    Event,
    /// Anything else.
    Other,
}

/// Property access, from the page's property-type line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PropertyAccess {
    /// Read-only.
    ReadOnly,
    /// Read-write.
    ReadWrite,
    /// Write-only.
    WriteOnly,
}

/// The content of an API page (library, type, member list or member). Fields a page does not
/// have are empty.
#[derive(Debug, Clone, PartialEq)]
pub struct ApiDoc {
    /// What the page documents.
    pub kind: ApiKind,
    /// The property-type line as written, e.g. "Read-only property".
    pub kind_line: Option<String>,
    /// The access the property-type line states.
    pub access: Option<PropertyAccess>,
    /// The description; empty when the page has none.
    pub description: String,
    /// Syntax blocks, one per language.
    pub syntax: Vec<CodeBlock>,
    /// Parameters, in page order.
    pub parameters: Vec<Parameter>,
    /// The return-type or return-value text.
    pub returns: Option<String>,
    /// The remarks.
    pub remarks: Option<String>,
    /// Example code, one block per language tab.
    pub examples: Vec<CodeBlock>,
    /// Prose in the example section outside the code (an introduction, or an example given in
    /// words only).
    pub example_text: Option<String>,
    /// Listed members (member-list pages) or types (library pages).
    pub entries: Vec<ListEntry>,
    /// Enumeration constants.
    pub constants: Vec<EnumConstant>,
    /// Structure fields.
    pub fields: Vec<StructField>,
}

/// The content of a topic page (programmer's guide, what's new and so on).
#[derive(Debug, Clone, PartialEq)]
pub struct TopicDoc {
    /// The body as plain text: prose with collapsed whitespace, one line per paragraph or list
    /// item, blocks separated by a blank line, code fenced with three backticks and its language
    /// tag (see [`Language::fence_tag`]).
    pub text: String,
    /// The code blocks of the body, in order (also present, fenced, in `text`).
    pub code: Vec<CodeBlock>,
}

/// What a page holds, by page kind.
#[derive(Debug, Clone, PartialEq)]
pub enum PageContent {
    /// An API page.
    Api(Box<ApiDoc>),
    /// A topic page.
    Topic(TopicDoc),
}

/// Something about a page the extractor could not handle fully. The page is still returned with
/// everything else that could be read.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Diagnostic {
    /// The bytes were not valid UTF-8 (or UTF-16 with a BOM); invalid sequences were replaced.
    InvalidEncoding,
    /// The page has no title element; [`HelpPage::title`] is empty.
    NoTitle,
    /// The page has no `i-body-content` element; the whole document was read instead.
    NoBodyContent,
    /// A section the extractor does not know, by its id key; its content was ignored.
    UnknownSection(String),
    /// Elements were nested deeper than the parser follows; the deepest content was flattened.
    TooDeep,
}

/// One parsed help page.
#[derive(Debug, Clone, PartialEq)]
pub struct HelpPage {
    /// The file name the page was parsed as.
    pub file_name: String,
    /// The classified file name.
    pub name: PageName,
    /// The page title as shown on the page (for example "Widget Object"); empty if none.
    pub title: String,
    /// The content.
    pub content: PageContent,
    /// The "See Also" links, in page order.
    pub see_also: Vec<Link>,
    /// What could not be handled fully.
    pub diagnostics: Vec<Diagnostic>,
}

impl HelpPage {
    /// The API content, for API pages.
    #[must_use]
    pub fn api(&self) -> Option<&ApiDoc> {
        match &self.content {
            PageContent::Api(api) => Some(api),
            PageContent::Topic(_) => None,
        }
    }

    /// The topic content, for topic pages.
    #[must_use]
    pub fn topic(&self) -> Option<&TopicDoc> {
        match &self.content {
            PageContent::Topic(topic) => Some(topic),
            PageContent::Api(_) => None,
        }
    }
}

/// Why a page was not parsed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SkipReason {
    /// The file name has no `.html` / `.htm` extension.
    NotHtml,
    /// The file is empty or whitespace only.
    Empty,
    /// The input is larger than the cap.
    TooLarge {
        /// The input size in bytes.
        size: u64,
        /// The cap in bytes.
        limit: u64,
    },
}

/// The result of parsing one page.
#[derive(Debug, Clone, PartialEq)]
pub enum PageOutcome {
    /// The page was parsed (possibly with diagnostics).
    Parsed(Box<HelpPage>),
    /// The page was not parsed.
    Skipped {
        /// The file name as given.
        file_name: String,
        /// Why.
        reason: SkipReason,
    },
}

/// Parse one page from its file name and raw bytes.
///
/// The file name decides the page kind (see [`classify_file_name`]); the bytes may carry a UTF-8
/// or UTF-16 BOM. Never panics: anything that cannot be read ends up as a [`Diagnostic`] or a
/// [`PageOutcome::Skipped`]. Input over [`MAX_PAGE_BYTES`] is skipped.
#[must_use]
pub fn parse_page(file_name: &str, bytes: &[u8]) -> PageOutcome {
    let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if size > MAX_PAGE_BYTES {
        return skipped(file_name, SkipReason::TooLarge { size, limit: MAX_PAGE_BYTES });
    }
    let (text, lossy) = decode(bytes);
    let mut outcome = parse_page_str(file_name, &text);
    if lossy && let PageOutcome::Parsed(page) = &mut outcome {
        page.diagnostics.insert(0, Diagnostic::InvalidEncoding);
    }
    outcome
}

/// Parse one page from its file name and decoded text. See [`parse_page`].
#[must_use]
pub fn parse_page_str(file_name: &str, html: &str) -> PageOutcome {
    let size = u64::try_from(html.len()).unwrap_or(u64::MAX);
    if size > MAX_PAGE_BYTES {
        return skipped(file_name, SkipReason::TooLarge { size, limit: MAX_PAGE_BYTES });
    }
    let Some(name) = classify_file_name(file_name) else {
        return skipped(file_name, SkipReason::NotHtml);
    };
    let html = html.strip_prefix('\u{feff}').unwrap_or(html);
    if html.trim().is_empty() {
        return skipped(file_name, SkipReason::Empty);
    }
    let doc = Document::parse(html);
    let mut diagnostics = Vec::new();
    if doc.too_deep {
        diagnostics.push(Diagnostic::TooDeep);
    }
    let title = page_title(&doc).unwrap_or_else(|| {
        diagnostics.push(Diagnostic::NoTitle);
        String::new()
    });
    let body = doc.by_id("i-body-content").unwrap_or_else(|| {
        diagnostics.push(Diagnostic::NoBodyContent);
        doc.find_all(ROOT, "body").first().copied().unwrap_or(ROOT)
    });
    let see_also =
        doc.by_id("i-seealso-section-content").map(|s| links(&doc, s)).unwrap_or_default();
    let content = if name.kind() == PageKind::Topic {
        PageContent::Topic(topic(&doc, body))
    } else {
        PageContent::Api(Box::new(api(&doc, body, &name, &title, &mut diagnostics)))
    };
    PageOutcome::Parsed(Box::new(HelpPage {
        file_name: file_name.to_owned(),
        name,
        title,
        content,
        see_also,
        diagnostics,
    }))
}

fn skipped(file_name: &str, reason: SkipReason) -> PageOutcome {
    PageOutcome::Skipped { file_name: file_name.to_owned(), reason }
}

fn page_title(doc: &Document) -> Option<String> {
    let node = doc
        .find_first(ROOT, |e| e.has_class("i-page-title-text"))
        .or_else(|| doc.find_all(ROOT, "title").first().copied())?;
    let title = inline(doc, node);
    (!title.is_empty()).then_some(title)
}

/// Every link below `id`.
fn links(doc: &Document, id: NodeId) -> Vec<Link> {
    doc.find_all(id, "a")
        .into_iter()
        .filter_map(|a| {
            let href = doc.element(a)?.attr("href")?.to_owned();
            let text = inline(doc, a);
            let target = resolve_href(&href);
            Some(Link { text, href, target })
        })
        .collect()
}

/// The sections below `body`: `(key, content node)` for each `i-<key>-section-content` element.
fn sections(doc: &Document, body: NodeId) -> Vec<(String, NodeId)> {
    doc.descendants(body)
        .into_iter()
        .filter_map(|n| {
            let id = doc.element(n)?.attr("id")?;
            let key = id.strip_prefix("i-")?.strip_suffix("-section-content")?;
            Some((key.to_owned(), n))
        })
        .collect()
}

fn section_heading(doc: &Document, key: &str) -> String {
    doc.by_id(&format!("i-{key}-section-heading"))
        .and_then(|h| doc.find_first(h, |e| e.has_class("i-section-heading-text")))
        .map(|t| inline(doc, t))
        .unwrap_or_default()
}

fn non_empty(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

fn api(
    doc: &Document,
    body: NodeId,
    name: &PageName,
    title: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> ApiDoc {
    let mut out = ApiDoc {
        kind: ApiKind::Other,
        kind_line: None,
        access: None,
        description: String::new(),
        syntax: Vec::new(),
        parameters: Vec::new(),
        returns: None,
        remarks: None,
        examples: Vec::new(),
        example_text: None,
        entries: Vec::new(),
        constants: Vec::new(),
        fields: Vec::new(),
    };
    for (key, content) in sections(doc, body) {
        match key.as_str() {
            "description" => {
                let inner = doc
                    .find_first(content, |e| e.has_class("i-description-content"))
                    .unwrap_or(content);
                out.description = prose(doc, inner);
            }
            "propertytype" => {
                let line = inline(doc, content);
                out.access = access(&line);
                out.kind_line = non_empty(line);
            }
            "syntax" => out.syntax = syntax(doc, content),
            "parameters" => out.parameters = parameters(doc, content),
            "returns" => {
                let inner = doc
                    .find_first(content, |e| e.has_class("i-returns-content"))
                    .unwrap_or(content);
                out.returns = non_empty(prose(doc, inner));
            }
            "remarks" => out.remarks = non_empty(prose(doc, content)),
            "example" => {
                let mut text = Vec::new();
                for block in render_blocks(doc, content, &chrome) {
                    match block {
                        Block::Code(code) => out.examples.push(code),
                        Block::Text(prose) => text.push(prose),
                    }
                }
                if !text.is_empty() {
                    out.example_text = Some(text.join("\n"));
                }
            }
            "enummembers" => out.constants = constants(doc, content),
            "structuremembers" => out.fields = fields(doc, content),
            // Known sections with nothing to extract: the object-model image map, generated
            // source listings, links to example pages, and the see-also links read separately.
            "objectmodel" | "source" | "examplelinks" | "seealso" => {}
            _ => {
                let group = section_heading(doc, &key);
                let entries = entries(doc, content, &group);
                if entries.is_empty() {
                    diagnostics.push(Diagnostic::UnknownSection(key));
                } else {
                    out.entries.extend(entries);
                }
            }
        }
    }
    out.kind = api_kind(name, title, &out);
    out
}

fn api_kind(name: &PageName, title: &str, doc: &ApiDoc) -> ApiKind {
    match name.kind() {
        PageKind::Library => return ApiKind::Library,
        PageKind::Members => return ApiKind::MembersList,
        PageKind::Type | PageKind::Member | PageKind::Topic => {}
    }
    let by_title = match title.rsplit(' ').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "object" => ApiKind::Object,
        "collection" => ApiKind::Collection,
        "enumeration" => ApiKind::Enumeration,
        "udt" | "structure" => ApiKind::Structure,
        "property" => ApiKind::Property,
        "method" => ApiKind::Method,
        "event" => ApiKind::Event,
        _ => ApiKind::Other,
    };
    match by_title {
        ApiKind::Other if !doc.constants.is_empty() => ApiKind::Enumeration,
        ApiKind::Other if !doc.fields.is_empty() => ApiKind::Structure,
        ApiKind::Other if doc.access.is_some() => ApiKind::Property,
        kind => kind,
    }
}

fn access(line: &str) -> Option<PropertyAccess> {
    let lower = line.to_ascii_lowercase();
    if lower.contains("read-write") || lower.contains("read/write") {
        Some(PropertyAccess::ReadWrite)
    } else if lower.contains("read-only") || lower.contains("read only") {
        Some(PropertyAccess::ReadOnly)
    } else if lower.contains("write-only") || lower.contains("write only") {
        Some(PropertyAccess::WriteOnly)
    } else {
        None
    }
}

/// Syntax blocks: one per `i-language-specific` element, labelled by its table heading or by the
/// `Syntax_<label>` id; failing that, every `pre` as a block without a language.
fn syntax(doc: &Document, content: NodeId) -> Vec<CodeBlock> {
    let specific: Vec<NodeId> = doc
        .descendants(content)
        .into_iter()
        .filter(|&n| doc.element(n).is_some_and(|e| e.has_class("i-language-specific")))
        .collect();
    if specific.is_empty() {
        return code_blocks(doc, content);
    }
    specific
        .into_iter()
        .filter_map(|block| {
            let pre = doc.find_all(block, "pre").first().copied()?;
            let label = doc
                .find_all(block, "th")
                .first()
                .map(|&th| inline(doc, th))
                .filter(|l| !l.is_empty())
                .or_else(|| {
                    let id = doc.element(block)?.attr("id")?;
                    id.strip_prefix("Syntax_").map(str::to_owned)
                })
                .unwrap_or_default();
            let code = code_text(doc, pre);
            (!code.is_empty()).then(|| CodeBlock { language: Language::from_label(&label), code })
        })
        .collect()
}

/// The code blocks below `id`, labelled by the nearest enclosing language class.
fn code_blocks(doc: &Document, id: NodeId) -> Vec<CodeBlock> {
    render_blocks(doc, id, &|_, _, _| false)
        .into_iter()
        .filter_map(|b| match b {
            Block::Code(code) => Some(code),
            Block::Text(_) => None,
        })
        .collect()
}

fn parameters(doc: &Document, content: NodeId) -> Vec<Parameter> {
    let mut out: Vec<Parameter> = Vec::new();
    for dl in doc.find_all(content, "dl") {
        for &child in doc.children(dl) {
            let Some(element) = doc.element(child) else { continue };
            match element.name.as_str() {
                "dt" => {
                    out.push(Parameter { name: inline(doc, child), description: String::new() })
                }
                "dd" => {
                    if let Some(last) = out.last_mut()
                        && last.description.is_empty()
                    {
                        last.description = prose(doc, child);
                    }
                }
                _ => {}
            }
        }
    }
    out.retain(|p| !p.name.is_empty());
    out
}

/// The `td` cells of every table row below `content` that has any.
fn rows(doc: &Document, content: NodeId) -> Vec<Vec<NodeId>> {
    doc.find_all(content, "tr")
        .into_iter()
        .map(|tr| doc.child_elements(tr, "td"))
        .filter(|cells| !cells.is_empty())
        .collect()
}

/// The cell with `class`, else the cell at `index`.
fn cell(doc: &Document, cells: &[NodeId], class: &str, index: usize) -> Option<NodeId> {
    cells
        .iter()
        .copied()
        .find(|&c| doc.element(c).is_some_and(|e| e.has_class(class)))
        .or_else(|| cells.get(index).copied())
}

fn cell_text(doc: &Document, cell: Option<NodeId>) -> String {
    cell.map(|c| inline(doc, c)).unwrap_or_default()
}

fn entries(doc: &Document, content: NodeId, group: &str) -> Vec<ListEntry> {
    rows(doc, content)
        .into_iter()
        .filter_map(|cells| {
            let first = *cells.first()?;
            let link = doc.find_first(first, |e: &Element| e.name == "a");
            let name = inline(doc, link.unwrap_or(first));
            if name.is_empty() {
                return None;
            }
            let target = link
                .and_then(|a| doc.element(a))
                .and_then(|e| e.attr("href"))
                .and_then(resolve_href);
            let description = if cells.len() > 1 {
                cell_text(doc, cell(doc, &cells, "i-description", 1))
            } else {
                String::new()
            };
            Some(ListEntry { group: group.to_owned(), name, target, description })
        })
        .collect()
}

fn constants(doc: &Document, content: NodeId) -> Vec<EnumConstant> {
    rows(doc, content)
        .into_iter()
        .filter_map(|cells| {
            let name = cell_text(doc, cells.first().copied());
            (!name.is_empty()).then(|| EnumConstant {
                name,
                value: cell_text(doc, cell(doc, &cells, "i-enum-value", 1)),
                description: cell_text(doc, cell(doc, &cells, "i-description", 2)),
            })
        })
        .collect()
}

fn fields(doc: &Document, content: NodeId) -> Vec<StructField> {
    rows(doc, content)
        .into_iter()
        .filter_map(|cells| {
            let name = cell_text(doc, cells.first().copied());
            (!name.is_empty()).then(|| StructField {
                name,
                type_text: cell_text(doc, cells.get(1).copied()),
                description: cell_text(doc, cell(doc, &cells, "i-description", 2)),
            })
        })
        .collect()
}

/// Whether a topic-body element is navigation chrome or the see-also part (read separately).
fn chrome(doc: &Document, id: NodeId, element: &Element) -> bool {
    if let Some(element_id) = element.attr("id")
        && (element_id == "i-seealso-section-heading" || element_id == "i-seealso-section-content")
    {
        return true;
    }
    // The tab strip above per-language code: its labels are not body text.
    if matches!(element.name.as_str(), "ul" | "ol")
        && let Some(parent) = doc.parent(id).and_then(|p| doc.element(p))
        && parent.class().contains("i-tab-container")
    {
        return true;
    }
    // A tab label outside a list, carrying a language class but no code.
    element.name == "li" && language_label(element).is_some()
}

fn topic(doc: &Document, body: NodeId) -> TopicDoc {
    let blocks = render_blocks(doc, body, &chrome);
    let code = blocks
        .iter()
        .filter_map(|b| match b {
            Block::Code(code) => Some(code.clone()),
            Block::Text(_) => None,
        })
        .collect();
    TopicDoc { text: super::text::blocks_to_text(&blocks), code }
}
