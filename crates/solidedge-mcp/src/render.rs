// SPDX-License-Identifier: MIT OR Apache-2.0
//! Typed query results to compact text for a model: one line per item, light Markdown, fenced
//! code, deterministic order, never raw JSON.
//!
//! Every tool result is capped at [`MAX_RESULT_CHARS`] by [`cap`], which cuts at a line boundary,
//! closes an open code fence and says how to get the rest. Lists are paged with `offset` /
//! `limit` and end with a continuation line when more exist.

use std::fmt::Write as _;

use se_index::db::SAMPLE_PROGRAMS_PREFIX;
use se_index::db::{
    Access, ClassInterface, CodeSample, Direction, EnumInfo, EnumValueHit, EnumValueInfo, HitKind,
    MemberDetail, MemberKind, MemberSummary, ParamInfo, Sample, SampleSummary, SearchHit,
    SearchResults, SeeAlso, TocItem, Topic, TypeInfo, TypeKind,
};
use se_index::help::SampleLanguage;

/// The most characters one tool result holds; longer results are cut by [`cap`].
pub const MAX_RESULT_CHARS: usize = 24_000;
/// The most characters of one code example shown in `se_api_member`.
pub const MAX_EXAMPLE_CHARS: usize = 4_000;

/// The kind label used in output and in the `kinds` filter of `se_api_search`.
#[must_use]
pub fn hit_kind_label(kind: HitKind) -> &'static str {
    match kind {
        HitKind::Type => "type",
        HitKind::Member => "member",
        HitKind::Enum => "enum",
        HitKind::EnumValue => "enum_value",
        HitKind::Topic => "topic",
        HitKind::Sample => "sample",
    }
}

fn type_kind_label(kind: TypeKind) -> &'static str {
    match kind {
        TypeKind::Interface => "interface",
        TypeKind::Dispinterface => "dispinterface",
        TypeKind::Coclass => "class",
        TypeKind::Enum => "enum",
        TypeKind::Alias => "alias",
        TypeKind::Struct => "struct",
        TypeKind::Union => "union",
        TypeKind::Module => "module",
        TypeKind::HelpOnly => "help-only type",
    }
}

fn member_kind_label(kind: MemberKind) -> &'static str {
    match kind {
        MemberKind::Method => "method",
        MemberKind::Property => "property",
        MemberKind::Event => "event",
        MemberKind::Constant => "constant",
    }
}

fn access_label(access: Access) -> &'static str {
    match access {
        Access::ReadOnly => "read-only",
        Access::ReadWrite => "read-write",
        Access::WriteOnly => "write-only",
    }
}

/// `text` cut to `max` characters, and whether it was cut.
#[must_use]
pub fn truncate_chars(text: &str, max: usize) -> (&str, bool) {
    match text.char_indices().nth(max) {
        Some((at, _)) => (text.get(..at).unwrap_or(text), true),
        None => (text, false),
    }
}

/// Whether `text` ends inside a fenced code block (an odd number of fence lines).
fn inside_fence(text: &str) -> bool {
    text.lines().filter(|l| l.trim_start().starts_with("```")).count() % 2 == 1
}

/// Cap a tool result at `max` characters. A longer text is cut at the last line break that
/// fits, an open code fence is closed, and a final line says it was cut and how to get the rest
/// (`hint`).
#[must_use]
pub fn cap(text: String, max: usize, hint: &str) -> String {
    if text.chars().count() <= max {
        return text;
    }
    // Room for the closing fence and the note.
    let note = format!("[Result cut at about {max} characters. {hint}]");
    let budget = max.saturating_sub(note.chars().count().saturating_add(8));
    let (head, _) = truncate_chars(&text, budget);
    let head = match head.rfind('\n') {
        Some(at) => head.get(..at).unwrap_or(head),
        None => head,
    };
    let mut out = head.to_owned();
    if inside_fence(&out) {
        out.push_str("\n```");
    }
    out.push('\n');
    out.push_str(&note);
    out
}

/// `offset` and `limit` clamped: `limit` to 1..=`max`, `offset` to at most `max_offset`.
#[must_use]
pub fn clamp_page(
    offset: Option<u32>,
    limit: Option<u32>,
    default: usize,
    max: usize,
    max_offset: usize,
) -> (usize, usize) {
    let limit = limit.map_or(default, |l| usize::try_from(l).unwrap_or(max)).clamp(1, max);
    let offset = offset.map_or(0, |o| usize::try_from(o).unwrap_or(max_offset)).min(max_offset);
    (offset, limit)
}

/// The line that tells how to get the next page, or `None` when everything was shown.
fn more_line(offset: usize, shown: usize, total: usize, what: &str) -> Option<String> {
    let next = offset.saturating_add(shown);
    (next < total).then(|| format!("More {what}: call again with offset={next}."))
}

/// A signature with the owner's name in front: `Gizmo.Turn(...) -> double`.
fn qualified_signature(owner: &str, name: &str, signature: &str) -> String {
    match signature.strip_prefix(name) {
        Some(rest) if !owner.is_empty() => format!("{owner}.{name}{rest}"),
        Some(_) => signature.to_owned(),
        None if owner.is_empty() => format!("{name}  {signature}"),
        None => format!("{owner}.{name}  {signature}"),
    }
}

