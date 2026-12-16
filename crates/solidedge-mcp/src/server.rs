// SPDX-License-Identifier: MIT OR Apache-2.0
//! The MCP server: five read-only lookup tools over the local index, on the official `rmcp` SDK.
//!
//! # Opening the index
//!
//! The index is opened afresh for every tool call and closed when the call returns. On Windows a
//! file held open by SQLite cannot be replaced, and `index build` writes the new index next to the
//! old one and renames it over it; a server that kept the index open would make every rebuild
//! fail while it runs. Opening is cheap (a header check and a schema-version read). So the server
//! starts and answers `initialize` and `tools/list` without an index, picks up an index built
//! while it runs without a restart, and never blocks a rebuild. Whether the index has help is
//! remembered per file version (modification time and size), so it is counted once per build.
//!
//! # Results
//!
//! Tools return plain text sized for a model's context, capped at
//! [`MAX_RESULT_CHARS`](crate::render::MAX_RESULT_CHARS). A missing index gives a normal result
//! explaining how to build it; bad input (an over-long name, nothing to look up) and unreadable
//! indexes give `isError` results; the server keeps running in every case.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig};
use rmcp::{ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;

use se_index::db::{
    DbError, HitKind, Index, MAX_NAME_BYTES, MAX_OFFSET, MAX_QUERY_BYTES, SearchFilters,
};

use crate::render::{self, MAX_RESULT_CHARS, MemberGroup};

/// The server name announced in `initialize`.
pub const SERVER_NAME: &str = "solidedge-mcp";

/// The instructions announced in `initialize`.
pub const INSTRUCTIONS: &str = "\
Look up the Siemens Solid Edge automation (COM) API from a local index built from the user's own \
installation. All tools are read-only and answer from that index only.
How to use them together:
1. se_api_search first: find types, members, enums, enum values, guide topics and samples by \
name or words (e.g. \"widget spin\").
2. Then se_api_type for an object's members, se_api_member for one member's full signature, \
parameters, return type and (when the SDK help was added) remarks and examples, and se_api_enum \
for an enumeration's values or to find which constant has a given name or number.
3. se_api_guide for how-to topics from the programmer's guide and the sample programs.
Names are case-insensitive. When a name exists in several libraries, the tool lists them: call \
again with `library`. Long results are paged: follow the `offset` the result gives.";

/// The longest `value` accepted by `se_api_enum`.
const MAX_VALUE_BYTES: usize = MAX_NAME_BYTES;
/// Search page size: default and maximum.
const SEARCH_LIMIT: (usize, usize) = (20, 50);
/// `se_api_type` member lines per page: default and maximum.
const TYPE_LIMIT: (usize, usize) = (100, 300);
/// `se_api_enum` values or hits: default and maximum.
const ENUM_LIMIT: (usize, usize) = (200, 500);
/// `se_api_guide` lines (topic, sample) or entries (lists) per page: default and maximum.
const GUIDE_LIMIT: (usize, usize) = (200, 600);

/// What `se_api_search` may be narrowed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SearchKind {
    /// Interfaces, classes, records, aliases, modules.
    Type,
    /// Methods, properties, events, module constants.
    Member,
    /// Enumerations.
    Enum,
    /// Single enumeration constants.
    EnumValue,
    /// Programmer's-guide topics (needs the SDK help).
    Topic,
    /// Sample source files (needs the SDK samples).
    Sample,
}

impl SearchKind {
    fn hit_kind(self) -> HitKind {
        match self {
            Self::Type => HitKind::Type,
            Self::Member => HitKind::Member,
            Self::Enum => HitKind::Enum,
            Self::EnumValue => HitKind::EnumValue,
            Self::Topic => HitKind::Topic,
            Self::Sample => HitKind::Sample,
        }
    }
}

/// The member groups `se_api_type` may be narrowed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemberGroupArg {
    /// Properties.
    Properties,
    /// Methods.
    Methods,
    /// Events.
    Events,
}

