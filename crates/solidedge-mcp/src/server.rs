// SPDX-License-Identifier: MIT OR Apache-2.0
//! The MCP server on the official `rmcp` SDK: five read-only lookup tools over the local index,
//! `se_sdk_status` (read-only), `se_update_status` (read-only; asks the project's release
//! feed, [`crate::update`]), `se_sdk_install` (writes the SDK home; `engineer` and `full`
//! mode only), and nine read-only live tools over a [`Backend`]: `se_status`, `se_documents`,
//! `se_document`, `se_properties`, `se_variables`, `se_occurrences`, `se_bom`, `se_selection`
//! and `se_features`. `se_links` (read-only) reads the links between files on disk through
//! Design Manager; `se_links_repoint` changes them (`full` mode only). `se_get`, `se_call` and
//! `se_release` reach any indexed member by name, checked against the index and the target's
//! live type first; the mode decides which methods `se_call` runs (`backend::generic::policy`).
//! `se_items` lists a collection in one call, checked the same way.
//! `se_data_files` (read-only) checks the files Solid Edge reads: its configured locations, the
//! hole database workbooks and the material libraries ([`crate::live::data_files`]).
//! `se_set` writes one property the same way (`full` mode only).
//! `se_open`, `se_save` and `se_close` open, save and close documents the session holds, and
//! `se_export` writes a copy of one in another format (`engineer` and `full` mode only).
//! Every tool that is not read-only runs inside the alerts guard ([`crate::alerts`]) and the
//! audit log ([`crate::audit`]); `se_open`, `se_call`
//! and `se_set` take `alerts: "off"`.
//!
//! # Permission mode
//!
//! In `readonly` mode (the default, [`crate::mode`]) `se_sdk_install` and the document tools
//! are removed from the tool router, so they are neither listed nor callable (a call is "tool
//! not found"). rmcp 3.15's `ToolRouter::remove_route` does this; `disable_route` would too,
//! but keeps a marker.
//!
//! # Blocking work
//!
//! rmcp calls a synchronous `#[tool]` function inline on the runtime thread (its
//! `SyncMethodAdapter` evaluates the function before returning a ready future), and this server
//! runs a single-threaded runtime, so a long synchronous call would stall every other message.
//! The lookups take milliseconds and stay synchronous; `se_sdk_install`, which unpacks archives
//! for several seconds, is async and runs the install on tokio's blocking pool
//! (`spawn_blocking`). The live tools are async for the same reason: a call to Solid Edge can
//! take up to its timeout per round trip (`SE_MCP_TIMEOUT_MS`), so the backend runs on the
//! blocking pool and the runtime keeps answering other requests (tested).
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

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig};
use rmcp::{ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;

use se_index::db::{
    DbError, HitKind, Index, MAX_NAME_BYTES, MAX_OFFSET, MAX_QUERY_BYTES, MAX_SAMPLE_ID_BYTES,
    SearchFilters,
};

use crate::alerts::{self, AlertsState};
use crate::audit::{self, AuditSetting};
use crate::backend::generic::CallKind;
use crate::backend::{self, Backend, BackendError, ComBackend, DialogInfo, ListOptions};
use crate::live::{self, IndexState, ServerFacts};
use crate::mode::Mode;
use crate::paths;
use crate::render::{self, MAX_RESULT_CHARS, MemberGroup};
use crate::sdk::{self, Audience, InstallTarget, SdkView};
use crate::update::{UpdateStatus, UpdateStatusArgs};

/// The server name announced in `initialize`.
pub const SERVER_NAME: &str = "solidedge-mcp";

/// The instructions announced in `initialize`.
pub const INSTRUCTIONS: &str = "\
Look up the Siemens Solid Edge automation (COM) API from a local index built from the user's own \
installation. The se_api_* tools are read-only and answer from that index only.
How to use them together:
1. se_api_search first: find types, members, enums, enum values, guide topics and samples by \
name or words (e.g. \"widget spin\").
2. Then se_api_type for an object's members, se_api_member for one member's full signature, \
parameters, return type and (when the SDK help was added) remarks and examples, and se_api_enum \
for an enumeration's values or to find which constant has a given name or number.
3. se_api_guide for how-to topics from the programmer's guide and the sample programs.
Names are case-insensitive. When a name exists in several libraries, the tool lists them: call \
again with `library`. Long results are paged: follow the `offset` the result gives.
4. se_sdk_status says where the optional Solid Edge SDK is and what is missing (remarks, examples, \
guides and samples come from it). se_sdk_install (only when the server runs with \
SE_MCP_MODE=engineer or full) sets it up from archives or folders the user downloaded and names \
by absolute path; the user then runs `solidedge-mcp index build`.
5. se_status, se_documents and se_document read the running Solid Edge (they never start it and \
never change anything): whether it runs, its version, the open documents, and one document with \
its full path.
6. se_properties (a document's file properties, by property set) and se_variables (the variable \
table of a part, sheet metal or assembly document) read one open document, the active one by \
default; they change nothing.
7. se_occurrences shows an assembly's occurrence tree (`depth` levels, `from` to go on) and se_bom \
its bill of materials (one row per file, quantities multiplied down the levels); both read the \
active document unless `document` names another, and change nothing.
8. se_selection shows what is selected in a document, and se_features the feature list of a part \
or sheet metal document in tree order with its flags; both read the active document unless \
`document` names another, and change nothing.
9. se_drives shows what drives what among the variables and dimensions of all open documents: \
loops first (a loop across files is an error Solid Edge does not report), inputs and warnings; \
with `name` the trees of one entry, with `formula` too a check for a loop before sending it. It \
changes nothing.
10. se_links shows the links between Solid Edge files on disk (file by absolute path, `folder` to \
mark links that lead outside it), read through Design Manager without opening anything in Solid \
Edge; it changes nothing. se_links_repoint (only with SE_MCP_MODE=full) points links at other \
files; it is a dry run unless `apply` is true.
11. se_get reads a property and se_call calls a method by name on \"application\", \
\"active_document\" or an object handle they returned, after a check against this index; object \
results are kept as handles (at most 64; se_release gives them back). se_call runs only Item \
unless SE_MCP_MODE=full. For an output parameter of a method give {\"out\": true} (an in out one \
also takes a start value); its value comes back under `Outputs:` by the parameter's name. An \
array of objects takes an array of handles ([{\"handle\": \"obj-...\"}, ...]). \
se_items lists a collection (a type with Count and Item) in one call: each item's type and Name \
(or other plain `properties`), 20 at a time from `start`; items are kept only with `keep`.
12. se_open opens a Solid Edge file by absolute path and returns an id (doc-1, ...); se_save saves \
such a document (or saves it as a new file) and se_close closes it (only with SE_MCP_MODE=engineer \
or full). A file already open in Solid Edge that this session did not open is not taken over. \
se_export writes a copy of such a document to a new file as STEP, Parasolid, IGES, STL, JT, PDF, \
DXF or DWG, by the file's extension and the document's kind; pictures come from se_view.
13. se_set (only with SE_MCP_MODE=full) writes one property by name on the same targets as se_get, \
after a check against this index: the value must have the property's declared type (Solid Edge \
would convert it otherwise). It reads the property before and after and says whether the value \
took; dry_run: true writes nothing. It never writes properties of the application object, nor \
Dirty, ReadOnly or DisplayAlerts. \
14. Solid Edge's question dialogs (alerts) stay on. se_open, se_call and se_set take \
alerts: \"off\" \
to turn them off for that one call (opening a sub-assembly then does not ask whether to open its \
parent); they are turned back on when it ends. Every write call checks them at its start and end \
and turns them back on if they were left off, and says so; se_status shows them.
15. se_update_status says whether a newer solidedge-mcp release exists (it asks the project's \
releases on GitHub; a result is kept for an hour, a failed check for five minutes). The server never updates itself: the user runs \
`solidedge-mcp update install`.
16. se_data_files checks the files the running Solid Edge reads (`check`: locations, holes, \
materials or all): each configured location with whether it is local or on a network drive and \
whether it is there, the hole database workbooks (sheets, columns such as Pitch, empty cells) and \
the material libraries (materials without a density). It changes nothing and repairs nothing.";

/// The most sources one `se_sdk_install` call takes.
pub const MAX_INSTALL_SOURCES: usize = 16;
/// The longest source path `se_sdk_install` takes, in bytes.
pub const MAX_SOURCE_PATH_BYTES: usize = 4096;
/// The name of the install tool, removed from the router in `readonly` mode.
pub const INSTALL_TOOL: &str = "se_sdk_install";
/// The modeling tools, removed from the router unless the mode is `full`.
pub const MODELING_TOOLS: [&str; 13] = [
    "se_part_new",
    "se_plane",
    "se_sketch",
    "se_extrude",
    "se_revolve",
    "se_cut_extrude",
    "se_cut_revolve",
    "se_hole",
    "se_sweep",
    "se_view",
    "se_variable_set",
    "se_feature_suppress",
    "se_drawing",
];

/// The tools that open, save, close and export documents, removed from the router in
/// `readonly` mode.
pub const DOCUMENT_TOOLS: [&str; 4] = ["se_open", "se_save", "se_close", "se_export"];

/// The tool that changes links between files on disk, removed from the router unless the mode
/// is `full`.
pub const LINKS_REPOINT_TOOL: &str = "se_links_repoint";

/// The tool that writes a property by name, removed from the router unless the mode is `full`.
pub const SET_TOOL: &str = "se_set";

/// `se_documents` documents per call: default and maximum; `se_document` searches up to the
/// maximum.
pub const DOCUMENT_LIMIT: (usize, usize) = (200, 1000);
/// The longest `name` `se_document` takes, in bytes (a full path may be long).
pub const MAX_DOCUMENT_NAME_BYTES: usize = 2048;
/// How many live tool calls may wait while another one reads Solid Edge. Live calls run one at
/// a time (Solid Edge answers one call at a time anyway); a waiting call gives up after the
/// backend's call timeout, and one beyond these is answered at once that Solid Edge is busy, so
/// overlapping requests never pile up on the blocking pool.
pub const MAX_LIVE_WAITERS: usize = 2;

/// Admission to the backend: one live call runs, at most [`MAX_LIVE_WAITERS`] wait.
#[derive(Debug)]
struct LiveGate {
    running: Arc<tokio::sync::Semaphore>,
    waiting: AtomicUsize,
}

impl Default for LiveGate {
    fn default() -> Self {
        Self { running: Arc::new(tokio::sync::Semaphore::new(1)), waiting: AtomicUsize::new(0) }
    }
}

/// A place among the waiters, given back when dropped (also when the request is cancelled).
struct WaitSlot<'a>(&'a AtomicUsize);

impl Drop for WaitSlot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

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

/// Input of `se_status`: none.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct StatusArgs {}

/// Input of `se_documents`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct DocumentsArgs {
    /// The most documents to list (default 200, at most 1000).
    #[schemars(range(min = 1, max = 1000))]
    pub limit: Option<u32>,
    /// The first document to list, 0-based (default 0); the answer says which offset gets the
    /// next ones.
    pub offset: Option<u32>,
}

/// Input of `se_document`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct DocumentArgs {
    /// The document's name as se_documents lists it (whole, ignoring case), or its full path;
    /// leave it out for the active document.
    #[schemars(length(max = 2048))]
    pub name: Option<String>,
}

/// Input of `se_sdk_status`: none.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct SdkStatusArgs {}

/// Input of `se_properties`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct PropertiesArgs {
    /// The document's name as se_documents lists it (whole, ignoring case), or its full path;
    /// leave it out for the active document.
    #[schemars(length(max = 2048))]
    pub document: Option<String>,
    /// A property set's name (whole, ignoring case) to list its properties; leave it out to
    /// list the property sets.
    #[schemars(length(max = 256))]
    pub set: Option<String>,
    /// The most property sets or properties to list (default 100, at most 500).
    #[schemars(range(min = 1, max = 500))]
    pub limit: Option<u32>,
    /// The first one to list, 0-based (default 0); the answer says which offset gets the next.
    pub offset: Option<u32>,
}