fn hit_line(hit: &SearchHit) -> String {
    let kind = hit_kind_label(hit.kind);
    let mut line = match (&hit.signature, hit.kind) {
        (Some(sig), HitKind::Member | HitKind::EnumValue) => {
            let owner = hit
                .qualified_name
                .strip_suffix(&hit.name)
                .and_then(|o| o.strip_suffix('.'))
                .unwrap_or("");
            format!("- {kind} {}", qualified_signature(owner, &hit.name, sig))
        }
        (_, HitKind::Topic) => format!("- topic \"{}\" (id: {})", hit.name, hit.qualified_name),
        _ => format!("- {kind} {}", hit.qualified_name),
    };
    if let Some(summary) = &hit.summary {
        let _ = write!(line, " — {summary}");
    }
    if let Some(library) = &hit.library {
        let _ = write!(line, " [{library}]");
    }
    if hit.help_only {
        line.push_str(" (help only: not in the signatures)");
    }
    line
}

/// `se_api_search`.
#[must_use]
pub fn search(query: &str, results: &SearchResults) -> String {
    let total = usize::try_from(results.total).unwrap_or(usize::MAX);
    if results.hits.is_empty() {
        if total > 0 {
            return format!(
                "{total} hits for \"{query}\", none at offset {}. Call again with a smaller offset.",
                results.offset
            );
        }
        return format!(
            "No hits for \"{query}\". Try fewer or shorter words (each word also matches as a \
             prefix), check the spelling, drop the `library` or `kinds` filter, or search for \
             another kind (type, member, enum, enum_value, topic, sample)."
        );
    }
    let first = results.offset.saturating_add(1);
    let last = results.offset.saturating_add(results.hits.len());
    let mut out = format!("{total} hits for \"{query}\" (showing {first}-{last}):\n");
    if !results.all_terms {
        out.push_str("No item holds every word; these hold some of them.\n");
    }
    for hit in &results.hits {
        out.push_str(&hit_line(hit));
        out.push('\n');
    }
    if let Some(more) = more_line(results.offset, results.hits.len(), total, "hits") {
        out.push_str(&more);
        out.push('\n');
    }
    out
}

fn member_line(m: &MemberSummary, type_name: &str) -> String {
    let mut line = format!("- {}", m.signature.as_deref().unwrap_or(&m.name));
    if let Some(access) = m.access {
        let _ = write!(line, " [{}]", access_label(access));
    }
    if m.signature.is_none() {
        line.push_str(" [help only]");
    }
    if m.hidden {
        line.push_str(" [hidden]");
    }
    if m.restricted {
        line.push_str(" [restricted]");
    }
    if let Some(d) = &m.description {
        let _ = write!(line, " — {d}");
    }
    if !m.declared_in.eq_ignore_ascii_case(type_name) {
        let _ = write!(line, " (from {})", m.declared_in);
    }
    line
}

fn enum_value_line(v: &EnumValueInfo) -> String {
    let mut line = match v.value {
        Some(n) => format!("- {} = {n}", v.name),
        None => format!("- {}", v.name),
    };
    if let Some(d) = &v.description {
        let _ = write!(line, " — {d}");
    }
    line
}

fn interface_line(i: &ClassInterface) -> String {
    let mut flags = Vec::new();
    if i.default {
        flags.push("default");
    }
    if i.source {
        flags.push("events");
    }
    if i.restricted {
        flags.push("restricted");
    }
    if flags.is_empty() {
        format!("- {}", i.name)
    } else {
        format!("- {} [{}]", i.name, flags.join(", "))
    }
}

/// The member groups of `se_api_type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberGroup {
    /// Properties.
    Properties,
    /// Methods.
    Methods,
    /// Events.
    Events,
}

/// Candidates when a name answers in several libraries.
#[must_use]
pub fn type_candidates(name: &str, types: &[TypeInfo]) -> String {
    let mut out = format!(
        "\"{name}\" names {} types. Call again with `library` set to one of:\n",
        types.len()
    );
    for t in types {
        let mut line = format!("- {} {} [{}]", type_kind_label(t.kind), t.name, t.library);
        if let Some(d) = &t.description {
            let _ = write!(line, " — {}", first_line(d));
        }
        out.push_str(&line);
        out.push('\n');
    }
    out
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or("").trim()
}