/// Input of `se_api_search`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct SearchArgs {
    /// Words or a name to look for, e.g. "Widget", "Widget.Spin" or "spin direction". Each word
    /// also matches as a prefix; case does not matter.
    #[schemars(length(max = 1024))]
    pub query: String,
    /// Only hits from this library (type-library name).
    #[schemars(length(max = 256))]
    pub library: Option<String>,
    /// Only hits of these kinds.
    pub kinds: Option<Vec<SearchKind>>,
    /// Hits per page (default 20, at most 50).
    #[schemars(range(min = 1, max = 50))]
    pub limit: Option<u32>,
    /// Hits to skip, for the next page (as given by the previous result).
    pub offset: Option<u32>,
}

/// Input of `se_api_type`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct TypeArgs {
    /// The type (interface, class, enumeration...) name, e.g. "Widget".
    #[schemars(length(max = 256))]
    pub name: String,
    /// The library, when the name exists in several.
    #[schemars(length(max = 256))]
    pub library: Option<String>,
    /// Only these member groups (default: all, plus constants, values and class interfaces).
    pub members: Option<Vec<MemberGroupArg>>,
    /// Member lines per page (default 100, at most 300).
    #[schemars(range(min = 1, max = 300))]
    pub limit: Option<u32>,
    /// Member lines to skip, for the next page.
    pub offset: Option<u32>,
}

/// Input of `se_api_member`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct MemberArgs {
    /// The type the member belongs to, e.g. "Widget".
    #[schemars(length(max = 256))]
    #[serde(rename = "type")]
    pub type_name: String,
    /// The member name, e.g. "Spin".
    #[schemars(length(max = 256))]
    pub member: String,
    /// The library, when the type exists in several.
    #[schemars(length(max = 256))]
    pub library: Option<String>,
}

/// Input of `se_api_enum`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct EnumArgs {
    /// The enumeration name, e.g. "SpinDirection".
    #[schemars(length(max = 256))]
    pub name: Option<String>,
    /// A constant name (e.g. "spinLeft") or a number (decimal, 0x or &H hex): finds the
    /// matching constants across enumerations, or within `name` when both are given.
    #[schemars(length(max = 256))]
    pub value: Option<String>,
    /// The library, when the enumeration exists in several.
    #[schemars(length(max = 256))]
    pub library: Option<String>,
    /// Values or matches to show (default 200, at most 500).
    #[schemars(range(min = 1, max = 500))]
    pub limit: Option<u32>,
}

/// Input of `se_api_guide`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct GuideArgs {
    /// A topic id (as listed by the contents or search), to read the topic.
    #[schemars(length(max = 256))]
    pub id: Option<String>,
    /// A topic title, to read the topic.
    #[schemars(length(max = 256))]
    pub title: Option<String>,
    /// A contents entry (title or topic id), to list its children.
    #[schemars(length(max = 256))]
    pub parent: Option<String>,
    /// A sample file id (e.g. "cs/Project/Program.cs") to read it, or a project name to list its
    /// files.
    #[schemars(length(max = 256))]
    pub sample: Option<String>,
    /// Lines (topics, samples) or entries (lists) per page (default 200, at most 600).
    #[schemars(range(min = 1, max = 600))]
    pub limit: Option<u32>,
    /// Lines or entries to skip, for the next page.
    pub offset: Option<u32>,
}

/// The index file's version, to tell when it was rebuilt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    modified: Option<SystemTime>,
    len: u64,
}

/// What a tool call returns before rendering: text, or a tool-level error.
type Answer = Result<String, String>;

/// The MCP server.
#[derive(Debug, Clone)]
pub struct SolidEdgeServer {
    index: PathBuf,
    build_command: String,
    help_cache: Arc<Mutex<Option<(Stamp, bool)>>>,
    tool_router: ToolRouter<Self>,
}

fn text_result(text: String, hint: &str) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(render::cap(text, MAX_RESULT_CHARS, hint))])
}

fn error_result(text: String) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(text)])
}