/// Input of `se_variables`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct VariablesArgs {
    /// The document's name as se_documents lists it (whole, ignoring case), or its full path;
    /// leave it out for the active document.
    #[schemars(length(max = 2048))]
    pub document: Option<String>,
    /// Only entries whose name contains this text, ignoring case (the first 2000 entries are
    /// searched).
    #[schemars(length(max = 256))]
    pub filter: Option<String>,
    /// The most entries to list (default 100, at most 500).
    #[schemars(range(min = 1, max = 500))]
    pub limit: Option<u32>,
    /// The first entry to list, 0-based (default 0; among the matches with `filter`); the
    /// answer says which offset gets the next.
    pub offset: Option<u32>,
}

/// Input of `se_sdk_install`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct SdkInstallArgs {
    /// Absolute paths the user gave: the downloaded SDK archive and/or sample-programs archive,
    /// extracted folders of them, or the SDK help file. Only these paths are read.
    #[schemars(length(min = 1, max = 16))]
    pub sources: Vec<String>,
    /// Replace parts already in the SDK home (default: keep them and report them as skipped).
    pub replace: Option<bool>,
}

/// Where the SDK tools look and install, resolved when the server starts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SdkSettings {
    /// `SE_MCP_SDK`, when set: looked at first, and the home `se_sdk_install` installs into.
    pub explicit: Option<PathBuf>,
    /// The installation root (`SE_MCP_INSTALL` or the registry), when known.
    pub install_root: Option<PathBuf>,
    /// Whether `install_root` came from `SE_MCP_INSTALL` (else from the registry), so the
    /// suggested `index build` says the variable must stay set.
    pub install_from_env: bool,
    /// The per-user SDK home, when the data folder is known.
    pub user_home: Option<PathBuf>,
}

impl SdkSettings {
    /// Where the installation root came from: `SE_MCP_INSTALL` or the registry.
    fn install_origin(&self) -> paths::Origin {
        if self.install_from_env { paths::Origin::Env } else { paths::Origin::Default }
    }
}

/// How the server is set up.
#[derive(Debug, Clone)]
pub struct ServerOptions {
    /// The index file.
    pub index: PathBuf,
    /// The command that builds it, quoted when it is missing.
    pub build_command: String,
    /// The permission mode.
    pub mode: Mode,
    /// Where the SDK is.
    pub sdk: SdkSettings,
    /// Where calls of the tools that are not read-only are recorded ([`crate::audit`]).
    pub audit: AuditSetting,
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
    mode: Mode,
    backend: Arc<dyn Backend>,
    live_gate: Arc<LiveGate>,
    sdk: Arc<SdkSettings>,
    help_cache: Arc<Mutex<Option<(Stamp, bool)>>>,
    audit_folder: Option<PathBuf>,
    alerts: Option<Arc<AlertsState>>,
    update: Arc<UpdateStatus>,
    data_disk: live::data_files::Disk,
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
    /// A `readonly` server answering from the index at `index`, with no SDK location configured
    /// and no audit log (for tests); `build_command` is the command that builds it, quoted to the
    /// model when the index is missing.
    #[must_use]
    pub fn new(index: PathBuf, build_command: String) -> Self {
        Self::with_options(ServerOptions {
            index,
            build_command,
            mode: Mode::ReadOnly,
            sdk: SdkSettings::default(),
            audit: AuditSetting::Off,
        })
    }

    /// A server set up by `options`, reading Solid Edge through a [`ComBackend`] with the
    /// default timeout (started on the first live tool call). In `readonly` mode
    /// `se_sdk_install` is not listed.
    #[must_use]
    pub fn with_options(options: ServerOptions) -> Self {
        Self::with_backend(options, Arc::new(ComBackend::solid_edge(backend::DEFAULT_TIMEOUT)))
    }

    /// A server set up by `options` whose live tools read Solid Edge through `backend`.
    #[must_use]
    pub fn with_backend(options: ServerOptions, backend: Arc<dyn Backend>) -> Self {
        let mut tool_router = Self::tool_router();
        if !options.mode.allows_writes() {
            tool_router.remove_route(INSTALL_TOOL);
            for name in DOCUMENT_TOOLS {
                tool_router.remove_route(name);
            }
        }
        if options.mode != Mode::Full {
            for name in MODELING_TOOLS {
                tool_router.remove_route(name);
            }
            tool_router.remove_route(LINKS_REPOINT_TOOL);
            tool_router.remove_route(SET_TOOL);
        }
        // The alerts guard goes inside the audit wrapper: start line, alerts, tool, end line.
        let alerts_state = alerts::guard_writes(&mut tool_router, &backend);
        audit::audit_writes(&mut tool_router, &options.audit, options.mode);
        let audit_folder = options.audit.folder().map(Path::to_path_buf);
        Self {
            index: options.index,
            build_command: options.build_command,
            mode: options.mode,
            backend,
            live_gate: Arc::default(),
            sdk: Arc::new(options.sdk),
            help_cache: Arc::default(),
            audit_folder,
            alerts: alerts_state,
            update: Arc::new(UpdateStatus::from_env(&paths::ProcessEnv)),
            data_disk: live::data_files::Disk::system(),
            tool_router,
        }
    }

    /// This server with `se_data_files` looking at `disk` instead of the real disk (tests).
    #[must_use]
    pub fn with_data_disk(mut self, disk: live::data_files::Disk) -> Self {
        self.data_disk = disk;
        self
    }

    /// Open the index, or the result that says why it cannot be: the missing-index message
    /// (a normal result naming the build command) or an error result.
    fn open_index(&self) -> Result<Index, CallToolResult> {
        match Index::open(&self.index) {
            Ok(index) => Ok(index),
            Err(DbError::Missing { .. }) => {
                Err(text_result(render::missing_index(&self.build_command), ""))
            }
            Err(DbError::NotAnIndex { .. }) => Err(error_result(format!(
                "The index file is not an index built by this tool. Rebuild it with: {}",
                self.build_command
            ))),
            Err(DbError::SchemaMismatch { found, expected, .. }) => {
                let found = found.map_or_else(|| "unknown".to_owned(), |v| v.to_string());
                Err(error_result(format!(
                    "The index was built by another version (schema {found}; this server reads \
                     {expected}). Rebuild it with: {}",
                    self.build_command
                )))
            }
            Err(err) => Err(error_result(format!("Reading the index failed: {err}"))),
        }
    }

    /// Open the index and run `f`; the missing-index message when there is none.
    fn with_index(&self, f: impl FnOnce(&Index, bool) -> Answer, hint: &str) -> CallToolResult {
        let index = match self.open_index() {
            Ok(index) => index,
            Err(result) => return result,
        };
        let has_help = self.has_help(&index);
        match f(&index, has_help) {
            Ok(text) => text_result(text, hint),
            Err(message) => error_result(message),
        }
    }

    /// `se_get` or `se_call`: the arguments' form, then the index, then the backend, which
    /// runs the index and mode check on the target's live type identity before it sends.
    async fn invoke(&self, kind: CallKind, args: &live::generic::InvokeArgs) -> CallToolResult {
        let request = match live::generic::request(kind, args) {
            Ok(request) => request,
            Err(text) => return error_result(text),
        };
        let index = match self.open_index() {
            Ok(index) => index,
            Err(result) => return result,
        };
        let checker = live::generic::Checker::new(index, self.mode, &request);
        live_result(self.run_live(move |b| live::generic::answer(b, &checker, &request)).await)
    }

    /// The `Alerts:` line of `se_status`, `None` when no tool is guarded. Read only when the
    /// status read answered (`attached`), so it never attaches.
    async fn alerts_line(&self, attached: bool) -> Option<String> {
        let state = self.alerts.as_ref()?;
        let read = if attached { self.run_live(|b| b.alerts()).await.0 } else { Ok(None) };
        Some(alerts::status_line(&read, state.is_owed()))
    }