/// `se_api_type` for one type: the header, then the selected member groups, paged over all
/// listed lines together.
#[must_use]
pub fn type_info(
    t: &TypeInfo,
    groups: &[MemberGroup],
    offset: usize,
    limit: usize,
    index_has_help: bool,
) -> String {
    let mut out = format!("{} {} [{}]", type_kind_label(t.kind), t.name, t.library);
    if !t.other_names.is_empty() {
        let _ = write!(out, " — also answers as {}", t.other_names.join(", "));
    }
    out.push('\n');
    if let Some(d) = &t.description {
        out.push_str(d.trim());
        out.push('\n');
    }
    let mut facts = Vec::new();
    if let Some(base) = &t.base {
        facts.push(format!("base {base}"));
    }
    if let Some(target) = &t.alias_target {
        facts.push(format!("alias of {target}"));
    }
    let a = t.attributes;
    for (set, name) in [
        (a.dual, "dual"),
        (a.hidden, "hidden"),
        (a.restricted, "restricted"),
        (a.noncreatable, "noncreatable"),
    ] {
        if set {
            facts.push(name.to_owned());
        }
    }
    if !t.implemented_by.is_empty() {
        facts.push(format!("implemented by {}", t.implemented_by.join(", ")));
    }
    if !facts.is_empty() {
        let _ = writeln!(out, "({})", facts.join("; "));
    }
    if let Some(r) = &t.remarks {
        let _ = writeln!(out, "Remarks: {}", r.trim());
    }
    if !index_has_help {
        out.push_str(NO_HELP_LINE);
        out.push('\n');
    }

    // Every listed line, with the heading of its group, in a fixed group order.
    let wanted = |g: MemberGroup| groups.is_empty() || groups.contains(&g);
    let mut sections: Vec<(String, Vec<String>)> = Vec::new();
    let mut add = |title: &str, lines: Vec<String>| {
        if !lines.is_empty() {
            sections.push((format!("{title} ({})", lines.len()), lines));
        }
    };
    if wanted(MemberGroup::Properties) {
        add("Properties", t.properties.iter().map(|m| member_line(m, &t.name)).collect());
    }
    if wanted(MemberGroup::Methods) {
        add("Methods", t.methods.iter().map(|m| member_line(m, &t.name)).collect());
    }
    if wanted(MemberGroup::Events) {
        add("Events", t.events.iter().map(|m| member_line(m, &t.name)).collect());
    }
    if groups.is_empty() {
        add("Constants", t.constants.iter().map(|m| member_line(m, &t.name)).collect());
        add("Values", t.enum_values.iter().map(enum_value_line).collect());
        add("Interfaces", t.interfaces.iter().map(interface_line).collect());
    }
    let total: usize = sections.iter().map(|(_, l)| l.len()).sum();
    if total == 0 {
        out.push_str(if groups.is_empty() {
            "No members.\n"
        } else {
            "No members in the groups asked for.\n"
        });
        return out;
    }
    let end = offset.saturating_add(limit);
    let mut position = 0usize;
    let mut shown = 0usize;
    for (title, lines) in &sections {
        let mut heading_done = false;
        for line in lines {
            if position >= offset && position < end {
                if !heading_done {
                    let _ = write!(out, "\n{title}:\n");
                    heading_done = true;
                }
                out.push_str(line);
                out.push('\n');
                shown = shown.saturating_add(1);
            }
            position = position.saturating_add(1);
        }
    }
    if shown == 0 {
        let _ = writeln!(out, "\n{total} member lines, none at offset {offset}.");
    } else if let Some(more) = more_line(offset, shown, total, "members") {
        let first = offset.saturating_add(1);
        let last = offset.saturating_add(shown);
        let _ = writeln!(out, "\nShowing member lines {first}-{last} of {total}. {more}");
    }
    out
}

/// The one line said when the whole index has no help.
pub const NO_HELP_LINE: &str = "(This index has signatures only: descriptions are the type \
    library's one-liners; remarks, examples and guides need the optional Solid Edge SDK: set it \
    up with `solidedge-mcp sdk install <downloaded archive>...` (se_sdk_status says what is \
    missing), then run `solidedge-mcp index build`.)";

fn direction_label(d: Direction) -> &'static str {
    match d {
        Direction::In => "in",
        Direction::Out => "out",
        Direction::InOut => "in-out",
    }
}

fn param_line(p: &ParamInfo) -> String {
    let mut line = match &p.type_text {
        Some(t) => format!("- {}: {t}", p.name),
        None => format!("- {}", p.name),
    };
    let mut facts = Vec::new();
    if let Some(d) = p.direction {
        facts.push(direction_label(d).to_owned());
    }
    if p.optional {
        facts.push("optional".to_owned());
    }
    if let Some(v) = &p.default_value {
        facts.push(format!("default {v}"));
    }
    if !facts.is_empty() {
        let _ = write!(line, " ({})", facts.join(", "));
    }
    if let Some(d) = &p.description {
        let _ = write!(line, " — {d}");
    }
    line
}

fn code_block(sample: &CodeSample, out: &mut String) {
    let (code, cut) = truncate_chars(sample.code.trim_end(), MAX_EXAMPLE_CHARS);
    let _ = write!(out, "```{}\n{code}\n```\n", sample.language);
    if cut {
        let _ = writeln!(out, "(example cut at {MAX_EXAMPLE_CHARS} characters)");
    }
}

fn see_also_line(links: &[SeeAlso]) -> Option<String> {
    let texts: Vec<&str> = links.iter().map(|l| l.text.trim()).filter(|t| !t.is_empty()).collect();
    (!texts.is_empty()).then(|| format!("See also: {}", texts.join("; ")))
}

/// Candidates when a member answers on several types.
#[must_use]
pub fn member_candidates(type_name: &str, member: &str, found: &[MemberDetail]) -> String {
    let mut out = format!(
        "\"{type_name}.{member}\" answers on {} types. Call again with `library` set to one of:\n",
        found.len()
    );
    for m in found {
        let sig = m.signature.as_deref().unwrap_or(&m.name);
        let _ = writeln!(out, "- {}.{sig} [{}]", m.type_name, m.library);
    }
    out
}