/// Check one string argument against its cap.
fn check(what: &str, text: &str, limit: usize) -> Result<(), String> {
    if text.len() > limit {
        return Err(format!(
            "`{what}` is {} bytes long, over the {limit}-byte limit; shorten it.",
            text.len()
        ));
    }
    Ok(())
}

fn check_opt(what: &str, text: Option<&String>, limit: usize) -> Result<(), String> {
    text.map_or(Ok(()), |t| check(what, t, limit))
}

/// A blank optional argument counts as absent.
fn given(text: Option<&String>) -> Option<&str> {
    text.map(|t| t.trim()).filter(|t| !t.is_empty())
}

#[tool_router]
impl SolidEdgeServer {
    /// A server answering from the index at `index`; `build_command` is the command that builds
    /// it, quoted to the model when the index is missing.
    #[must_use]
    pub fn new(index: PathBuf, build_command: String) -> Self {
        Self { index, build_command, help_cache: Arc::default(), tool_router: Self::tool_router() }
    }

    /// Open the index and run `f`; the missing-index message when there is none.
    fn with_index(&self, f: impl FnOnce(&Index, bool) -> Answer, hint: &str) -> CallToolResult {
        let index = match Index::open(&self.index) {
            Ok(index) => index,
            Err(DbError::Missing { .. }) => {
                return text_result(render::missing_index(&self.build_command), "");
            }
            Err(DbError::NotAnIndex { .. }) => {
                return error_result(format!(
                    "The index file is not an index built by this tool. Rebuild it with: {}",
                    self.build_command
                ));
            }
            Err(DbError::SchemaMismatch { found, expected, .. }) => {
                let found = found.map_or_else(|| "unknown".to_owned(), |v| v.to_string());
                return error_result(format!(
                    "The index was built by another version (schema {found}; this server reads \
                     {expected}). Rebuild it with: {}",
                    self.build_command
                ));
            }
            Err(err) => return error_result(format!("Reading the index failed: {err}")),
        };
        let has_help = self.has_help(&index);
        match f(&index, has_help) {
            Ok(text) => text_result(text, hint),
            Err(message) => error_result(message),
        }
    }

    /// Whether the index holds any help, remembered per file version.
    fn has_help(&self, index: &Index) -> bool {
        let stamp = std::fs::metadata(&self.index)
            .ok()
            .map(|m| Stamp { modified: m.modified().ok(), len: m.len() });
        let Ok(mut cache) = self.help_cache.lock() else {
            return index.stats().is_ok_and(|s| s.has_help);
        };
        if let (Some(stamp), Some((cached, has))) = (stamp, *cache)
            && stamp == cached
        {
            return has;
        }
        let has = index.stats().is_ok_and(|s| s.has_help);
        if let Some(stamp) = stamp {
            *cache = Some((stamp, has));
        }
        has
    }

    /// Search the Solid Edge API index by name or words: types, members, enumerations, enum
    /// values, guide topics and samples. Start here, then open a hit with se_api_type,
    /// se_api_member, se_api_enum or se_api_guide. Ranking: exact names first, then name
    /// prefixes, then text relevance.
    #[tool(annotations(
        title = "Search the Solid Edge API",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub fn se_api_search(&self, Parameters(args): Parameters<SearchArgs>) -> CallToolResult {
        if let Err(e) = check("query", &args.query, MAX_QUERY_BYTES)
            .and_then(|()| check_opt("library", args.library.as_ref(), MAX_NAME_BYTES))
        {
            return error_result(e);
        }
        if args.query.trim().is_empty() {
            return error_result("`query` is empty: give a name or some words.".to_owned());
        }
        let (offset, limit) =
            render::clamp_page(args.offset, args.limit, SEARCH_LIMIT.0, SEARCH_LIMIT.1, MAX_OFFSET);
        let mut kinds: Vec<HitKind> =
            args.kinds.unwrap_or_default().into_iter().map(SearchKind::hit_kind).collect();
        kinds.dedup();
        let filters =
            SearchFilters { library: given(args.library.as_ref()).map(str::to_owned), kinds };
        self.with_index(
            |index, _| {
                index
                    .search(&args.query, &filters, limit, offset)
                    .map(|r| render::search(args.query.trim(), &r))
                    .map_err(|e| e.to_string())
            },
            "Use a smaller `limit`.",
        )
    }