    /// Whether the index opens, for `se_status`.
    fn index_state(&self) -> IndexState {
        match Index::open(&self.index) {
            Ok(_) => IndexState::Present,
            Err(DbError::Missing { .. }) => IndexState::Missing,
            Err(_) => IndexState::Unreadable,
        }
    }

    /// Run one backend call: admitted by the [`LiveGate`] (one runs, at most
    /// [`MAX_LIVE_WAITERS`] wait, each for at most the backend's call timeout; beyond that the
    /// answer is busy at once), then on tokio's blocking pool so a slow Solid Edge does not
    /// stall the runtime thread (rmcp would run a synchronous tool inline on it). The admission
    /// permit moves into the blocking task, so a cancelled request still holds it until its COM
    /// work ends. When the call fails as busy or timed out, the dialog probe is taken too.
    async fn run_live<T: Send + 'static>(
        &self,
        work: impl FnOnce(&dyn Backend) -> Result<T, BackendError> + Send + 'static,
    ) -> (Result<T, BackendError>, Option<DialogInfo>) {
        let result = match self.admit().await {
            Ok(permit) => {
                let backend = Arc::clone(&self.backend);
                tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    work(backend.as_ref())
                })
                .await
                .unwrap_or_else(|err| {
                    Err(BackendError::Failed {
                        cause: format!("the call stopped unexpectedly: {err}"),
                    })
                })
            }
            Err(busy) => Err(busy),
        };
        let dialog = match &result {
            Err(err) if err.is_unresponsive() => Some(self.backend.dialog()),
            _ => None,
        };
        (result, dialog)
    }

    /// A turn at the backend, or why there is none.
    async fn admit(&self) -> Result<tokio::sync::OwnedSemaphorePermit, BackendError> {
        let gate = &self.live_gate;
        if let Ok(permit) = Arc::clone(&gate.running).try_acquire_owned() {
            return Ok(permit);
        }
        if gate.waiting.fetch_add(1, Ordering::SeqCst) >= MAX_LIVE_WAITERS {
            gate.waiting.fetch_sub(1, Ordering::SeqCst);
            return Err(BackendError::Busy {
                detail: format!(
                    "this server is already reading it for another request and {MAX_LIVE_WAITERS} \
                     more are waiting"
                ),
            });
        }
        let _slot = WaitSlot(&gate.waiting);
        let limit = self.backend.call_timeout();
        match tokio::time::timeout(limit, Arc::clone(&gate.running).acquire_owned()).await {
            Ok(Ok(permit)) => Ok(permit),
            _ => Err(BackendError::Busy {
                detail: format!(
                    "this server's read for another request was still running after {} ms",
                    limit.as_millis()
                ),
            }),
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
            let limit = if what == "sample" { MAX_SAMPLE_ID_BYTES } else { MAX_NAME_BYTES };
            if let Err(e) = check_opt(what, value, limit) {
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

    /// Where the optional Solid Edge SDK is (its home folder), which of its parts are there
    /// (help file, API samples, advanced material, sample programs) and the next step. The SDK
    /// adds remarks, examples, guides and samples to the index.
    #[tool(annotations(
        title = "Show the Solid Edge SDK status",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub fn se_sdk_status(&self, Parameters(_args): Parameters<SdkStatusArgs>) -> CallToolResult {
        let settings = &self.sdk;
        let location = se_index::sdk::SdkHome::locate(
            settings.explicit.as_deref(),
            settings.install_root.as_deref(),
            settings.user_home.as_deref(),
        );
        if let se_index::sdk::SdkLocation::ExplicitMissing { path } = &location {
            return error_result(format!(
                "SE_MCP_SDK names {}, which does not exist. Fix or unset SE_MCP_SDK in the MCP \
                 client's configuration.",
                path.display()
            ));
        }
        let view = SdkView::new(
            location,
            settings.install_root.clone(),
            settings.install_origin(),
            settings.user_home.as_deref(),
        );
        let mut text = sdk::status_lines(&view, paths::SDK_ENV, Audience::Tool).join("\n");
        text.push('\n');
        text_result(text, "")
    }

    /// Whether a newer solidedge-mcp release exists: the running version, and up to date, a
    /// newer version (with the command the user runs to install it; the server never updates
    /// itself), switched off (SE_MCP_UPDATE_CHECK), or could not check (the reason). Asks the
    /// project's releases on GitHub, keeping a result for an hour and a failed check for five
    /// minutes; needs no Solid Edge.
    #[tool(annotations(
        title = "Check for a newer solidedge-mcp release",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = true
    ))]
    pub async fn se_update_status(
        &self,
        Parameters(_args): Parameters<UpdateStatusArgs>,
    ) -> CallToolResult {
        text_result(self.update.answer().await, "")
    }

    /// Check the files the running Solid Edge reads, changing and repairing nothing. `check`:
    /// "locations" (each configured location: options files, templates, the material table,
    /// the hole database folder, ... with its path, local or network, and ok, missing, not
    /// readable, timed out or not set; a location on a network drive is a finding, since Solid
    /// Edge may not start when the share cannot be reached), "holes" (each workbook of the hole
    /// database folder: missing or misordered sheets, columns checked by position as Solid Edge
    /// reads them, including Pitch, which a modelled thread needs, the units cell, sizes with
    /// empty required cells), "materials" (each material library: its materials and those
    /// without a density) or "all" (the default). Solid Edge loads the hole database when it
    /// starts, so a change to a workbook takes effect only after Solid Edge is restarted. Lists
    /// at most `limit` findings in full (default 50, at most 200) and always the total. Disk
    /// looks stop after 10 s and say what timed out.
    #[tool(annotations(
        title = "Check the Solid Edge data files",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn se_data_files(
        &self,
        Parameters(args): Parameters<live::data_files::DataFilesArgs>,
    ) -> CallToolResult {
        let plan = live::data_files::Plan::new(&args);
        let request = plan.request();
        let drives = Arc::clone(&self.data_disk.drives);
        let gathered =
            self.run_live(move |b| live::data_files::read(b, &request, drives.as_ref())).await;
        match gathered {
            (Ok(gathered), _) => {
                text_result(live::data_files::answer(gathered, plan, &self.data_disk).await, "")
            }
            (Err(err), dialog) => error_result(live::error_text(&err, dialog.as_ref())),
        }
    }

    /// Whether Solid Edge is running and attached: application name and version, whether its
    /// window is visible, the active document (name and type) and how many documents are open;
    /// also this server's permission mode, whether the API index is built, the audit log and
    /// whether Solid Edge's question dialogs (alerts) are on. Never starts Solid Edge and
    /// changes nothing in it.
    #[tool(annotations(
        title = "Show the Solid Edge connection status",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn se_status(&self, Parameters(_args): Parameters<StatusArgs>) -> CallToolResult {
        let index = self.index_state();
        let (result, dialog) = self.run_live(|backend| backend.status()).await;
        let alerts = self.alerts_line(result.is_ok()).await;
        let facts = ServerFacts {
            mode: self.mode,
            index,
            build_command: &self.build_command,
            audit: self.audit_folder.as_deref(),
            alerts: alerts.as_deref(),
        };
        match live::status(&result, dialog.as_ref(), &facts) {
            Ok(text) => text_result(text, ""),
            Err(text) => error_result(text),
        }
    }

    /// The documents open in the running Solid Edge, in its order: name, type (part,
    /// assembly, sheet metal, draft, ...), and whether each is active, modified or read-only.
    /// Names only, no paths (se_document gives one document's full path). Paged with `offset`.
    #[tool(annotations(
        title = "List the open Solid Edge documents",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn se_documents(
        &self,
        Parameters(args): Parameters<DocumentsArgs>,
    ) -> CallToolResult {
        let (offset, limit) = render::clamp_page(
            args.offset,
            args.limit,
            DOCUMENT_LIMIT.0,
            DOCUMENT_LIMIT.1,
            usize::MAX,
        );
        let options = ListOptions { offset, limit, with_paths: false };
        match self.run_live(move |backend| backend.documents(options)).await {
            (Ok(list), _) => text_result(live::documents(&list, MAX_RESULT_CHARS), ""),
            (Err(err), dialog) => error_result(live::error_text(&err, dialog.as_ref())),
        }
    }

    /// One document open in the running Solid Edge, by `name` (the whole file name, ignoring
    /// case, or its full path), or the active document when `name` is left out: its type,
    /// whether it is active, modified or read-only, and its full path.
    #[tool(annotations(
        title = "Show one open Solid Edge document",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn se_document(&self, Parameters(args): Parameters<DocumentArgs>) -> CallToolResult {
        if let Err(e) = check_opt("name", args.name.as_ref(), MAX_DOCUMENT_NAME_BYTES) {
            return error_result(e);
        }
        let Some(name) = given(args.name.as_ref()).map(str::to_owned) else {
            return match self.run_live(|backend| backend.active_document()).await {
                (Ok(Some(doc)), _) => text_result(live::document(&doc), ""),
                (Ok(None), _) => error_result(
                    "No document is active in Solid Edge. Give `name` (se_documents lists the \
                     open documents), or open one in Solid Edge."
                        .to_owned(),
                ),
                (Err(err), dialog) => error_result(live::error_text(&err, dialog.as_ref())),
            };
        };
        let options = ListOptions { offset: 0, limit: DOCUMENT_LIMIT.1, with_paths: true };
        match self.run_live(move |backend| backend.documents(options)).await {
            (Ok(list), _) => match live::select(&list, &name) {
                Ok(doc) => text_result(live::document(doc), ""),
                Err(text) => error_result(text),
            },
            (Err(err), dialog) => error_result(live::error_text(&err, dialog.as_ref())),
        }
    }

    /// Set the optional Solid Edge SDK up from downloads the user names: the SDK archive, the
    /// sample-programs archive, folders extracted from them, or the help file, by absolute path.
    /// Each is checked by its structure and unpacked into the SDK home; parts already there are
    /// kept unless `replace` is true. Only reads the given paths, only writes below the SDK
    /// home, never downloads. Afterwards the user runs `solidedge-mcp index build`.
    #[tool(annotations(
        title = "Set up the Solid Edge SDK",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    pub async fn se_sdk_install(
        &self,
        Parameters(args): Parameters<SdkInstallArgs>,
    ) -> CallToolResult {
        let sources = match check_sources(&args.sources) {
            Ok(sources) => sources,
            Err(message) => return error_result(message),
        };
        let settings = Arc::clone(&self.sdk);
        let replace = args.replace.unwrap_or(false);
        let work =
            tokio::task::spawn_blocking(move || install_for_tool(&settings, &sources, replace));
        match work.await {
            Ok(Ok(outcome)) => {
                let mut text = outcome.lines.join("\n");
                text.push('\n');
                if outcome.ok { text_result(text, "") } else { error_result(text) }
            }
            Ok(Err(message)) => error_result(message),
            Err(err) => error_result(format!("The SDK setup stopped unexpectedly: {err}")),
        }
    }

    /// The file properties of a document open in the running Solid Edge (the active one, or
    /// `document` by name or full path). Without `set`: its property sets with how many
    /// properties each holds. With `set` (a set's name, ignoring case): that set's properties
    /// with their values and value types; dates are the stored local time with no zone. Paged
    /// with `offset`. Changes nothing.
    #[tool(annotations(
        title = "Show the file properties of a Solid Edge document",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn se_properties(
        &self,
        Parameters(args): Parameters<PropertiesArgs>,
    ) -> CallToolResult {
        if let Err(e) = check_opt("document", args.document.as_ref(), MAX_DOCUMENT_NAME_BYTES)
            .and_then(|()| {
                check_opt("set", args.set.as_ref(), live::properties::MAX_SET_NAME_BYTES)
            })
        {
            return error_result(e);
        }
        let (lim_default, lim_max) = live::properties::PROPERTY_LIMIT;
        let (offset, limit) =
            render::clamp_page(args.offset, args.limit, lim_default, lim_max, usize::MAX);
        let page = backend::Page { offset, limit };
        let document = given(args.document.as_ref()).map(str::to_owned);
        let set = given(args.set.as_ref()).map(str::to_owned);
        let answer = self
            .run_live(move |b| {
                live::properties::answer(
                    b,
                    document.as_deref(),
                    set.as_deref(),
                    page,
                    MAX_RESULT_CHARS,
                )
            })
            .await;
        live_result(answer)
    }

    /// The variable table of a part, sheet metal or assembly document open in the running
    /// Solid Edge (the active one, or `document` by name or full path): each variable and
    /// dimension with its name, kind, value (Solid Edge's internal value, not converted to
    /// display units), units type, formula and exposed name. `filter` keeps names containing a
    /// text. Paged with `offset`. Changes nothing.
    #[tool(annotations(
        title = "Show the variable table of a Solid Edge document",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn se_variables(
        &self,
        Parameters(args): Parameters<VariablesArgs>,
    ) -> CallToolResult {
        if let Err(e) = check_opt("document", args.document.as_ref(), MAX_DOCUMENT_NAME_BYTES)
            .and_then(|()| {
                check_opt("filter", args.filter.as_ref(), live::variables::MAX_FILTER_BYTES)
            })
        {
            return error_result(e);
        }
        let (lim_default, lim_max) = live::variables::VARIABLE_LIMIT;
        let (offset, limit) =
            render::clamp_page(args.offset, args.limit, lim_default, lim_max, usize::MAX);
        let document = given(args.document.as_ref()).map(str::to_owned);
        let filter = given(args.filter.as_ref()).map(str::to_owned);
        let query = backend::VariableQuery { offset, limit, filter };
        let answer = self
            .run_live(move |b| {
                live::variables::answer(b, document.as_deref(), &query, MAX_RESULT_CHARS)
            })
            .await;
        live_result(answer)
    }

    /// The occurrence tree of an assembly open in the running Solid Edge (the active one, or
    /// `document` by name or full path), depth-first in tree order and indented by level:
    /// each occurrence's path, name, referenced file (its name; the full path with `paths`),
    /// and flags (assembly with its sub-occurrence count, quantity when not 1, hidden,
    /// reference only, not in reports). `depth` levels (default 1); at most `limit`
    /// occurrences are read (default 200, at most 1000), and the answer names the `from` path
    /// that goes on. Suppressed occurrences are not in the tree and are listed after it, for
    /// the top level only (not those inside sub-assemblies). Changes nothing.
    #[tool(annotations(
        title = "Show the occurrence tree of a Solid Edge assembly",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn se_occurrences(
        &self,
        Parameters(args): Parameters<live::occurrences::OccurrencesArgs>,
    ) -> CallToolResult {
        if let Err(e) = check_opt("document", args.document.as_ref(), MAX_DOCUMENT_NAME_BYTES) {
            return error_result(e);
        }
        let request = match live::occurrences::TreeRequest::new(&args) {
            Ok(request) => request,
            Err(text) => return error_result(text),
        };
        let document = given(args.document.as_ref()).map(str::to_owned);
        let answer = self
            .run_live(move |b| {
                live::occurrences::answer(b, document.as_deref(), &request, MAX_RESULT_CHARS)
            })
            .await;
        live_result(answer)
    }

    /// The bill of materials of an assembly open in the running Solid Edge (the active one,
    /// or `document` by name or full path): one row per distinct referenced file, sorted by
    /// file name, with its total quantity (each top-level occurrence's quantity multiplied
    /// down its subtree) and whether it is an assembly. `levels`: "all" (default;
    /// sub-assemblies are rows too) or "top". Occurrences marked reference only or not in
    /// reports are left out and counted, and so are suppressed top-level occurrences. Reads
    /// at most `max_occurrences` occurrences (default 2000, at most 10000); rows are paged
    /// with `offset`. Changes nothing.
    #[tool(annotations(
        title = "Show the bill of materials of a Solid Edge assembly",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn se_bom(&self, Parameters(args): Parameters<live::bom::BomArgs>) -> CallToolResult {
        if let Err(e) = check_opt("document", args.document.as_ref(), MAX_DOCUMENT_NAME_BYTES) {
            return error_result(e);
        }
        let request = live::bom::BomRequest::new(&args);
        let document = given(args.document.as_ref()).map(str::to_owned);
        let answer = self
            .run_live(move |b| {
                live::bom::answer(b, document.as_deref(), &request, MAX_RESULT_CHARS)
            })
            .await;
        live_result(answer)
    }

    /// What is selected in a document open in the running Solid Edge (the active one, or
    /// `document` by name or full path): how many objects, and for each its position, its
    /// type in words where this server knows the type number (the raw number otherwise) and
    /// its name (many selectable objects, such as faces and edges, have none). Paged with
    /// `offset`. Changes nothing, the selection included.
    #[tool(annotations(
        title = "Show what is selected in a Solid Edge document",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn se_selection(
        &self,
        Parameters(args): Parameters<live::selection::SelectionArgs>,
    ) -> CallToolResult {
        if let Err(e) = check_opt("document", args.document.as_ref(), MAX_DOCUMENT_NAME_BYTES) {
            return error_result(e);
        }
        let (lim_default, lim_max) = live::selection::SELECTION_LIMIT;
        let (offset, limit) =
            render::clamp_page(args.offset, args.limit, lim_default, lim_max, usize::MAX);
        let page = backend::Page { offset, limit };
        let document = given(args.document.as_ref()).map(str::to_owned);
        let answer = self
            .run_live(move |b| {
                live::selection::answer(b, document.as_deref(), page, MAX_RESULT_CHARS)
            })
            .await;
        live_result(answer)
    }

    /// The feature list of a part or sheet metal document open in the running Solid Edge
    /// (the active one, or `document` by name or full path), in tree order: each feature's
    /// position, name, type in words where this server knows the type number (the raw number
    /// otherwise), and flags (suppressed, failed, warning, rolled back, synchronous). Paged
    /// with `offset`. Assemblies, drafts and synchronous documents are refused. Changes
    /// nothing.
    #[tool(annotations(
        title = "Show the feature list of a Solid Edge part",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn se_features(
        &self,
        Parameters(args): Parameters<live::features::FeaturesArgs>,
    ) -> CallToolResult {
        if let Err(e) = check_opt("document", args.document.as_ref(), MAX_DOCUMENT_NAME_BYTES) {
            return error_result(e);
        }
        let (lim_default, lim_max) = live::features::FEATURE_LIMIT;
        let (offset, limit) =
            render::clamp_page(args.offset, args.limit, lim_default, lim_max, usize::MAX);
        let page = backend::Page { offset, limit };
        let document = given(args.document.as_ref()).map(str::to_owned);
        let answer = self
            .run_live(move |b| {
                live::features::answer(b, document.as_deref(), page, MAX_RESULT_CHARS)
            })
            .await;
        live_result(answer)
    }

    /// What drives what among the variables and dimensions of every open document in the
    /// running Solid Edge (read only; nothing is opened or changed). Without `name`: loops
    /// first (a loop across files is an error Solid Edge does not report; every update
    /// changes the sizes again), then per document how many entries, how many have formulas
    /// and how many link to another file, the inputs (no formula, used by others), and
    /// warnings (an assembly following a file it contains, links not updated yet, links to
    /// files not open). With `name` (a variable or dimension of `document`, the active one by
    /// default): what drives it and what follows it as trees, `depth` levels (default 3, at
    /// most 10). With `name` and `formula`: whether giving it that formula would close a loop,
    /// across files too. `limit` caps the lines (default 200). File names only, unless
    /// `paths`.
    #[tool(annotations(
        title = "Show what drives what among Solid Edge variables",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn se_drives(
        &self,
        Parameters(args): Parameters<live::drives::DrivesArgs>,
    ) -> CallToolResult {
        if let Err(e) = check_opt("document", args.document.as_ref(), MAX_DOCUMENT_NAME_BYTES) {
            return error_result(e);
        }
        let request = match live::drives::DrivesRequest::new(&args) {
            Ok(request) => request,
            Err(text) => return error_result(text),
        };
        let document = given(args.document.as_ref()).map(str::to_owned);
        let answer = self
            .run_live(move |b| {
                live::drives::answer(b, document.as_deref(), &request, MAX_RESULT_CHARS)
            })
            .await;
        live_result(answer)
    }

    /// Create a new part document in the running Solid Edge (ordered modeling) for the
    /// modeling tools, and return its id (`doc-1`, ...). Only documents created this way can
    /// be changed by se_sketch, se_extrude and se_revolve. The document is never saved or
    /// closed by this server. `dry_run: true` checks only. `full` mode only.
    #[tool(annotations(
        title = "Create a Solid Edge part document",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    pub async fn se_part_new(
        &self,
        Parameters(args): Parameters<live::modeling::PartNewArgs>,
    ) -> CallToolResult {
        if args.dry_run == Some(true) {
            let what = live::modeling::part_dry_run(&self.backend.modeling_registry());
            return text_result(live::modeling::dry_run_text(&what), "");
        }
        let answer =
            self.run_live(|b| b.part_new().map(|part| Ok(live::modeling::part_text(&part)))).await;
        live_result(answer)
    }

    /// Add a reference plane to a document se_part_new created, placed against the plane
    /// `from` names: a base reference plane (1, 2 or 3) or the id of a plane this tool made.
    /// Give either `offset` in `units` ("in" or "mm") for a plane parallel to `from`: the
    /// distance, which is not zero, positive on the right side of `from` (the side an
    /// extrusion with `side` "right" goes to), negative on its left; or `angle` in degrees
    /// (more than -360 and less than 360, not 0 or 180) with `pivot`, a second plane, for a
    /// plane that turns about the line where `from` meets `pivot`: positive turns its normal
    /// from the normal of `from` towards the normal of `pivot`, negative the other way, and
    /// the answer gives the normal read back. `name` names the plane (at most 64 characters).
    /// The plane is read back (name, status, whether it is global, the count of reference
    /// planes) and gets an id (`plane-1`, ...) that se_sketch takes as its `plane`; a sketch
    /// on an angled plane is located against two fixed construction lines along its axes. A
    /// plane that does not read back as a real reference plane is deleted again and is an
    /// error result.
    /// Tangent planes are not offered, and a plane cannot be deleted with this tool.
    /// `dry_run: true` checks only. `full` mode only.
    #[tool(annotations(
        title = "Add an offset or angled reference plane to a Solid Edge part",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    pub async fn se_plane(
        &self,
        Parameters(args): Parameters<live::planes::PlaneArgs>,
    ) -> CallToolResult {
        let registered = self.backend.modeling_registry();
        let planes = self.backend.made_planes();
        let spec = match live::planes::prepare_plane(&args, &registered, &planes) {
            Ok(spec) => spec,
            Err(text) => return error_result(text),
        };
        if args.dry_run == Some(true) {
            return text_result(live::planes::plane_dry_run(&spec), "");
        }
        let answer = self
            .run_live(move |b| {
                let done = b.plane(&spec)?;
                Ok(live::planes::plane_text(&spec, &done))
            })
            .await;
        live_result(answer)
    }

    /// Draw a closed profile on a plane of a document se_part_new created: `plane` is a base
    /// reference plane (1, 2 or 3) or the id of a plane se_plane made, such as "plane-1". The
    /// profile is lines, arcs and circles in `units` ("in" or "mm"), each line or arc end
    /// meeting exactly one other, with an optional `axis` of revolution for se_revolve and
    /// optional `equal` pairs. Relations (key points, horizontal, vertical, parallel,
    /// perpendicular, concentric, tangent) and driving dimensions are derived from the geometry
    /// and each is reported as added or refused. On an angled plane they are measured from two
    /// fixed construction lines through the sketch's origin along its x and y axes. The profile
    /// is ended with closed-profile validation; a valid one gets an id (`sketch-1`, ...), and
    /// one on a plane se_plane made gives where its origin and axes lie in the part.
    /// `dry_run: true` checks the geometry and lists what would be added. `full` mode only.
    #[tool(annotations(
        title = "Sketch a closed profile in a Solid Edge part",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    pub async fn se_sketch(
        &self,
        Parameters(args): Parameters<live::modeling::SketchArgs>,
    ) -> CallToolResult {
        let registered = self.backend.modeling_registry();
        let planes = self.backend.made_planes();
        let spec = match live::planes::prepare_sketch_on(&args, &registered, &planes) {
            Ok(spec) => spec,
            Err(text) => return error_result(text),
        };
        if args.dry_run == Some(true) {
            let what = live::modeling::sketch_summary(&spec);
            return text_result(live::modeling::dry_run_text(&what), "");
        }
        let answer = self
            .run_live(move |b| {
                let done = b.sketch(&spec)?;
                Ok(live::modeling::sketch_text(&spec, &done))
            })
            .await;
        live_result(answer)
    }

    /// Extrude a sketch se_sketch ended into a protrusion: `distance` in `units`, or
    /// `through_next: true` (to the next face of the body ahead of the profile), or
    /// `through_all: true` (through the whole body), or `from_plane` with `to_plane` (between
    /// two planes, each a base reference plane 1, 2 or 3 or a plane id se_plane made, in either
    /// order; both are needed and `side` is left out); `side` "right" (default), "left" or,
    /// for a `distance` only, "symmetric". The first feature of a part creates its model and
    /// needs a `distance`. Re-reads the feature list and reports the new entry's name, type and
    /// status (an error when it is not OK) and the body volume. A through-next or through-all
    /// protrusion with nothing ahead of the profile fails in Solid Edge with no error: it is
    /// deleted again and is an error result (try the other side); a from/to one that fails is
    /// deleted again too. Between planes that do not touch the part it adds a separate lump.
    /// `dry_run: true` checks only. `full` mode only.
    #[tool(annotations(
        title = "Extrude a sketch in a Solid Edge part",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    pub async fn se_extrude(
        &self,
        Parameters(args): Parameters<live::modeling::ExtrudeArgs>,
    ) -> CallToolResult {
        let registered = self.backend.modeling_registry();
        let planes = self.backend.made_planes();
        let spec = match live::modeling::prepare_extrude_on(&args, &registered, &planes) {
            Ok(spec) => spec,
            Err(text) => return error_result(text),
        };
        if args.dry_run == Some(true) {
            return text_result(live::modeling::extrude_dry_run(&spec), "");
        }
        let answer = self
            .run_live(move |b| {
                let done = b.extrude(&spec)?;
                Ok(live::modeling::feature_text("Extruded protrusion", spec.document, &done))
            })
            .await;
        live_result(answer)
    }

    /// Revolve a sketch se_sketch ended with an `axis` into a finite protrusion: `angle_deg`
    /// above 0 and at most 360, `side` "right" (default), "left" or "symmetric". The first
    /// feature of a part creates its model. Re-reads the feature list and reports the new
    /// entry's name, type and status (an error when it is not OK) and the body volume.
    /// `dry_run: true` checks only. `full` mode only.
    #[tool(annotations(
        title = "Revolve a sketch in a Solid Edge part",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    pub async fn se_revolve(
        &self,
        Parameters(args): Parameters<live::modeling::RevolveArgs>,
    ) -> CallToolResult {
        let spec = match live::modeling::prepare_revolve(&args, &self.backend.modeling_registry()) {
            Ok(spec) => spec,
            Err(text) => return error_result(text),
        };
        if args.dry_run == Some(true) {
            let what = format!(
                "{} would be revolved {} degrees to the {} side in {}.",
                spec.sketch,
                args.angle_deg,
                spec.side.label(),
                spec.document
            );
            return text_result(live::modeling::dry_run_text(&what), "");
        }
        let answer = self
            .run_live(move |b| {
                let done = b.revolve(&spec)?;
                Ok(live::modeling::feature_text("Revolved protrusion", spec.document, &done))
            })
            .await;
        live_result(answer)
    }

    /// Cut material from a part's body with a sketch se_sketch ended: `distance` in `units`,
    /// or `through_all: true` (through the whole body), or `through_next: true` (to the next
    /// face of the body ahead of the profile), or `from_plane` with `to_plane` (what the
    /// profile covers between two planes, each a base reference plane 1, 2 or 3 or a plane id
    /// se_plane made, in either order; both are needed and `side` is left out); `side` "right"
    /// (default), "left" or, for a `distance` only, "symmetric". The part must already have a
    /// body. Reads the body volume before and after and reports the volume removed; a cut that
    /// removes nothing or gets a failed status is an error result: try the other side, or for
    /// from/to planes with the body between them. A finite cutout stays in the feature list
    /// then; a through-all, through-next or from/to one is deleted again. `dry_run: true`
    /// checks only. `full` mode only.
    #[tool(annotations(
        title = "Cut an extruded sketch from a Solid Edge part",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    pub async fn se_cut_extrude(
        &self,
        Parameters(args): Parameters<live::cutouts::CutExtrudeArgs>,
    ) -> CallToolResult {
        let registered = self.backend.modeling_registry();
        let planes = self.backend.made_planes();
        let spec = match live::cutouts::prepare_cut_extrude_on(&args, &registered, &planes) {
            Ok(spec) => spec,
            Err(text) => return error_result(text),
        };
        if args.dry_run == Some(true) {
            return text_result(live::cutouts::cut_extrude_dry_run(&spec), "");
        }
        let answer = self
            .run_live(move |b| {
                let done = b.cut_extrude(&spec)?;
                Ok(live::cutouts::cut_text("Extruded cutout", spec.document, &done))
            })
            .await;
        live_result(answer)
    }

    /// Cut material from a part's body by revolving a sketch se_sketch ended with an `axis`:
    /// `angle_deg` above 0 and at most 360, `side` "right" (default), "left" or "symmetric".
    /// The part must already have a body. Reports the volume removed as se_cut_extrude does; a
    /// cut that removes nothing is an error result. `dry_run: true` checks only. `full` mode
    /// only.
    #[tool(annotations(
        title = "Cut a revolved sketch from a Solid Edge part",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    pub async fn se_cut_revolve(
        &self,
        Parameters(args): Parameters<live::cutouts::CutRevolveArgs>,
    ) -> CallToolResult {
        let registered = self.backend.modeling_registry();
        let spec = match live::cutouts::prepare_cut_revolve(&args, &registered) {
            Ok(spec) => spec,
            Err(text) => return error_result(text),
        };
        if args.dry_run == Some(true) {
            return text_result(live::cutouts::cut_revolve_dry_run(&spec, args.angle_deg), "");
        }
        let answer = self
            .run_live(move |b| {
                let done = b.cut_revolve(&spec)?;
                Ok(live::cutouts::cut_text("Revolved cutout", spec.document, &done))
            })
            .await;
        live_result(answer)
    }

    /// Place hole features (not circles cut through the part) in a part's body, so kind and
    /// sizes stay editable: 1 to 16 centres `at` on base reference `plane` 1, 2 or 3, all of
    /// one `kind` ("simple" by default, "counterbore" with `counterbore_diameter` and
    /// `counterbore_depth`, or "countersink" with `countersink_diameter` and
    /// `countersink_angle`, 82 degrees by default) with a `diameter`, or "tapped" with no
    /// diameter but a `standard` (the hole database) and a thread `size` (e.g. "M6" or "1/4-20
    /// UNC"), an optional `thread_depth` (the full depth by default), `left_handed` and
    /// `physical_thread`; then one of `depth` (with an optional V `bottom_angle`),
    /// `through_all: true` and `through_next: true` (to the next face of the body),
    /// into the plane's `side` "right" (default) or "left", or `from_plane` with `to_plane`
    /// (each 1 to 3 or a plane id se_plane answered; the hole runs from one plane to the
    /// other, with no `side` or `bottom_angle`; a counterbore, countersink or counterdrill
    /// hole starts on `plane`, where its head sits, so `from_plane` must be `plane`); lengths in
    /// `units`. A tapped
    /// hole's sizes come from the hole database Solid Edge is set to use, and
    /// an unknown size is refused (Solid Edge has no list of sizes; a dry run cannot check it).
    /// Its thread is
    /// cosmetic unless `physical_thread: true` models it in the solid, which needs a pitch for
    /// the size in the hole database: a thread Solid Edge does not model is deleted again with
    /// its hole and is an error result. A pipe size such as "1/8-27 NPT" is taken, labelled
    /// as a pipe thread and its pipe data reported (table data: the hole is a cylinder);
    /// a tapered pipe thread cannot be modelled, so `physical_thread` is refused for it.
    /// The part must already have a body.
    /// More kinds and options: "counterdrill" (`counterbore_diameter`, `counterbore_depth` and
    /// the cone's `countersink_angle`, 118 degrees by default); the chamfers `start_chamfer`,
    /// `end_chamfer` (only on a hole that goes through) and `neck_chamfer` (counterbore only),
    /// each {"setback": length, "angle": degrees, 45 by default}; `depth_to: "tip"` measures
    /// the depth of a hole with a `bottom_angle` to the cone's tip; a tapped hole takes
    /// `cut_diameter` ("minor" by default, "tap_drill" or "nominal") or, with
    /// `physical_thread: true`, a `thread_clearance`.
    /// "tapered" (a leaning wall) takes `diameter`, a `depth` (no through hole) and
    /// `taper`: {"angle": degrees between wall and axis} or {"ratio": radius per depth};
    /// `diameter_at` "bottom" (default) or "top" is the end the diameter is at. It takes no
    /// chamfer, `depth_to` or diameter tolerance, and a `bottom_angle` only at "bottom".
    /// `tolerances` stores a tolerance on sizes of the hole, one key per size: `diameter`
    /// (not tapped), `depth`, `counterbore_diameter`, `counterbore_depth` and
    /// `countersink_diameter`, each {"upper": length, "lower": length}, signed deviations;
    /// `diameter` takes {"fit": "H7"} instead, with an optional "shaft", and its limits are
    /// read back (a fit class Solid Edge does not know is refused). A tolerance
    /// does not change the solid.
    /// Each centre gets its own feature and two driving dimensions from the base axes, whose
    /// variable names are reported for se_variable_set. Reports each hole's name and the
    /// volume it removed, against the calculated volume for a hole with a depth (a tapped hole
    /// at the thread's minor diameter, read back with its nominal and tap drill diameters). A
    /// hole that removes nothing (centre off the part, wrong side, sizes that do not fit) is
    /// deleted again and is an error result that names the holes added before it.
    /// A chamfer adds to the calculated volume, so only a removal below it is reported.
    /// `dry_run: true` checks only. `full` mode only.
    #[tool(annotations(
        title = "Place holes in a Solid Edge part",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    pub async fn se_hole(
        &self,
        Parameters(args): Parameters<live::holes::HoleArgs>,
    ) -> CallToolResult {
        let registered = self.backend.modeling_registry();
        let planes = self.backend.made_planes();
        let spec = match live::holes::prepare_hole_on(&args, &registered, &planes) {
            Ok(spec) => spec,
            Err(text) => return error_result(text),
        };
        if args.dry_run == Some(true) {
            return text_result(live::holes::hole_dry_run(&spec), "");
        }
        let answer = self
            .run_live(move |b| {
                let done = b.hole(&spec)?;
                Ok(live::holes::hole_text(&spec, &done))
            })
            .await;
        live_result(answer)
    }

    /// Sweep one closed section along an open path, for wire and bar shapes: `section` is a
    /// sketch se_sketch ended with exactly one closed loop, and `path` gives a base reference
    /// `plane` (1 to 3) and `elements`, lines and arcs as for se_sketch (no circles), in
    /// `units`, forming one open chain in that plane. The tool draws the path itself and ties
    /// its ends. The section must be square to the path where the path starts or ends, so
    /// that end must run along an axis of the path's plane, and the section should be drawn
    /// around the point where the path starts: for a path on plane 1 along x the section is
    /// on plane 2, along y on plane 3; on plane 2 along x on plane 3, along y on plane 1; on
    /// plane 3 along x on plane 2, along y on plane 1. A corner that is not tangent is
    /// allowed and mitred. Makes the part's first body or is united with the body there.
    /// Reports the feature's name, the path's length, the corners, the body volume before
    /// and after and the gain, and the shells. A sweep that makes no body is deleted again
    /// and is an error result. The path is not driven by named dimensions yet. `dry_run:
    /// true` checks only. `full` mode only.
    #[tool(annotations(
        title = "Sweep a sketch along a path in a Solid Edge part",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    pub async fn se_sweep(
        &self,
        Parameters(args): Parameters<live::sweep::SweepArgs>,
    ) -> CallToolResult {
        let registered = self.backend.modeling_registry();
        let sections = self.backend.section_sketches();
        let spec = match live::sweep::prepare_sweep(&args, &registered, &sections) {
            Ok(spec) => spec,
            Err(text) => return error_result(text),
        };
        if args.dry_run == Some(true) {
            return text_result(live::sweep::sweep_dry_run(&spec), "");
        }
        let answer = self
            .run_live(move |b| {
                let done = b.sweep(&spec)?;
                Ok(live::sweep::sweep_text(&spec, &done))
            })
            .await;
        live_result(answer)
    }

    /// Show a document se_part_new created from a named view ("iso" by default, "dimetric",
    /// "trimetric", "top", "front" or "right"), fit the model in its window, and return a
    /// short text and a PNG picture of the window to look at the part. Changes what the window
    /// shows, never the model. `full` mode only.
    #[tool(annotations(
        title = "Show a picture of a Solid Edge part",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn se_view(
        &self,
        Parameters(args): Parameters<live::view::ViewArgs>,
    ) -> CallToolResult {
        let spec = match live::view::prepare_view(&args, &self.backend.modeling_registry()) {
            Ok(spec) => spec,
            Err(text) => return error_result(text),
        };
        match self.run_live(move |b| b.view(&spec)).await {
            (Ok(image), _) => CallToolResult::success(vec![
                ContentBlock::text(live::view::view_text(&spec, &image)),
                ContentBlock::image(live::view::png_base64(&image.png), "image/png"),
            ]),
            (Err(err), dialog) => error_result(live::error_text(&err, dialog.as_ref())),
        }
    }

    /// Make a new draft document of a part se_part_new created (it must have a body): front,
    /// top and right views (third angle) and an isometric view on a wide `sheet` (ANSI "A",
    /// "B" by default, "C", "D", or ISO "A4" to "A1") at `scale` (paper over model; by default
    /// the largest standard scale that fits), with the model's dimensions retrieved into the
    /// flat views unless `dimensions: false`. Returns a text (sheet, scale, each view, the
    /// dimensions; it says plainly when the views do not fit) and a PNG picture of the sheet.
    /// `pdf` also writes a PDF copy to a new absolute path ending in .pdf; an existing file is
    /// refused and never overwritten. The draft stays open and unsaved; this server never saves
    /// or closes it. `dry_run: true` checks only. `full` mode only.
    #[tool(annotations(
        title = "Make a drawing of a Solid Edge part",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    pub async fn se_drawing(
        &self,
        Parameters(args): Parameters<live::drawing::DrawingArgs>,
    ) -> CallToolResult {
        let registry = self.backend.modeling_registry();
        let dry_run = args.dry_run == Some(true);
        // On the blocking pool: the PDF's folder can be on a slow drive.
        let checked =
            tokio::task::spawn_blocking(move || live::drawing::prepare_drawing(&args, &registry));
        let spec = match checked.await {
            Ok(Ok(spec)) => spec,
            Ok(Err(text)) => return error_result(text),
            Err(err) => return error_result(format!("The check stopped unexpectedly: {err}")),
        };
        if dry_run {
            return text_result(live::drawing::drawing_dry_run(&spec), "");
        }
        let asked = spec.clone();
        match self.run_live(move |b| b.drawing(&asked)).await {
            (Ok(done), _) => CallToolResult::success(vec![
                ContentBlock::text(live::drawing::drawing_text(&spec, &done)),
                ContentBlock::image(live::view::png_base64(&done.image.png), "image/png"),
            ]),
            (Err(err), dialog) => error_result(live::error_text(&err, dialog.as_ref())),
        }
    }

    /// Add or change a variable in a document se_part_new created: `name`, and exactly one of
    /// `formula` (e.g. "Width/2" or "2 in"; functions such as IF and INT work; links to other
    /// files do not) or `value` with `units` ("in", "mm", "deg" or "none"). A new name is
    /// added; an existing variable or named dimension is edited, after a check that the
    /// formula closes no loop (the loop is printed, e.g. Width -> TubeOD -> Width). An entry
    /// that has a formula takes no value. Re-reads the variable, what follows it directly, the
    /// body volume before and after, and any failed feature (an error then). `expose: true`
    /// exposes the entry as a custom property of the file and `expose: false` stops that;
    /// `expose_name` sets the name it is exposed under (refused, with nothing changed, when
    /// another exposed entry has it); `comment` sets its comment ("" clears it). These three
    /// are read back, and they alone are enough for an existing variable or named dimension,
    /// with no `formula` or `value`. A variable takes a limit: a range (`min`, `max`, each
    /// allowed unless `min_exclusive` or `max_exclusive` is true) or a list of `allowed`
    /// values, in `units`; `clear_limit: true` removes it. A limit is set after the value or
    /// formula, or alone, refused when it does not hold the variable's value, and read back. A
    /// value outside the present limit is refused before anything is sent (Solid Edge would
    /// keep the old value with no error), and an entry its limit holds back after the change
    /// is an error. `dry_run: true` checks only. `full` mode only.
    #[tool(annotations(
        title = "Set a variable in a Solid Edge part",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn se_variable_set(
        &self,
        Parameters(args): Parameters<live::variable_set::VariableSetArgs>,
    ) -> CallToolResult {
        let registered = self.backend.modeling_registry();
        let spec = match live::variable_set::prepare_variable_set(&args, &registered) {
            Ok(spec) => spec,
            Err(text) => return error_result(text),
        };
        if args.dry_run == Some(true) {
            let what = live::variable_set::set_summary(&spec);
            return text_result(live::modeling::dry_run_text(&what), "");
        }
        let answer = self
            .run_live(move |b| {
                let done = b.variable_set(&spec)?;
                Ok(live::variable_set::set_text(&spec, &done))
            })
            .await;
        live_result(answer)
    }

    /// Suppress a feature of a part se_part_new created or bring it back, by hand or driven
    /// by a variable, so one model can switch features on and off from its variable table:
    /// `feature` (its name as se_features prints it, e.g. "Hole_1") and exactly one of
    /// `suppressed` (true or false) or `formula` for the feature's suppress variable (the
    /// feature is suppressed when it gives 1 and present when it gives 0, e.g. "NoHole" or
    /// "IF(Width < 0.025, 1, 0)"; lengths inside a formula are plain numbers in metres; ""
    /// removes the formula and keeps the state). A feature whose suppress variable has a
    /// formula takes no state by hand, and a formula that would close a loop is refused with
    /// the loop printed. `name` renames the suppress variable. Re-reads the feature, the
    /// variable, the variables its formula uses (se_variable_set on those then switches the
    /// feature), the body volume before and after ("none read" with the base feature
    /// suppressed), and any feature now failed (an error then). `dry_run: true` checks only.
    /// `full` mode only.
    #[tool(annotations(
        title = "Suppress or unsuppress a feature of a Solid Edge part",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn se_feature_suppress(
        &self,
        Parameters(args): Parameters<live::suppress::FeatureSuppressArgs>,
    ) -> CallToolResult {
        let registered = self.backend.modeling_registry();
        let spec = match live::suppress::prepare_suppress(&args, &registered) {
            Ok(spec) => spec,
            Err(text) => return error_result(text),
        };
        if args.dry_run == Some(true) {
            let what = live::suppress::suppress_summary(&spec);
            return text_result(live::modeling::dry_run_text(&what), "");
        }
        let answer = self
            .run_live(move |b| {
                let done = b.feature_suppress(&spec)?;
                Ok(live::suppress::suppress_text(&spec, &done))
            })
            .await;
        live_result(answer)
    }

    /// The links between Solid Edge files on disk, read through Design Manager without opening
    /// anything in Solid Edge: `file` (the absolute path of an .asm, .par, .psm, .dft or .pwd
    /// file), `depth` levels (default 1, at most 10), at most `limit` files (default 500, at
    /// most 2000). Each link with its status (found, NOT FOUND, status N), links that lead
    /// outside `folder` when it is given, files already shown marked "(shown above)", totals.
    /// Watch for the trap: in a copied assembly, a link that still leads to the original's
    /// folder opens the ORIGINAL file. Changes nothing.
    #[tool(annotations(
        title = "Show the links between Solid Edge files",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn se_links(
        &self,
        Parameters(args): Parameters<live::links::LinksArgs>,
    ) -> CallToolResult {
        live_result(self.run_live(move |b| live::links::answer(b, &args)).await)
    }

    /// Point direct links of `file` at other files, through Design Manager: `changes` (1 to
    /// 200) of `from` (the link as se_links shows it: full path, or unique file name) and `to`
    /// (an existing file with the same extension). `file` and every `to` must lie inside
    /// `folder` (absolute, not a drive root, not on a network drive); `file` must be writable
    /// and not open anywhere. Everything is checked before the first write; without `apply:
    /// true` it is a dry run that writes nothing. A change is written into the file at once
    /// and cannot be undone by Solid Edge; each is re-read, and the answer gives the changes
    /// that point the links back. `full` mode only.
    #[tool(annotations(
        title = "Repoint links between Solid Edge files",
        read_only_hint = false,
        destructive_hint = true,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    pub async fn se_links_repoint(
        &self,
        Parameters(args): Parameters<live::links::RepointArgs>,
    ) -> CallToolResult {
        live_result(self.run_live(move |b| live::links::repoint_answer(b, &args)).await)
    }

    /// Open a Solid Edge file in the running Solid Edge and return its id (`doc-1`, ...) for
    /// se_save, se_close and the tools that take a document id: `path`, the absolute path of
    /// an existing .par, .psm, .asm, .dft or .pwd file on a drive letter. A file already open
    /// in Solid Edge is refused, unless this session opened it (then its id is answered).
    /// Reports the id, kind, read-only flag and full path. `alerts: "off"` turns Solid Edge's
    /// question dialogs off for this call only (opening a sub-assembly then does not ask
    /// whether to open its parent); they are on again when it ends. `engineer` and `full` mode
    /// only.
    #[tool(annotations(
        title = "Open a Solid Edge document",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn se_open(
        &self,
        Parameters(args): Parameters<live::lifecycle::OpenArgs>,
    ) -> CallToolResult {
        let spec = match off_thread(move || live::lifecycle::prepare_open(&args)).await {
            Ok(spec) => spec,
            Err(result) => return result,
        };
        let answer =
            self.run_live(move |b| b.document_open(&spec).map(live::lifecycle::open_answer));
        live_result(answer.await)
    }

    /// Save a document se_part_new created or se_open opened (`document`, e.g. "doc-1") to its
    /// own file, or with `as` to a new file (absolute path, the extension of the document's
    /// kind, a local folder that exists; an existing file is refused and never overwritten).
    /// A document never saved needs `as`, and so does a read-only one. Re-reads the document
    /// afterwards and reports each check: no unsaved changes, the full path, the file on disk.
    /// `dry_run: true` checks only. `engineer` and `full` mode only.
    #[tool(annotations(
        title = "Save a Solid Edge document",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    pub async fn se_save(
        &self,
        Parameters(args): Parameters<live::lifecycle::SaveArgs>,
    ) -> CallToolResult {
        let registered = self.backend.modeling_registry();
        let dry_run = args.dry_run == Some(true);
        let checked = off_thread(move || live::lifecycle::prepare_save(&args, &registered));
        let spec = match checked.await {
            Ok(spec) => spec,
            Err(result) => return result,
        };
        if dry_run {
            return text_result(live::lifecycle::save_dry_run(&spec), "");
        }
        let answer =
            self.run_live(move |b| b.document_save(&spec).map(live::lifecycle::save_answer));
        live_result(answer.await)
    }

    /// Close a document se_part_new created or se_open opened (`document`, e.g. "doc-1"),
    /// never saving it. A document with unsaved changes is refused unless `discard: true`,
    /// which loses them. The id and the document's sketches are then forgotten. Reports the
    /// document count before and after. `engineer` and `full` mode only.
    #[tool(annotations(
        title = "Close a Solid Edge document",
        read_only_hint = false,
        destructive_hint = true,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    pub async fn se_close(
        &self,
        Parameters(args): Parameters<live::lifecycle::CloseArgs>,
    ) -> CallToolResult {
        let spec = match live::lifecycle::prepare_close(&args, &self.backend.modeling_registry()) {
            Ok(spec) => spec,
            Err(text) => return error_result(text),
        };
        let answer =
            self.run_live(move |b| b.document_close(&spec).map(live::lifecycle::close_answer));
        live_result(answer.await)
    }

    /// Write a copy of a document se_part_new created or se_open opened (`document`, e.g.
    /// "doc-1") to a new file (`path`: absolute, in a local folder that exists; an existing file
    /// is refused and never overwritten). The extension picks the format: .stp, .step, .x_t,
    /// .igs, .stl, .jt, .pdf or .dxf for a part or sheet metal part, the same but .dxf for an
    /// assembly, .pdf, .dxf or .dwg for a draft; any other pair is refused, since Solid Edge
    /// would write a copy in its own format under the foreign name. IGES takes about 7 s, close
    /// to the default 10 s call timeout. The open document keeps its name. Checks the file
    /// afterwards (there, not empty, not a native copy, the format's own first bytes) and that
    /// the document did not change; a file that fails is left on disk. Pictures come from
    /// se_view. `dry_run: true` checks only. `engineer` and `full` mode only.
    #[tool(annotations(
        title = "Export a Solid Edge document",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    pub async fn se_export(
        &self,
        Parameters(args): Parameters<live::export::ExportArgs>,
    ) -> CallToolResult {
        let registered = self.backend.modeling_registry();
        let dry_run = args.dry_run == Some(true);
        let checked = off_thread(move || live::export::prepare_export(&args, &registered));
        let spec = match checked.await {
            Ok(spec) => spec,
            Err(result) => return result,
        };
        if dry_run {
            return text_result(live::export::export_dry_run(&spec), "");
        }
        let answer =
            self.run_live(move |b| b.document_export(&spec).map(live::export::export_answer));
        live_result(answer.await)
    }

    /// Read one property of the running Solid Edge by name: `target` "application",
    /// "active_document", or a handle se_get or se_call returned; `member` the property;
    /// `args` for an indexed property (an array of objects takes [{"handle": "obj-..."}, ...]).
    /// Checked first against the API index (by the target's live type and library) and the
    /// argument types. An object result is kept and comes back as a handle with its type;
    /// se_release gives it back. Works in every mode.
    #[tool(annotations(
        title = "Read a Solid Edge property by name",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn se_get(
        &self,
        Parameters(args): Parameters<live::generic::InvokeArgs>,
    ) -> CallToolResult {
        self.invoke(CallKind::Get, &args).await
    }

    /// Call one method of the running Solid Edge by name with positional `args`, on `target`
    /// ("application", "active_document", or a handle se_get or se_call returned). Checked
    /// first against the API index and the argument types. In readonly and engineer mode only
    /// methods known to change nothing (the collection lookup Item); in full mode any indexed
    /// method except those that open, save, close, quit, export or print (names starting
    /// Open, Save, Close, Quit, Exit, Export, Print), show file dialogs (GetOpenFileName,
    /// GetSaveAsFileName, GetTemplateFileName), change application settings
    /// (SetGlobalParameter) or run code (starting Run or StartCommand, containing Macro).
    /// For an output parameter give {"out": true} (an in out one also takes a start value);
    /// outputs come back by parameter name after the result. An array of objects takes
    /// [{"handle": "obj-..."}, ...]. Object results are kept as handles. `alerts: "off"` turns
    /// Solid Edge's question dialogs off for this call only; they are on again when it ends.
    #[tool(annotations(
        title = "Call a Solid Edge method by name",
        read_only_hint = false,
        destructive_hint = true,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    pub async fn se_call(
        &self,
        Parameters(args): Parameters<live::generic::CallArgs>,
    ) -> CallToolResult {
        self.invoke(CallKind::Call, &args.into()).await
    }

    /// Write one property of the running Solid Edge by name: `target` "application",
    /// "active_document", or a handle se_get or se_call returned; `member` the property; `value`
    /// the new value. Checked first against the API index: the property must have a put
    /// accessor and no parameters, and the value the property's declared type (a string only
    /// for text, a boolean only for a boolean, an integer or number for a number, a handle or
    /// null for an object), since Solid Edge converts a value of another type instead of
    /// refusing it. Reads the property before and after and says whether the value took; a
    /// value that reads back different is an error. Never writes properties of the application
    /// object, nor Dirty, ReadOnly or DisplayAlerts. `dry_run: true` checks and reads only.
    /// Full mode only.
    #[tool(annotations(
        title = "Write a Solid Edge property by name",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    pub async fn se_set(
        &self,
        Parameters(args): Parameters<live::generic::set::SetArgs>,
    ) -> CallToolResult {
        let request = match live::generic::set::request(&args) {
            Ok(request) => request,
            Err(text) => return error_result(text),
        };
        let index = match self.open_index() {
            Ok(index) => index,
            Err(result) => return result,
        };
        let checker = live::generic::Checker::for_set(index, self.mode, &request);
        live_result(self.run_live(move |b| live::generic::set::answer(b, &checker, &request)).await)
    }

    /// Give back object handles se_get and se_call kept: `handles` (1 to 64) or `all: true`.
    /// At most 64 are kept at once. Changes nothing in Solid Edge.
    #[tool(annotations(
        title = "Give back Solid Edge object handles",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn se_release(
        &self,
        Parameters(args): Parameters<live::generic::ReleaseArgs>,
    ) -> CallToolResult {
        let request = match live::generic::args::release(&args) {
            Ok(request) => request,
            Err(text) => return error_result(text),
        };
        live_result(self.run_live(move |b| live::generic::release_answer(b, &request)).await)
    }

    /// List a collection of the running Solid Edge in one call: `target` ("application",
    /// "active_document", or a handle se_get or se_call returned) must be a type the API index
    /// gives Count and Item. Reads Count, then Item(i) from `start` (default 1) for at most
    /// `limit` items (default 20, at most 100), and for each item its type and the values of
    /// `properties` (default ["Name"], at most 5) where the index has them for that type.
    /// Items are not kept unless `keep` is true. Changes nothing. Works in every mode.
    #[tool(annotations(
        title = "List a Solid Edge collection",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn se_items(
        &self,
        Parameters(args): Parameters<live::items::ItemsArgs>,
    ) -> CallToolResult {
        let spec = match live::items::spec(&args) {
            Ok(spec) => spec,
            Err(text) => return error_result(text),
        };
        let index = match self.open_index() {
            Ok(index) => index,
            Err(result) => return result,
        };
        let checker = live::items::ItemsChecker::new(index, self.mode);
        live_result(self.run_live(move |b| live::items::answer(b, &checker, &spec)).await)
    }
}