/// `se_api_member` for one member.
#[must_use]
pub fn member_detail(m: &MemberDetail, index_has_help: bool) -> String {
    let mut out =
        format!("{} {}.{} [{}]\n", member_kind_label(m.kind), m.type_name, m.name, m.library);
    match &m.signature {
        Some(sig) => {
            let _ = writeln!(out, "Signature: {sig}");
        }
        None => out.push_str(
            "Signature: unknown (known only from a help page, not from the signatures)\n",
        ),
    }
    let mut facts = Vec::new();
    if !m.declared_in.eq_ignore_ascii_case(&m.type_name) {
        facts.push(format!("declared in {}", m.declared_in));
    }
    if let Some(id) = m.dispid {
        facts.push(format!("dispid {id}"));
    }
    if let Some(a) = m.access {
        facts.push(access_label(a).to_owned());
    }
    for (set, name) in [(m.hidden, "hidden"), (m.restricted, "restricted"), (m.vararg, "vararg")] {
        if set {
            facts.push(name.to_owned());
        }
    }
    if !facts.is_empty() {
        let _ = writeln!(out, "({})", facts.join("; "));
    }
    if let Some(d) = &m.description {
        let _ = writeln!(out, "Description: {}", d.trim());
    }
    if let Some(k) = &m.kind_line {
        let _ = writeln!(out, "Kind: {}", k.trim());
    }
    if !m.params.is_empty() {
        out.push_str("Parameters:\n");
        for p in &m.params {
            out.push_str(&param_line(p));
            out.push('\n');
        }
    }
    if !m.other_help_params.is_empty() {
        out.push_str("The help page also describes parameters the signature does not have:\n");
        for p in &m.other_help_params {
            out.push_str(&param_line(p));
            out.push('\n');
        }
    }
    match (&m.return_type, &m.returns) {
        (Some(t), Some(text)) => {
            let _ = writeln!(out, "Returns: {t} — {}", text.trim());
        }
        (Some(t), None) => {
            let _ = writeln!(out, "Returns: {t}");
        }
        (None, Some(text)) => {
            let _ = writeln!(out, "Returns: {}", text.trim());
        }
        (None, None) => {}
    }
    if let Some(r) = &m.remarks {
        let _ = writeln!(out, "Remarks: {}", r.trim());
    }
    if let Some(t) = &m.example_text {
        let _ = writeln!(out, "Example notes: {}", t.trim());
    }
    for (n, sample) in m.examples.iter().enumerate() {
        let label = if sample.language.is_empty() { "code" } else { sample.language.as_str() };
        let _ = writeln!(out, "Example {} ({label}):", n.saturating_add(1));
        code_block(sample, &mut out);
    }
    if let Some(line) = see_also_line(&m.see_also) {
        out.push_str(&line);
        out.push('\n');
    }
    if !index_has_help {
        out.push_str(NO_HELP_LINE);
        out.push('\n');
    } else if m.help_page.is_none() {
        out.push_str("(No help page documents this member.)\n");
    }
    out
}

/// `se_api_enum` by name: every match, with its values (at most `limit` per enumeration).
#[must_use]
pub fn enums(found: &[EnumInfo], limit: usize) -> String {
    let mut out = String::new();
    for (n, e) in found.iter().enumerate() {
        if n > 0 {
            out.push('\n');
        }
        let _ = write!(out, "enum {} [{}]", e.name, e.library);
        if let Some(d) = &e.description {
            let _ = write!(out, " — {}", d.trim());
        }
        if e.help_only {
            out.push_str(" (help only: not in the signatures)");
        }
        out.push('\n');
        for v in e.values.iter().take(limit) {
            out.push_str(&enum_value_line(v));
            out.push('\n');
        }
        if e.values.len() > limit {
            let _ = writeln!(
                out,
                "({} more values; raise `limit` to see them)",
                e.values.len().saturating_sub(limit)
            );
        }
    }
    out
}

/// `se_api_enum` by value.
#[must_use]
pub fn enum_values(value: &str, hits: &[EnumValueHit], limit: usize) -> String {
    if hits.is_empty() {
        return format!(
            "No enumeration constant is named or equal to \"{value}\". Numbers may be decimal, \
             0x or &H hexadecimal; names ignore case. Try se_api_search for part of a name."
        );
    }
    let mut out = format!("Enumeration constants matching \"{value}\":\n");
    for h in hits {
        let mut line = format!("- {}.{} = {} [{}]", h.enum_name, h.name, h.value, h.library);
        if let Some(d) = &h.description {
            let _ = write!(line, " — {d}");
        }
        out.push_str(&line);
        out.push('\n');
    }
    if hits.len() >= limit {
        let _ = writeln!(out, "(Only the first {limit} are shown; raise `limit` to see more.)");
    }
    out
}

/// The guide's table of contents at one level.
#[must_use]
pub fn toc(parent: Option<&str>, items: &[TocItem], offset: usize, limit: usize) -> String {
    let mut out = match parent {
        None => "Programmer's guide contents (top level):\n".to_owned(),
        Some(p) => format!("Contents under \"{p}\":\n"),
    };
    if items.is_empty() {
        out.push_str("(no entries)\n");
        return out;
    }
    for item in items.iter().skip(offset).take(limit) {
        let mut line = format!("- {}", item.title);
        if let Some(id) = &item.topic_id {
            let _ = write!(line, " (id: {id})");
        } else if let Some(page) = &item.page {
            let _ = write!(line, " (page: {page})");
        }
        if item.has_children {
            line.push_str(" [has children]");
        }
        out.push_str(&line);
        out.push('\n');
    }
    let shown = items.len().saturating_sub(offset).min(limit);
    if let Some(more) = more_line(offset, shown, items.len(), "entries") {
        out.push_str(&more);
        out.push('\n');
    }
    out.push_str(
        "Open a topic with `id`, list an entry's children with `parent` (its title or id).\n",
    );
    out
}