    /// One type of the Solid Edge API with its members: kind, library, twin names, description,
    /// then properties, methods and events with compact signatures and one-line descriptions
    /// (plus constants, enumeration values or class interfaces). Large types are paged with
    /// `offset`.
    #[tool(annotations(
        title = "Show a Solid Edge API type",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub fn se_api_type(&self, Parameters(args): Parameters<TypeArgs>) -> CallToolResult {
        if let Err(e) = check("name", &args.name, MAX_NAME_BYTES)
            .and_then(|()| check_opt("library", args.library.as_ref(), MAX_NAME_BYTES))
        {
            return error_result(e);
        }
        let name = args.name.trim().to_owned();
        if name.is_empty() {
            return error_result("`name` is empty: give a type name.".to_owned());
        }
        let (offset, limit) =
            render::clamp_page(args.offset, args.limit, TYPE_LIMIT.0, TYPE_LIMIT.1, MAX_OFFSET);
        let mut groups: Vec<MemberGroup> = Vec::new();
        for g in args.members.unwrap_or_default() {
            let g = match g {
                MemberGroupArg::Properties => MemberGroup::Properties,
                MemberGroupArg::Methods => MemberGroup::Methods,
                MemberGroupArg::Events => MemberGroup::Events,
            };
            if !groups.contains(&g) {
                groups.push(g);
            }
        }
        let library = given(args.library.as_ref()).map(str::to_owned);
        self.with_index(
            |index, has_help| {
                let found =
                    index.type_by_name(&name, library.as_deref()).map_err(|e| e.to_string())?;
                Ok(match found.as_slice() {
                    [] => format!(
                        "No type named \"{name}\"{}. Use se_api_search to find the right name.",
                        library.as_deref().map(|l| format!(" in {l}")).unwrap_or_default()
                    ),
                    [one] => render::type_info(one, &groups, offset, limit, has_help),
                    many => render::type_candidates(&name, many),
                })
            },
            "Use `offset` and `limit`, or narrow `members`.",
        )
    }

    /// Everything about one member of a Solid Edge API type: signature, dispatch id, access,
    /// parameters (type, direction, optional/default, description), return type, description
    /// and, when the SDK help was added, remarks, examples and see-also links.
    #[tool(annotations(
        title = "Show a Solid Edge API member",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub fn se_api_member(&self, Parameters(args): Parameters<MemberArgs>) -> CallToolResult {
        if let Err(e) = check("type", &args.type_name, MAX_NAME_BYTES)
            .and_then(|()| check("member", &args.member, MAX_NAME_BYTES))
            .and_then(|()| check_opt("library", args.library.as_ref(), MAX_NAME_BYTES))
        {
            return error_result(e);
        }
        let type_name = args.type_name.trim().to_owned();
        let member = args.member.trim().to_owned();
        if type_name.is_empty() || member.is_empty() {
            return error_result("Give both `type` and `member`.".to_owned());
        }
        let library = given(args.library.as_ref()).map(str::to_owned);
        self.with_index(
            |index, has_help| {
                let found = index
                    .member(&type_name, &member, library.as_deref())
                    .map_err(|e| e.to_string())?;
                Ok(match found.as_slice() {
                    [one] => render::member_detail(one, has_help),
                    [] => {
                        let types = index
                            .type_by_name(&type_name, library.as_deref())
                            .map_err(|e| e.to_string())?;
                        if types.is_empty() {
                            format!("No type named \"{type_name}\". Use se_api_search to find it.")
                        } else {
                            format!(
                                "\"{type_name}\" has no member \"{member}\". Use se_api_type to \
                                 list its members, or se_api_search for the member name."
                            )
                        }
                    }
                    many => render::member_candidates(&type_name, &member, many),
                })
            },
            "The examples were cut; ask for a narrower member.",
        )
    }