/// The result of a live tool whose answer is text or the text of an error result.
fn live_result(
    (result, dialog): (Result<Answer, BackendError>, Option<DialogInfo>),
) -> CallToolResult {
    match result {
        Ok(Ok(text)) => text_result(text, ""),
        Ok(Err(text)) => error_result(text),
        Err(err) => error_result(live::error_text(&err, dialog.as_ref())),
    }
}

/// Run a tool's checks on tokio's blocking pool (they look at files, which can be on a slow
/// drive); their refusal, or a check that stopped, as the error result.
async fn off_thread<T: Send + 'static>(
    check: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, CallToolResult> {
    match tokio::task::spawn_blocking(check).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(text)) => Err(error_result(text)),
        Err(err) => Err(error_result(format!("The check stopped unexpectedly: {err}"))),
    }
}

/// Check the sources of `se_sdk_install`: one to [`MAX_INSTALL_SOURCES`], each an absolute path
/// of at most [`MAX_SOURCE_PATH_BYTES`].
fn check_sources(sources: &[String]) -> Result<Vec<PathBuf>, String> {
    if sources.is_empty() {
        return Err(
            "Give `sources`: the absolute paths of the downloaded archives or folders.".to_owned()
        );
    }
    if sources.len() > MAX_INSTALL_SOURCES {
        return Err(format!(
            "{} sources given; at most {MAX_INSTALL_SOURCES} per call.",
            sources.len()
        ));
    }
    let mut out = Vec::with_capacity(sources.len());
    for source in sources {
        check("sources", source, MAX_SOURCE_PATH_BYTES)?;
        let path = Path::new(source.trim());
        if !path.is_absolute() {
            return Err(format!(
                "\"{source}\" is not an absolute path; give the full path of the download."
            ));
        }
        out.push(path.to_path_buf());
    }
    Ok(out)
}