/// Lines `offset..offset + limit` of `text`, with code fences repaired at the cut points, plus
/// whether more lines follow and the total line count.
fn page_lines(text: &str, offset: usize, limit: usize) -> (String, bool, usize) {
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    let before = lines.iter().take(offset).filter(|l| l.trim_start().starts_with("```")).count();
    let mut out = String::new();
    if before % 2 == 1 {
        out.push_str("```\n");
    }
    for line in lines.iter().skip(offset).take(limit) {
        out.push_str(line);
        out.push('\n');
    }
    if inside_fence(&out) {
        out.push_str("```\n");
    }
    (out, offset.saturating_add(limit) < total, total)
}

/// A guide topic, paged by lines.
#[must_use]
pub fn topic(t: &Topic, offset: usize, limit: usize) -> String {
    let mut out = format!("# {}\n", t.title);
    if !t.path.is_empty() {
        let _ = writeln!(out, "In: {}", t.path.join(" > "));
    }
    let _ = writeln!(out, "(id: {})", t.id);
    let (body, more, total) = page_lines(&t.text, offset, limit);
    out.push('\n');
    out.push_str(&body);
    if more {
        let next = offset.saturating_add(limit);
        let _ = writeln!(
            out,
            "\n(Lines {}-{next} of {total}. More: call again with offset={next}.)",
            offset.saturating_add(1)
        );
    } else if let Some(line) = see_also_line(&t.see_also) {
        out.push('\n');
        out.push_str(&line);
        out.push('\n');
    }
    out
}

fn language_tag(language: SampleLanguage) -> &'static str {
    match language {
        SampleLanguage::CSharp => "csharp",
        SampleLanguage::VisualBasic => "vbnet",
        SampleLanguage::Cpp => "cpp",
        SampleLanguage::VisualBasic6 => "vb",
    }
}