    /// A Solid Edge API enumeration with every value (name = number, description), or, given
    /// `value` (a constant name or a number), the matching constants across enumerations.
    #[tool(annotations(
        title = "Show a Solid Edge API enumeration",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub fn se_api_enum(&self, Parameters(args): Parameters<EnumArgs>) -> CallToolResult {
        if let Err(e) = check_opt("name", args.name.as_ref(), MAX_NAME_BYTES)
            .and_then(|()| check_opt("value", args.value.as_ref(), MAX_VALUE_BYTES))
            .and_then(|()| check_opt("library", args.library.as_ref(), MAX_NAME_BYTES))
        {
            return error_result(e);
        }
        let (_, limit) = render::clamp_page(None, args.limit, ENUM_LIMIT.0, ENUM_LIMIT.1, 0);
        let name = given(args.name.as_ref()).map(str::to_owned);
        let value = given(args.value.as_ref()).map(str::to_owned);
        let library = given(args.library.as_ref()).map(str::to_owned);
        if name.is_none() && value.is_none() {
            return error_result(
                "Give `name` (an enumeration) or `value` (a constant name or number).".to_owned(),
            );
        }
        self.with_index(
            |index, _| match (&name, &value) {
                (Some(name), value) => {
                    let mut found =
                        index.enum_by_name(name, library.as_deref()).map_err(|e| e.to_string())?;
                    if found.is_empty() {
                        return Ok(format!(
                            "No enumeration named \"{name}\". Use se_api_search with kinds \
                             [\"enum\"] to find it."
                        ));
                    }
                    if let Some(value) = value {
                        let number = parse_number(value);
                        for e in &mut found {
                            e.values.retain(|v| {
                                v.name.eq_ignore_ascii_case(value)
                                    || (number.is_some() && v.value == number)
                            });
                        }
                    }
                    Ok(render::enums(&found, limit))
                }
                (None, Some(value)) => index
                    .enum_value_lookup(value, limit)
                    .map(|hits| render::enum_values(value, &hits, limit))
                    .map_err(|e| e.to_string()),
                (None, None) => Err("Give `name` or `value`.".to_owned()),
            },
            "Use a smaller `limit`.",
        )
    }

    /// The programmer's guide and sample programs from the optional Solid Edge SDK. No
    /// arguments: the top of the contents. `parent`: an entry's children. `id` or `title`: a
    /// topic's text with code. `sample`: a sample file by id, or a project's file list. Long
    /// texts are paged by lines with `offset`.
    #[tool(annotations(
        title = "Read the Solid Edge programmer's guide and samples",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub fn se_api_guide(&self, Parameters(args): Parameters<GuideArgs>) -> CallToolResult {
        for (what, value) in [
            ("id", args.id.as_ref()),
            ("title", args.title.as_ref()),
            ("parent", args.parent.as_ref()),
            ("sample", args.sample.as_ref()),
        ] {
            if let Err(e) = check_opt(what, value, MAX_NAME_BYTES) {
                return error_result(e);
            }
        }
        let (offset, limit) =
            render::clamp_page(args.offset, args.limit, GUIDE_LIMIT.0, GUIDE_LIMIT.1, MAX_OFFSET);
        let topic = given(args.id.as_ref()).or(given(args.title.as_ref())).map(str::to_owned);
        let parent = given(args.parent.as_ref()).map(str::to_owned);
        let sample = given(args.sample.as_ref()).map(str::to_owned);
        self.with_index(
            |index, has_help| {
                if !has_help {
                    return Ok(render::NO_GUIDE.to_owned());
                }
                let e = |e: DbError| e.to_string();
                if let Some(id) = &sample {
                    if let Some(s) = index.sample(id).map_err(e)? {
                        return Ok(render::sample(&s, offset, limit));
                    }
                    let files = index.list_samples(Some(id)).map_err(e)?;
                    if files.is_empty() {
                        return Ok(format!(
                            "No sample file or project \"{id}\". Call se_api_guide with no \
                             arguments to see the sample projects."
                        ));
                    }
                    return Ok(render::sample_list(
                        &format!("Sample project {id}"),
                        &files,
                        offset,
                        limit,
                    ));
                }
                if let Some(id) = &topic {
                    return Ok(match index.topic(id).map_err(e)? {
                        Some(t) => render::topic(&t, offset, limit),
                        None => format!(
                            "No topic \"{id}\". Use se_api_search with kinds [\"topic\"], or \
                             browse the contents with no arguments."
                        ),
                    });
                }
                if let Some(p) = &parent {
                    return Ok(match index.list_topics(Some(p)).map_err(e)? {
                        Some(items) => render::toc(Some(p), &items, offset, limit),
                        None => format!(
                            "No contents entry \"{p}\". Call with no arguments for the top level."
                        ),
                    });
                }
                let mut out = match index.list_topics(None).map_err(e)? {
                    Some(items) if !items.is_empty() => render::toc(None, &items, offset, limit),
                    _ => "This index has no table of contents; find topics with se_api_search \
                          and kinds [\"topic\"].\n"
                        .to_owned(),
                };
                let files = index.list_samples(None).map_err(e)?;
                out.push('\n');
                if files.is_empty() {
                    out.push_str("No sample programs are in this index.\n");
                } else {
                    out.push_str(&render::sample_projects(&files));
                }
                Ok(out)
            },
            "Use `offset` to read on.",
        )
    }
}