/// Pick the home and install (runs on the blocking pool).
fn install_for_tool(
    settings: &SdkSettings,
    sources: &[PathBuf],
    replace: bool,
) -> Result<sdk::InstallOutcome, String> {
    let target = match &settings.explicit {
        Some(path) => sdk::explicit_target(path, paths::SDK_ENV)?,
        None => InstallTarget::Chosen {
            choice: sdk::choose(
                settings.install_root.as_deref(),
                settings.user_home.as_deref(),
                None,
            )?,
            install_root: settings.install_root.clone(),
            install_origin: settings.install_origin(),
        },
    };
    Ok(sdk::install(sources, &target, replace, "`replace: true`"))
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

/// Run the MCP server on stdin/stdout until the client disconnects. On a clean end, turns Solid
/// Edge's question dialogs back on when they are off (best effort, at most one call timeout,
/// [`crate::alerts`]).
///
/// # Errors
///
/// A message when the runtime cannot start or the protocol start-up fails.
pub fn serve_stdio(options: ServerOptions, backend: Arc<dyn Backend>) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start the async runtime: {e}"))?;
    let limit = backend.call_timeout();
    let served: Result<(), String> = runtime.block_on(async move {
        let server = SolidEdgeServer::with_backend(options, Arc::clone(&backend));
        let guarded = server.alerts.is_some();
        let running = server
            .serve(rmcp::transport::stdio())
            .await
            .map_err(|e| format!("the MCP session did not start: {e}"))?;
        running.waiting().await.map_err(|e| format!("the MCP session failed: {e}"))?;
        if guarded {
            alerts::restore_on_exit(backend).await;
        }
        Ok(())
    });
    // Work still on the blocking pool (a cancelled call's COM work, a restore that timed out)
    // holds shutdown for at most one more call timeout.
    runtime.shutdown_timeout(limit);
    served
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