/// A sample source file, paged by lines.
#[must_use]
pub fn sample(s: &Sample, offset: usize, limit: usize) -> String {
    let mut out = format!("Sample {} (project {}, file {})\n", s.id, s.project, s.path);
    let lines: Vec<&str> = s.source.lines().collect();
    let total = lines.len();
    let _ = writeln!(out, "```{}", language_tag(s.language));
    for line in lines.iter().skip(offset).take(limit) {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("```\n");
    let next = offset.saturating_add(limit);
    if next < total {
        let _ = writeln!(
            out,
            "(Lines {}-{next} of {total}. More: call again with offset={next}.)",
            offset.saturating_add(1)
        );
    }
    out
}

/// A listing of sample files.
#[must_use]
pub fn sample_list(heading: &str, files: &[SampleSummary], offset: usize, limit: usize) -> String {
    let mut out = format!("{heading} ({} files):\n", files.len());
    for f in files.iter().skip(offset).take(limit) {
        let _ = writeln!(out, "- {} ({} lines)", f.id, f.lines);
    }
    let shown = files.len().saturating_sub(offset).min(limit);
    if let Some(more) = more_line(offset, shown, files.len(), "files") {
        out.push_str(&more);
        out.push('\n');
    }
    out.push_str("Open a file with `sample` set to its id.\n");
    out
}

/// The sample projects, one line each with their file count: the API samples per project and
/// language, then the sample programs per project with their languages.
#[must_use]
pub fn sample_projects(files: &[SampleSummary]) -> String {
    let (programs, api): (Vec<&SampleSummary>, Vec<&SampleSummary>) =
        files.iter().partition(|f| f.id.starts_with(SAMPLE_PROGRAMS_PREFIX));
    let mut out = String::new();
    if !api.is_empty() {
        let mut projects: Vec<(String, usize)> = Vec::new();
        for f in &api {
            let label = format!("{} ({})", f.project, language_tag(f.language));
            match projects.last_mut() {
                Some((last, n)) if *last == label => *n = n.saturating_add(1),
                _ => projects.push((label, 1)),
            }
        }
        let _ = writeln!(out, "Sample projects ({}):", projects.len());
        for (label, n) in &projects {
            let _ = writeln!(out, "- {label}: {n} files");
        }
    }
    if !programs.is_empty() {
        // Ids are ordered by project, so a project's files are consecutive.
        let mut projects: Vec<(&str, Vec<&'static str>, usize)> = Vec::new();
        for f in &programs {
            let tag = language_tag(f.language);
            match projects.last_mut() {
                Some((project, tags, n)) if project.eq_ignore_ascii_case(&f.project) => {
                    if !tags.contains(&tag) {
                        tags.push(tag);
                    }
                    *n = n.saturating_add(1);
                }
                _ => projects.push((f.project.as_str(), vec![tag], 1)),
            }
        }
        let _ = writeln!(out, "Sample programs ({} projects):", projects.len());
        for (project, tags, n) in &projects {
            let _ = writeln!(out, "- {project} ({}): {n} files", tags.join(", "));
        }
    }
    out.push_str("List a project's files with `sample` set to the project name.\n");
    out
}

/// The answer of every tool while there is no index.
#[must_use]
pub fn missing_index(build_command: &str) -> String {
    format!(
        "The Solid Edge API index has not been built yet, so there is nothing to look up. Build \
         it once (it reads the type libraries of the local Solid Edge installation) with:\n  \
         {build_command}\nThen call this tool again; the server does not need a restart."
    )
}

/// The answer of `se_api_guide` when the index has no help.
pub const NO_GUIDE: &str = "Guides and samples are not in this index: they come from the \
    optional Solid Edge SDK, which this index was built without. Signatures and one-line \
    descriptions work (se_api_search, se_api_type, se_api_member, se_api_enum). To add guides, \
    remarks, examples and samples, set the SDK up with `solidedge-mcp sdk install <downloaded \
    archive>...` (se_sdk_status says what is missing; se_sdk_install does it in engineer mode), \
    then run `solidedge-mcp index build`.";

#[cfg(test)]
mod tests {
    use super::*;
    use se_index::db::{MatchKind, TypeAttributes};

    fn hit(
        kind: HitKind,
        name: &str,
        qualified: &str,
        sig: Option<&str>,
        summary: Option<&str>,
    ) -> SearchHit {
        SearchHit {
            kind,
            library: Some("FixtureLib".to_owned()),
            name: name.to_owned(),
            qualified_name: qualified.to_owned(),
            signature: sig.map(str::to_owned),
            summary: summary.map(str::to_owned),
            match_kind: MatchKind::Exact,
            score: 0.0,
            help_only: false,
        }
    }

    #[test]
    fn search_lines_and_paging() {
        let results = SearchResults {
            hits: vec![
                hit(
                    HitKind::Member,
                    "Spin",
                    "Widget.Spin",
                    Some("Spin(Heading: SpinDirection) -> IDispatch*"),
                    Some("Spins the widget"),
                ),
                hit(HitKind::Type, "Widget", "Widget", None, None),
                hit(
                    HitKind::EnumValue,
                    "spinLeft",
                    "SpinDirection.spinLeft",
                    Some("spinLeft = 1"),
                    None,
                ),
                hit(
                    HitKind::Member,
                    "MaxGadgets",
                    "GadgetLimits.MaxGadgets",
                    Some("const MaxGadgets: int = 64"),
                    None,
                ),
            ],
            total: 7,
            offset: 0,
            limit: 4,
            all_terms: false,
        };
        assert_eq!(
            search("spin", &results),
            "7 hits for \"spin\" (showing 1-4):\n\
             No item holds every word; these hold some of them.\n\
             - member Widget.Spin(Heading: SpinDirection) -> IDispatch* — Spins the widget [FixtureLib]\n\
             - type Widget [FixtureLib]\n\
             - enum_value SpinDirection.spinLeft = 1 [FixtureLib]\n\
             - member GadgetLimits.MaxGadgets  const MaxGadgets: int = 64 [FixtureLib]\n\
             More hits: call again with offset=4.\n"
        );
        let mut topic =
            hit(HitKind::Topic, "Getting Started", "Getting Started's Guide", None, None);
        topic.library = None;
        topic.help_only = false;
        let results =
            SearchResults { hits: vec![topic], total: 1, offset: 0, limit: 20, all_terms: true };
        assert_eq!(
            search("started", &results),
            "1 hits for \"started\" (showing 1-1):\n- topic \"Getting Started\" (id: Getting Started's Guide)\n"
        );
        let none = SearchResults { hits: vec![], total: 0, offset: 0, limit: 20, all_terms: true };
        assert!(
            search("zzz", &none).starts_with("No hits for \"zzz\". Try fewer or shorter words")
        );
        let past = SearchResults { hits: vec![], total: 3, offset: 40, limit: 20, all_terms: true };
        assert_eq!(
            search("a", &past),
            "3 hits for \"a\", none at offset 40. Call again with a smaller offset."
        );
    }

    fn summary(name: &str, kind: MemberKind, sig: &str, declared_in: &str) -> MemberSummary {
        MemberSummary {
            name: name.to_owned(),
            kind,
            access: (kind == MemberKind::Property).then_some(Access::ReadOnly),
            signature: Some(sig.to_owned()),
            description: None,
            dispid: None,
            hidden: false,
            restricted: false,
            declared_in: declared_in.to_owned(),
        }
    }

    fn widget() -> TypeInfo {
        TypeInfo {
            library: "FixtureLib".to_owned(),
            name: "Widget".to_owned(),
            kind: TypeKind::Dispinterface,
            other_names: vec!["IWidget".to_owned()],
            uuid: None,
            base: None,
            alias_target: None,
            description: Some("Widget dispatch interface".to_owned()),
            remarks: None,
            attributes: TypeAttributes::default(),
            properties: vec![summary("Count", MemberKind::Property, "Count: long", "Widget")],
            methods: vec![
                summary("Rewind", MemberKind::Method, "Rewind()", "IWidget"),
                summary(
                    "Spin",
                    MemberKind::Method,
                    "Spin(Heading: SpinDirection) -> IDispatch*",
                    "Widget",
                ),
            ],
            events: vec![summary(
                "Wobbled",
                MemberKind::Event,
                "Wobbled(Amount: double)",
                "GadgetEvents",
            )],
            constants: vec![],
            enum_values: vec![],
            interfaces: vec![],
            implemented_by: vec!["WidgetClass".to_owned()],
            has_help: false,
        }
    }

    #[test]
    fn type_rendering_groups_and_pages() {
        let t = widget();
        assert_eq!(
            type_info(&t, &[], 0, 100, true),
            "dispinterface Widget [FixtureLib] — also answers as IWidget\n\
             Widget dispatch interface\n\
             (implemented by WidgetClass)\n\
             \n\
             Properties (1):\n\
             - Count: long [read-only]\n\
             \n\
             Methods (2):\n\
             - Rewind() (from IWidget)\n\
             - Spin(Heading: SpinDirection) -> IDispatch*\n\
             \n\
             Events (1):\n\
             - Wobbled(Amount: double) (from GadgetEvents)\n"
        );
        // Page 2 of size 2: the second method and the event, with the continuation note absent
        // because nothing follows.
        assert_eq!(
            type_info(&t, &[], 2, 2, true),
            "dispinterface Widget [FixtureLib] — also answers as IWidget\n\
             Widget dispatch interface\n\
             (implemented by WidgetClass)\n\
             \n\
             Methods (2):\n\
             - Spin(Heading: SpinDirection) -> IDispatch*\n\
             \n\
             Events (1):\n\
             - Wobbled(Amount: double) (from GadgetEvents)\n"
        );
        let page = type_info(&t, &[MemberGroup::Methods], 0, 1, false);
        assert!(page.contains(NO_HELP_LINE));
        assert!(page.ends_with(
            "\nMethods (2):\n- Rewind() (from IWidget)\n\nShowing member lines 1-1 of 2. More members: call again with offset=1.\n"
        ), "{page}");
        let none = type_info(&t, &[MemberGroup::Properties], 5, 10, true);
        assert!(none.ends_with("\n1 member lines, none at offset 5.\n"), "{none}");
    }

    #[test]
    fn candidates_list_libraries() {
        let mut a = widget();
        a.name = "Gizmo".to_owned();
        a.library = "GizmoLib".to_owned();
        a.description = Some("A gizmo that turns".to_owned());
        let mut b = a.clone();
        b.library = "OtherLib".to_owned();
        b.description = None;
        assert_eq!(
            type_candidates("gizmo", &[a, b]),
            "\"gizmo\" names 2 types. Call again with `library` set to one of:\n\
             - dispinterface Gizmo [GizmoLib] — A gizmo that turns\n\
             - dispinterface Gizmo [OtherLib]\n"
        );
    }

    #[test]
    fn member_rendering() {
        let m = MemberDetail {
            library: "GizmoLib".to_owned(),
            type_name: "Gizmo".to_owned(),
            declared_in: "Gizmo".to_owned(),
            name: "Turn".to_owned(),
            kind: MemberKind::Method,
            access: None,
            accessors: vec!["method".to_owned()],
            dispid: Some(4),
            signature: Some(
                "Turn(Turns: double, [Direction: TurnDirection = 1]) -> double".to_owned(),
            ),
            return_type: Some("double".to_owned()),
            params: vec![
                ParamInfo {
                    name: "Turns".to_owned(),
                    type_text: Some("double".to_owned()),
                    direction: Some(Direction::In),
                    optional: false,
                    default_value: None,
                    description: Some("How many turns.".to_owned()),
                },
                ParamInfo {
                    name: "Direction".to_owned(),
                    type_text: Some("TurnDirection".to_owned()),
                    direction: Some(Direction::In),
                    optional: true,
                    default_value: Some("1".to_owned()),
                    description: None,
                },
            ],
            other_help_params: vec![],
            hidden: false,
            restricted: false,
            vararg: false,
            description: Some("Turns the gizmo.".to_owned()),
            kind_line: None,
            returns: Some("The final angle.".to_owned()),
            remarks: Some("A locked gizmo stays put.".to_owned()),
            syntax: vec![],
            examples: vec![CodeSample {
                language: "csharp".to_owned(),
                code: "gizmo.Turn(2.0);\n".to_owned(),
            }],
            example_text: None,
            see_also: vec![SeeAlso { text: "Gizmo Object".to_owned(), target: None }],
            help_page: Some("GizmoHelp~Gizmo~Turn.html".to_owned()),
            help_only: false,
        };
        assert_eq!(
            member_detail(&m, true),
            "method Gizmo.Turn [GizmoLib]\n\
             Signature: Turn(Turns: double, [Direction: TurnDirection = 1]) -> double\n\
             (dispid 4)\n\
             Description: Turns the gizmo.\n\
             Parameters:\n\
             - Turns: double (in) — How many turns.\n\
             - Direction: TurnDirection (in, optional, default 1)\n\
             Returns: double — The final angle.\n\
             Remarks: A locked gizmo stays put.\n\
             Example 1 (csharp):\n\
             ```csharp\n\
             gizmo.Turn(2.0);\n\
             ```\n\
             See also: Gizmo Object\n"
        );
        let mut bare = m.clone();
        bare.help_page = None;
        assert!(member_detail(&bare, true).ends_with("(No help page documents this member.)\n"));
        assert!(member_detail(&bare, false).ends_with(&format!("{NO_HELP_LINE}\n")));
        let mut long = m;
        long.examples =
            vec![CodeSample { language: String::new(), code: "x".repeat(MAX_EXAMPLE_CHARS + 5) }];
        let text = member_detail(&long, true);
        assert!(text.contains(&format!(
            "Example 1 (code):\n```\n{}\n```\n(example cut at 4000 characters)\n",
            "x".repeat(MAX_EXAMPLE_CHARS)
        )));
    }

    #[test]
    fn enum_rendering() {
        let e = EnumInfo {
            library: "GizmoLib".to_owned(),
            name: "TurnDirection".to_owned(),
            description: Some("Ways to turn.".to_owned()),
            values: vec![
                EnumValueInfo {
                    name: "turnLeft".to_owned(),
                    value: Some(1),
                    description: Some("Port".to_owned()),
                },
                EnumValueInfo { name: "turnRight".to_owned(), value: Some(2), description: None },
            ],
            help_only: false,
        };
        assert_eq!(
            enums(std::slice::from_ref(&e), 1),
            "enum TurnDirection [GizmoLib] — Ways to turn.\n- turnLeft = 1 — Port\n(1 more values; raise `limit` to see them)\n"
        );
        let hits = vec![EnumValueHit {
            library: "FixtureLib".to_owned(),
            enum_name: "SpinDirection".to_owned(),
            name: "spinRight".to_owned(),
            value: 16,
            description: None,
        }];
        assert_eq!(
            enum_values("0x10", &hits, 50),
            "Enumeration constants matching \"0x10\":\n- SpinDirection.spinRight = 16 [FixtureLib]\n"
        );
        assert!(
            enum_values("nope", &[], 50)
                .starts_with("No enumeration constant is named or equal to \"nope\".")
        );
    }

    #[test]
    fn cap_cuts_at_a_line_and_closes_fences() {
        let short = "a\nb\n".to_owned();
        assert_eq!(cap(short.clone(), 100, "hint"), short);
        let text = format!("head\n```\n{}", "line\n".repeat(100));
        let capped = cap(text, 200, "Use offset.");
        assert!(capped.chars().count() <= 200, "{}", capped.chars().count());
        assert!(
            capped.ends_with("\n```\n[Result cut at about 200 characters. Use offset.]"),
            "{capped}"
        );
        assert!(capped.starts_with("head\n```\nline\n"));
        // No partial line before the closing fence.
        assert!(!capped.contains("lin\n"));
    }

    #[test]
    fn paging_helpers() {
        assert_eq!(clamp_page(None, None, 20, 50, 10_000), (0, 20));
        assert_eq!(clamp_page(Some(5), Some(0), 20, 50, 10_000), (5, 1));
        assert_eq!(clamp_page(Some(99_999), Some(999), 20, 50, 10_000), (10_000, 50));
        let text = "a\n```vb\nx\ny\n```\nb";
        assert_eq!(page_lines(text, 0, 3), ("a\n```vb\nx\n```\n".to_owned(), true, 6));
        assert_eq!(page_lines(text, 3, 3), ("```\ny\n```\nb\n".to_owned(), false, 6));
        assert_eq!(truncate_chars("héllo", 2), ("hé", true));
        assert_eq!(truncate_chars("hé", 2), ("hé", false));
    }

    #[test]
    fn toc_and_samples() {
        let items = vec![
            TocItem {
                index: 0,
                title: "Welcome".to_owned(),
                page: Some("Welcome.html".to_owned()),
                topic_id: None,
                has_children: false,
            },
            TocItem {
                index: 1,
                title: "Guide".to_owned(),
                page: None,
                topic_id: None,
                has_children: true,
            },
        ];
        assert_eq!(
            toc(None, &items, 0, 1),
            "Programmer's guide contents (top level):\n\
             - Welcome (page: Welcome.html)\n\
             More entries: call again with offset=1.\n\
             Open a topic with `id`, list an entry's children with `parent` (its title or id).\n"
        );
        let files = vec![
            SampleSummary {
                id: "cs/Fixture.Spinner/Program.cs".to_owned(),
                language: SampleLanguage::CSharp,
                project: "Fixture.Spinner".to_owned(),
                path: "Program.cs".to_owned(),
                lines: 12,
            },
            SampleSummary {
                id: "vb/Fixture.Spinner/Module1.vb".to_owned(),
                language: SampleLanguage::VisualBasic,
                project: "Fixture.Spinner".to_owned(),
                path: "Module1.vb".to_owned(),
                lines: 9,
            },
        ];
        assert_eq!(
            sample_projects(&files),
            "Sample projects (2):\n- Fixture.Spinner (csharp): 1 files\n- Fixture.Spinner (vbnet): 1 files\n\
             List a project's files with `sample` set to the project name.\n"
        );
        let mut with_programs = files.clone();
        for (path, language) in [
            ("Alpha/a.cpp", SampleLanguage::Cpp),
            ("Alpha/b.h", SampleLanguage::Cpp),
            ("Alpha/c.cs", SampleLanguage::CSharp),
            ("Beta/m.bas", SampleLanguage::VisualBasic6),
        ] {
            with_programs.push(SampleSummary {
                id: format!("programs/{path}"),
                language,
                project: path.split('/').next().unwrap().to_owned(),
                path: path.split('/').nth(1).unwrap().to_owned(),
                lines: 1,
            });
        }
        assert_eq!(
            sample_projects(&with_programs),
            "Sample projects (2):\n- Fixture.Spinner (csharp): 1 files\n- Fixture.Spinner (vbnet): 1 files\n\
             Sample programs (2 projects):\n- Alpha (cpp, csharp): 3 files\n- Beta (vb): 1 files\n\
             List a project's files with `sample` set to the project name.\n"
        );
        let s = Sample {
            id: "vb/P/M.vb".to_owned(),
            language: SampleLanguage::VisualBasic,
            project: "P".to_owned(),
            path: "M.vb".to_owned(),
            source: "one\ntwo\nthree\n".to_owned(),
        };
        assert_eq!(
            sample(&s, 1, 1),
            "Sample vb/P/M.vb (project P, file M.vb)\n```vbnet\ntwo\n```\n(Lines 2-2 of 3. More: call again with offset=2.)\n"
        );
    }
}