/// A number as `se_api_enum` accepts it: decimal, `0x` / `&H` hexadecimal, optionally negative.
/// Hex values from `0x80000000` to `0xFFFFFFFF` read as negative 32-bit numbers, as stored.
fn parse_number(text: &str) -> Option<i64> {
    let text = text.trim();
    let (negative, body) = match text.strip_prefix('-') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, text),
    };
    let hex = ["0x", "0X", "&H", "&h"].iter().find_map(|p| body.strip_prefix(p));
    let value = match hex {
        Some(digits) => {
            let raw = u32::from_str_radix(digits, 16).ok()?;
            i64::from(i32::from_ne_bytes(raw.to_ne_bytes()))
        }
        None if !body.is_empty() && body.chars().all(|c| c.is_ascii_digit()) => {
            body.parse::<i64>().ok()?
        }
        None => return None,
    };
    if negative { value.checked_neg() } else { Some(value) }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for SolidEdgeServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(SERVER_NAME, env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }
}

/// Run the MCP server on stdin/stdout until the client disconnects.
///
/// # Errors
///
/// A message when the runtime cannot start or the protocol start-up fails.
pub fn serve_stdio(index: PathBuf, build_command: String) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start the async runtime: {e}"))?;
    runtime.block_on(async move {
        let server = SolidEdgeServer::new(index, build_command);
        let running = server
            .serve(rmcp::transport::stdio())
            .await
            .map_err(|e| format!("the MCP session did not start: {e}"))?;
        running.waiting().await.map_err(|e| format!("the MCP session failed: {e}"))?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(parse_number("16"), Some(16));
        assert_eq!(parse_number("0x10"), Some(16));
        assert_eq!(parse_number("&HFFFFFFFE"), Some(-2));
        assert_eq!(parse_number(" -1 "), Some(-1));
        assert_eq!(parse_number("spinLeft"), None);
        assert_eq!(parse_number("0x1FFFFFFFF"), None);
    }

    #[test]
    fn caps_are_checked() {
        assert_eq!(check("name", "abc", 3), Ok(()));
        assert_eq!(
            check("name", "abcd", 3),
            Err("`name` is 4 bytes long, over the 3-byte limit; shorten it.".to_owned())
        );
        assert_eq!(given(Some(&"  ".to_owned())), None);
        assert_eq!(given(Some(&" Lib ".to_owned())), Some("Lib"));
    }
}
