# solidedge-mcp

The MCP server binary, `solidedge-mcp`, over stdio, on the official [`rmcp`](https://crates.io/crates/rmcp) crate. Phase 1 in [`docs/plan.md`](../../docs/plan.md): the command line, five read-only lookup tools over the local API index built by `se-index`, and two tools for the optional SDK. Phase 2 adds read-only live tools over the running Solid Edge: `se_status`, `se_documents`, `se_document`, `se_properties`, `se_variables`, `se_occurrences`, `se_bom`, `se_selection`, `se_features` and `se_drives`. A first modeling slice, pulled forward from phase 6 and offered only in `full` mode, adds `se_part_new`, `se_sketch`, `se_extrude`, `se_revolve`, `se_cut_extrude`, `se_cut_revolve`, `se_hole`, `se_view`, `se_variable_set` and `se_drawing` ([Modeling tools](#modeling-tools)). The permission modes (`SE_MCP_MODE`) are parsed already, because the SDK install tool is the first tool that writes.

## Command line

```text
solidedge-mcp index build [--install <folder>] [--sdk <path>] [--index <file>] [--quiet]
solidedge-mcp index build --idl <folder> [--sdk <path>] [--index <file>] [--quiet]
solidedge-mcp index stats [--index <file>]
solidedge-mcp sdk status [--sdk <path>] [--install <folder>]
solidedge-mcp sdk install <archive or folder>... [--sdk <home>] [--install <folder>] [--replace]
solidedge-mcp serve [--index <file>]
```

- Exit codes: 0 success, 1 the command failed, 2 the command line was wrong.
- `index build` reads every type library of the installation (Windows; `--install`, `SE_MCP_INSTALL`, else the registry), skips and reports a library that fails to read, and fails only when none could be read. `--idl <folder>` reads `*.idl` files instead (a developer option); the SDK lookup then uses `SE_MCP_INSTALL` but never the registry. The report goes to stdout, progress to stderr (`--quiet` drops it). The build is atomic: a failure leaves the previous index as it was.
- The SDK is found by `index build` itself, in this order: `--sdk <path>` or `SE_MCP_SDK` (the SDK home, a folder holding an `SDK` folder, the help file `sesdk.chm`, or an already extracted help folder, contents file optional; a folder named this way that holds help pages counts as extracted help even next to other parts such as `API_Samples`; naming the help file does not make the other pages in its folder help), else `<install root>\SDK` when it holds at least one part, else the per-user SDK folder (`%LOCALAPPDATA%\solidedge-mcp-rs\SDK`) when it holds at least one part, else none; `sdk status` and `se_sdk_status` use the same rule, and when both folders hold parts the installation's wins and the status says the per-user one is ignored. An explicit path that does not exist is an error (exit 1, naming the path). Each part is optional and independent:
  - the help file is decompiled with the system's `hh.exe` into the help cache (`SE_MCP_HELP_CACHE`, else `%LOCALAPPDATA%\solidedge-mcp-rs\help-cache`): about a minute the first time, cached after that. Every decompile is checked against the list of pages the help file itself holds before it is cached; `hh.exe` cannot write files whose path is longer than 257 characters, so a help cache folder with a very long path gives an incomplete decompile, which is not cached and reported with the advice to set a shorter `SE_MCP_HELP_CACHE`. An extracted help folder is used as is (and stands in when decompiling fails). A failed decompile never fails the build: the index is built without help pages and the report says why and what to do;
  - `API_Samples\Samples` (C# and Visual Basic) and `Sample_Programs` (C#, Visual Basic, classic Visual Basic and C++) are indexed as samples; sample programs have ids `programs/<project>/<path>`;
  - the report and `index stats` list the SDK parts used, the parts found but not indexed (`Advanced`), and one line per missing part saying where it belongs in the SDK home.
- `sdk status` prints the SDK home (or the places tried), each part found or missing, and the next step. The next step of `sdk status`, `sdk install` and the SDK tools names the `index build` command (and `sdk status` also the `sdk install` command) that finds the same home: with `--sdk "<path>"` or `--install "<root>"` when that flag selected it, or the bare command with `SE_MCP_SDK` / `SE_MCP_INSTALL` still set (or the flag form) when the variable did. Paths are quoted by the Windows rules (a trailing backslash is doubled before the closing quote), so the command pastes as printed. `se_sdk_status` leaves out the installation path when the SDK it reports is the per-user one. It exits 0 whenever it could report, also with nothing installed.
- `sdk install` identifies each source by its structure (the SDK archive, the sample-programs archive, an extracted folder of either, the help file), picks the home (`--sdk` or `SE_MCP_SDK`, which must name a folder here, not the help file; else `<install root>\SDK` when writable, else the per-user SDK folder, saying why and suggesting an elevated prompt for the conventional place; the per-user folder, and so `LOCALAPPDATA`, is needed only in that last case), unpacks through a staging folder with every entry checked, and prints per source what was placed, skipped (already there; `--replace` replaces), left out (`Left out (not SDK parts): ...`: top-level entries such as the SDK's readme, never written into the home) or refused. Exit 1 when any source failed; parts already placed stay, and running it again retries the failed sources. It never downloads anything.
- The index is `--index`, else `SE_MCP_INDEX`, else `%LOCALAPPDATA%\solidedge-mcp-rs\index.db`.
- The index records its provenance: source kind, tool version, build time, the full paths of the signature source, help folder, samples and sample-programs folders and SDK home, the SDK parts used and missing, the help source kind (`compiled` or `extracted`) and why help failed when it did. The index is local to the user, so full paths are kept for `index stats`; the lookup tools never print them. Schema version 2 (sample programs); an index of an older version gets the "rebuild" message.
- `serve` writes nothing but protocol frames to stdout (stderr: fatal start-up errors, and a warning when `SE_MCP_MODE` has an unknown value). It starts without an index and opens the index afresh for every tool call: on Windows a file SQLite holds open cannot be replaced, so keeping it open would make every rebuild fail while the server runs. A rebuilt index is therefore picked up without a restart.

## Permission modes

`SE_MCP_MODE` is `readonly` (the default), `engineer` or `full`, compared after trimming and ignoring case; empty counts as unset, and any other value fails closed to `readonly` with a warning on stderr. Today the mode decides two things: `se_sdk_install` is offered only in `engineer` and `full`, and the eleven modeling tools (`se_part_new`, `se_sketch`, `se_extrude`, `se_revolve`, `se_cut_extrude`, `se_cut_revolve`, `se_hole`, `se_view`, `se_variable_set`, `se_feature_suppress`, `se_drawing`) only in `full`. A tool a mode does not offer is removed from the tool router, so it is neither listed nor callable.

## Tools

The five lookup tools are annotated read-only, non-destructive, idempotent and closed-world. Names are case-insensitive. Every string argument is length-capped (256 bytes, 1024 for a search query) and every limit is clamped; a result is at most 24,000 characters (`render::MAX_RESULT_CHARS`), cut at a line boundary with a note on how to get the rest.

| Tool | Arguments | Returns |
|---|---|---|
| `se_api_search` | `query`, `library?`, `kinds?` (`type`, `member`, `enum`, `enum_value`, `topic`, `sample`), `limit?` (20, max 50), `offset?` | One line per hit (kind, qualified name or signature, one-line description, library), the total, a next-offset line; suggestions when nothing matches |
| `se_api_type` | `name`, `library?`, `members?` (`properties`, `methods`, `events`), `limit?` (100, max 300), `offset?` | Header (kind, library, twin names, description), then members grouped with signatures; the candidates when the name is in several libraries |
| `se_api_member` | `type`, `member`, `library?` | Signature, dispatch id, access, parameters, return type, description, remarks, examples (each cut at 4,000 characters), see-also |
| `se_api_enum` | `name?`, `value?`, `library?`, `limit?` (200, max 500) | An enumeration's values, or the constants matching a name or number across enumerations |
| `se_api_guide` | `id?`, `title?`, `parent?`, `sample?`, `limit?` (200, max 600), `offset?` | The contents, an entry's children, a topic's text with fenced code, a sample file, or a project's file list; with no arguments the contents plus the API sample projects and the sample programs |
| `se_sdk_status` | none | The SDK home, each part found or missing, the next step (read-only, idempotent) |
| `se_sdk_install` | `sources` (1 to 16 absolute paths), `replace?` (default false) | Per source what was placed, skipped, left out (not SDK parts) or refused; the home and why it was chosen. Only in `engineer` and `full` mode; annotated not read-only, not destructive (it replaces nothing without `replace`), not idempotent, closed-world |
| `se_status` | none | Whether Solid Edge runs and is attached, its name and version, whether it is visible, the active document (name and type), the document count, whether a dialog holds it, the permission mode and whether the API index is built. "Not running", "busy", "no answer within N ms" and "connection lost" are normal answers that say what to do |
| `se_documents` | `limit?` (200, max 1000), `offset?` (0) | One line per open document: name, type in words, and `active`, `modified`, `read-only` when they apply (or "unknown"); which documents the answer holds and the `offset` of the rest. Names only, no paths |
| `se_document` | `name?` | One document with its type, flags and full path: by name (whole, ignoring case like Windows file names), by full path when `name` holds `\` or `/`, else the active one |
| `se_properties` | `document?`, `set?`, `limit?` (100, max 500), `offset?` (0) | Without `set`: the document's property sets, each with its number of properties. With `set` (a set's name, whole, ignoring case): its properties as `name = value (type)`. Documents of every type but the viewers |
| `se_variables` | `document?`, `filter?`, `limit?` (100, max 500), `offset?` (0) | The variable table of a part, sheet metal or assembly document (also weldment and synchronous ones): per entry its name, variable or dimension, value, units type, formula and exposed name. `filter` keeps names containing the text, ignoring case |
| `se_occurrences` | `document?`, `depth?` (1, max 8), `limit?` (200, max 1000), `offset?` (0), `from?`, `paths?` (false) | The occurrence tree of an assembly, depth-first in tree order, one row per occurrence indented by level: its path (`2/5` is the fifth sub-occurrence of the second top-level occurrence), name, referenced file name (full path with `paths: true`), and flags: `assembly of N sub-occurrences`, `quantity N` when not 1, `hidden`, `reference only`, `not in reports`, or the field followed by "unknown" |
| `se_bom` | `document?`, `levels?` (`all`, or `top`), `limit?` (200, max 1000), `offset?` (0), `max_occurrences?` (2000, max 10000), `paths?` (false) | One row per distinct referenced file, sorted by file name ignoring case, with its total quantity and whether it is an assembly; what was left out and why; the `offset` of the rest |
| `se_selection` | `document?`, `limit?` (100, max 500), `offset?` (0) | What is selected in a document: how many objects, and per object its position, its type in words (or `object type N`) and its name, or `(unnamed)`. Documents of every type but the viewers |
| `se_features` | `document?`, `limit?` (200, max 1000), `offset?` (0) | The feature list of a part or sheet metal document in tree order: per feature its position, name, type in words (or `object type N`) and the flags it answers: `suppressed`, `failed`, `warning`, `rolled back`, `synchronous` |
| `se_drives` | `document?`, `name?`, `formula?` (needs `name`), `depth?` (3, max 10), `limit?` (200 lines, max 1000), `paths?` (false) | Reads the variable table of every open document (`document`, else the active one, first). Without `name`: the loops first, each as one shortest loop (`Top.asm: A1_Width -> Post.par: REF_W -> Top.asm: A1_Width`, each name using the next); then per document its entries, how many have a formula and how many link to another file; the inputs (no formula, used by others, most used first); and warnings. With `name` (a name or system name of that document): whether it is in a loop, then what drives it and what follows it as trees, a node met again shown once and then marked `(shown above)`. With `formula` too: whether giving it that formula would close a loop, across files too. File names only, unless `paths` |
| `se_part_new` | `dry_run?` | Creates a part document in ordered modeling and returns its id (`doc-1`, ...); at most 6 per session; never saved or closed by the server. `full` mode only |
| `se_sketch` | `document`, `plane` (1 to 3), `units` (`in` or `mm`), `elements` (1 to 64 lines, arcs and circles), `axis?`, `equal?`, `dimension_names?` (`element`, `kind` `length`, `diameter` or `radius`, `name`, `formula?`), `dry_run?` | A closed profile on a base reference plane and its id (`sketch-1`, ...): the relations and dimensions added and refused, the dimensions named (with both sizes when a formula changed one) and those not named with the reason, and whether Solid Edge reports it fully defined, `UNDER-DEFINED`, or did not say. `full` mode only |
| `se_extrude` | `document`, `sketch`, `distance`, `units`, `side?` (`right`, `left`, `symmetric`), `dry_run?` | A finite extruded protrusion, then the feature list re-read: the new entry's name, type and status (an error result when it is not OK), the body volume and its shell count. `full` mode only |
| `se_revolve` | `document`, `sketch` (with an axis), `angle_deg` (above 0, at most 360), `side?`, `dry_run?` | A finite revolved protrusion, re-read like `se_extrude`. `full` mode only |
| `se_cut_extrude` | `document`, `sketch`, `distance` and `units`, or `through_all: true`; `side?` (`right`, `left`, and `symmetric` for a `distance` only), `dry_run?` | An extruded cutout into a part that has a body, re-read like `se_extrude`, plus the volume before and the volume removed. An error result when the cutout's status is not OK or the volume did not go down: the cutout stays in the feature list and the text says to try the other side. `full` mode only |
| `se_cut_revolve` | `document`, `sketch` (with an axis), `angle_deg` (above 0, at most 360), `side?`, `dry_run?` | A finite revolved cutout, reported like `se_cut_extrude`. `full` mode only |
| `se_hole` | `document`, `plane` (1 to 3), `units`, `at` (1 to 16 centres `{x, y}`), `diameter`, `kind?` (`simple`, `counterbore`, `countersink`), `counterbore_diameter?` and `counterbore_depth?`, `countersink_diameter?` and `countersink_angle?` (60 to 120 degrees, 82 by default), `depth` or `through_all: true`, `bottom_angle?` (a V bottom, with a `depth` only), `side?` (`right`, `left`), `dry_run?` | Hole features in a part that has a body, one per centre: each hole's name, place, status and the variables of its two driving dimensions (a coordinate of zero is not driven, and the text says so), the volume it removed, the calculated volume for a hole with a depth and a note when a hole removed less, then the body volume before and after and its shell count. A hole that removes nothing is deleted again and is an error result that names the likely causes and the holes added before it. Tapped holes are refused. `full` mode only |
| `se_view` | `document`, `view?` (`iso`, `dimetric`, `trimetric`, `top`, `front`, `right`) | Two content blocks: a short text (document, view, picture size) and a 1280 x 960 PNG image of the window after the view is applied and fitted. Annotated not read-only (it changes the window), not destructive, idempotent. `full` mode only |
| `se_variable_set` | `document`, `name`, `formula?` or `value?`, `units?` (`in`, `mm`, `deg`, `none`; needed with `value`, and with a `formula` it says what a new variable is, a distance by default), `dry_run?` | Adds the variable when the name is new, otherwise edits the variable or named dimension, and says which; the variable and what follows it directly with their new values, the body volume before and after, and failed features (an error result). A loop, a value for an entry with a formula, a unit of another kind and a link to another file are refused with nothing changed, and Solid Edge's own refusals are put in words. Annotated not read-only, not destructive, idempotent. `full` mode only |
| `se_feature_suppress` | `document`, `feature` (its name as `se_features` prints it, whole, ignoring case), `suppressed?` (true or false) or `formula?` (1 suppresses, 0 brings back; `""` removes the formula), `name?` (a new name for the suppress variable), `dry_run?` | Suppresses the feature or brings it back by hand, or gives its suppress variable a formula, and says which; the feature's state before and after, the suppress variable as read back, the variables its formula uses, the body volume before and after ("none read" when the base feature is suppressed and there is no body), and features now failed (an error result). A state by hand for a variable with a formula, a loop and a new name that is taken are refused, and Solid Edge's own refusals are put in words. Annotated not read-only, not destructive, idempotent. `full` mode only |
| `se_drawing` | `document`, `sheet?` (`A`, `B` (default), `C`, `D`, `A4`, `A3`, `A2`, `A1`; all wide), `scale?` (paper over model, 0.001 to 100), `dimensions?` (true), `pdf?` (a new absolute path ending in `.pdf`), `dry_run?` | A new draft document of a part with a body: front, top and right views (third angle) and an isometric view. Two content blocks: a text (sheet and size, border, scale and whether the views fit, each view with its origin, scale and whether it has geometry, the number of dimensions retrieved, the PDF's path, and that the draft is open, unsaved and never saved or closed by the server) and a PNG picture of the sheet's views and dimensions. At most 6 drafts per session. Annotated not read-only, not destructive, not idempotent. `full` mode only |
| `se_links` | `file` (absolute path of an .asm, .par, .psm, .dft or .pwd), `depth?` (1, max 10), `folder?` (absolute), `limit?` (500, max 2000 files) | The tree of linked files through Design Manager, depth first, one row per link: its place (`2/1`), its path (relative to `folder`, or to the file's folder, when inside it; in full outside), its status (`found`, `NOT FOUND at the link (status 6)`, `status N`), and `not on disk`, `Solid Edge opens ... next to its parent instead`, `OUTSIDE the folder`, `(shown above)` for a file already walked, or how many links lie below the last level. Then totals, the copy-trap warning, and the cost. Stops after the file limit or two minutes and says so. Read-only, every mode |
| `se_links_repoint` | `file`, `folder` (absolute, not a drive root, not on a network drive), `changes` (1 to 200 of `{from, to}`), `apply?` (false) | Every path and change is checked before the first write: `file` and each `to` exist inside `folder` (canonical, so `..`, links and junctions cannot lead out), `file` is writable and not open anywhere (opened alone for a moment), `to` has the extension of the old target, each `from` names exactly one link (else the candidates are listed), no link twice, no chains or swaps. Without `apply` a dry run lists old -> new. With it, each change is sent (`Replace`, then `SaveAllLinks`), the file opened again and the link re-read; the first change that does not take stops the rest, and the answer lists what changed, what failed, what was not sent, and the `changes` that point the links back. Annotated destructive. `full` mode only |

The tools never print paths, with two exceptions: the SDK tools exist to tell the user where the SDK is, so `se_sdk_status` shows the SDK home (and the places it looked when there is none) and the part names, and `se_sdk_install` shows the home and the sources it was given; and `se_document` exists to show one open document's full path (and, when a name matches several open documents, its error lists their full paths so one can be picked). `se_documents` prints names only. `se_occurrences` and `se_bom` print the file names occurrences reference, and their full paths only when called with `paths: true`. `se_sdk_install` reads only the paths it is given and writes only below the SDK home (`se_index::sdk` enforces both); it does not rebuild the index (that takes a minute and is the user's call): its answer says to run `solidedge-mcp index build`. The install runs on tokio's blocking pool: rmcp runs a synchronous tool function inline on the runtime thread, and the server's runtime has one thread, so a several-second unpack would otherwise stall every other message.

`se_links` and `se_links_repoint` print paths too: the user names the files by path, and the answer must say where each link leads. Inside the folder they are shown relative to it. Design Manager names a file of the same name next to the document first, else the stored path, so a file copied elsewhere can show other links than the original: read the copy before repointing it. A `\\server\share` path is refused (give the mapped drive letter), and a link to a server other than the document's own is marked and not looked up, since a lookup signs in to whatever server the file names.

A missing index gives a normal answer with the command that builds it. Bad input (an over-long name, nothing to look up, a relative source path, arguments that do not fit the schema) gives an error result and the server keeps running.

## Live tools

`se_status`, `se_documents` and `se_document` are offered in every mode, annotated read-only like the lookup tools, and read the running Solid Edge through the `backend::Backend` trait: plain owned data in, plain owned data out, one error type with a stable set of kinds (not running, busy, timeout, disconnected, not found, unsupported, failed). The shipped implementation, `backend::ComBackend`, drives `se_com::automation::Session`:

- The session starts on the first live tool call, never when the server starts, so the lookup tools work without Solid Edge; it lives as long as the server. It attaches to the running Solid Edge and never starts one.
- Each call to Solid Edge times out after `SE_MCP_TIMEOUT_MS` milliseconds (default 10000, clamped to 100 to 600000; a value that is not a number gives a warning on stderr and the default). After a timeout Solid Edge counts as busy until the late call returns.
- It only reads: property gets of the application (`Name`, `Version`, `Visible`, `ActiveDocument`, `Documents`), the documents collection (`Count`, `Item`) and each document (`Name`, `FullName`, `Path`, `Type`, `Dirty`, `ReadOnly`); `se-com` itself reads the application's `hWnd` once per attach for its dialog probe. `Item(index)` is read as a property first and called as a method only when that is refused; Solid Edge 2026 refuses the property read, so it is called. A member Solid Edge does not answer makes that field "unknown"; it never fails the tool. The active document's name and type come from the one object `ActiveDocument` returned.
- Which listed document is active is proven, never guessed: `se-com` offers no object identity (the same object returned twice gets two unrelated handles), so a document is active when its full path equals the active one's, or, for a document never saved, when no other document of a list covering all open documents could have its name. Otherwise its `active` is unknown.
- Every object handle a call obtains is released before the call returns (also on errors); a release refused because Solid Edge is busy is retried at the start of the next call.
- Live calls run one at a time on tokio's blocking pool, so a slow Solid Edge does not stall the server: it keeps answering other requests meanwhile (tested). At most two more live calls wait for their turn, each for at most the call timeout; any beyond that are answered at once that Solid Edge is busy, so overlapping requests never pile up threads.
- When a call finds Solid Edge busy or gets no answer, the server asks `se-com`'s dialog probe (`Session::dialog_state`, which looks at the main window without waiting for the stuck call; `ComBackend` holds the lock that serialises calls apart from the one that guards the session, so the probe never waits behind a call) and says what it found: a dialog by title and window class, a disabled main window, a main window that is not responding, no dialog, or that it cannot tell. Titles are escaped and capped like document names. `se_status` shows the probe on every successful answer too.
- Reading a document costs eight requests to Solid Edge (`Item`, six properties, the release; about 0.5 ms each when Solid Edge is idle), so `se_documents` lists 200 documents by default and at most 1000 from `offset` (0-based) on; only that window is read. An answer that would pass the 24,000-character cap stops on a whole row, and its last lines always say which documents remain and the `offset` that gets them.
- `se_document` with a bare name searches up to 1000 documents. A single match counts only when every open document was searched and read; otherwise the answer says how many were searched and gives the match's full path to ask for instead. A full path is always unique (Solid Edge does not open a file twice).

`se_occurrences` and `se_bom` choose their document like `se_properties` and `se_variables`: the active one, or the one `document` names, handed to the backend as its listed position and identity, checked on the very object that is then read (a document closed, replaced or joined by a namesake in another folder meanwhile is refused as not found, never read in its place):

- An assembly, weldment assembly or synchronous assembly is read; any other document is an error such as `"Widget.par" (part) cannot be read by se_occurrences: it reads assembly documents (...)`, after reading only its identity and type. No active document is an error too.
- They read only property gets plus `Item(index)` of the occurrence collections, which the type libraries declare as a method and which is called as one: after the shared document check, the document's `Occurrences`; each collection's `Count`; a top-level occurrence's `Name`, `OccurrenceFileName`, `Quantity`, `Visible`, `Subassembly`, `ReferenceOnly`, `IncludeInBom` and `SubOccurrences`; a sub-occurrence's `Name`, `SubOccurrenceFileName`, `Visible`, `Subassembly`, `ExcludeFromReports` and `SubOccurrences` (sub-occurrences have no quantity or reference-only state of their own). They never read `OccurrenceDocument` or `SubOccurrenceDocument`, which hand out the referenced document itself; the file name strings say which file is referenced. Suppression is not an occurrence property in the type libraries and is not shown. `se_bom` takes no property columns: no occurrence member was found that reads a file's properties without its document.
- An occurrence costs one `Item` call, five to seven gets and a release, and an assembly two more calls for its sub-occurrences and their count (about 0.5 ms each when Solid Edge is idle), so both tools cap the occurrences they READ, not only what they print. `se_occurrences` reads 200 by default and at most 1000; when the cap or the 24,000-character size limit stops it, the last lines name the occurrence to go on from (`call again with from="3/2/1" and depth=3`): a position, the one after the last row shown, so an occurrence Solid Edge did not return keeps its row (counted in the footer) and is neither repeated nor skipped. A resume goes down to that occurrence through the indexed collections (a few calls per level) and walks on in tree order from there, through the rest of the tree, so no occurrence is read twice across pages; an offset over the flattened order would have to read every earlier occurrence again to count them. `offset` starts at a top-level occurrence (`offset: 4` is `from: "5"`); `from` must not be deeper than `depth`, and an assembly at the last level shown says how many sub-occurrences it has.
- `se_bom` reads at most `max_occurrences` (2000 by default, at most 10000) and says so when that cut the totals. `levels: "all"` (the default) descends to the parts, at most 32 levels; sub-assemblies are rows of their own as well as expanded. A top-level occurrence's `Quantity` multiplies everything below it, and every answer says so in one footer line: that `Quantity` is a per-occurrence multiplier is read from the type library's description and is not yet confirmed on a real assembly. Each sub-occurrence counts once; a quantity Solid Edge does not give (or gives below 1) counts as 1 and is counted in a note. Files are told apart by the whole file string ignoring case; two files of one name in different folders are two rows, marked so. Occurrences that are reference only, not included in reports (`IncludeInBom` false) or excluded from reports (`ExcludeFromReports` true) are left out with everything below them, unread, and counted. The rows are paged with `offset` and `limit`; each page reads the assembly again.
- Each answer ends with `Read N occurrences in T ms (C calls to Solid Edge).`: the occurrences read (also ones left out), every get and method call of the read, and its time, measured around the backend read.

Document types are shown in words from the type number: 1 part, 2 draft, 3 assembly, 4 sheet metal, 5 "unspecified type", 6 weldment, 7 weldment assembly, 8 synchronous part, 9 synchronous sheet metal, 10 synchronous assembly, 11 assembly viewer, 12 part viewer, 13 draft viewer; any other number as `type <n>`. Names are shown in double quotes with control and invisible formatting characters escaped (`\u{1b}`) and cut after 260 characters.

Example answers (invented names):

```text
Solid Edge: running, attached.
Application: Solid Edge, version 1.2.3
Visible: yes
Active document: "Frame.asm" (assembly)
Open documents: 3
Dialog: none open
Permission mode: readonly
API index: present (the se_api_* lookup tools answer from it)
Next: se_documents lists the open documents; se_document shows one (the active one by default) with its full path.
```

```text
3 open documents:
- "Widget.par": part, modified
- "Frame.asm": assembly, active
- "Plate.psm": sheet metal, read-only
Next: se_document with `name` shows one document with its full path.
```

With more documents than fit, `se_documents` says which it holds and how to get the rest (here `{"offset": 200}` on 250 open documents):

```text
250 open documents; documents 201 to 250 (offset 200):
- "Bracket.par": part
...
Next: se_document with `name` shows one document with its full path.
```

and a first page ends with `More: documents 201 to 250 are not shown; call again with offset=200.` (with "(this answer reached its size limit)" when long names, not `limit`, cut it).

```text
Document "Plate.psm"
Type: sheet metal
Active: no
Modified: no
Read-only: yes
Full path: C:\Work\Plate.psm
```

A bare name that matches one document of an incomplete search is refused:

```text
"Plate.psm" matches one open document, but only 1000 of the 1250 open documents were searched, so another may have the same name. Call again with `name` set to its full path: C:\Work\Plate.psm
```

When Solid Edge is busy or silent, the answer says what the dialog probe found (in `se_status` as the second line, in the document tools after the error):

```text
Solid Edge is busy (it refused Documents.Count for 9000 ms). Solid Edge is showing a dialog titled "Options" (window class #32770); close it, then try again.
Solid Edge did not answer Documents.Count within 10000 ms (SE_MCP_TIMEOUT_MS). No dialog was detected; it may be busy with a long operation. Try again when it is idle.
Solid Edge is busy (this server is already reading it for another request and 2 more are waiting). Its main window is not responding; wait until it responds, then try again.
```

A successful `se_status` shows the probe as `Dialog: none open`, `Dialog: a dialog titled "Options" (window class #32770) is open; Solid Edge waits until it is closed`, `Dialog: none found, but the main window is disabled`, `Dialog: unknown; the main window is not responding` or `Dialog: unknown (<why>)`.

```text
Occurrences of "Frame.asm" (assembly), 2 levels: 3 at the top level.
- 1 "Base.par:1", file "Base.par"
- 2 "Hinge.asm:1", file "Hinge.asm", assembly of 2 sub-occurrences
  - 2/1 "Pin.par:1", file "Pin.par"
  - 2/2 "Pin.par:2", file "Pin.par", hidden
- 3 "Bolt.par:1", file "Bolt.par", quantity 4
Read 5 occurrences in 3.1 ms (40 calls to Solid Edge).
```

A capped read ends with ``More: the read stopped after 200 occurrences (`limit`, at most 1000); call again with from="7/3" to go on.``

```text
Bill of materials of "Frame.asm" (assembly), all levels: 4 distinct files:
- "Base.par": 1
- "Bolt.par": 4
- "Hinge.asm": 1, assembly
- "Pin.par": 2
Left out: 1 occurrence marked reference only or not in reports, with what it contains.
Totals: each top-level occurrence's Quantity multiplies everything in its subtree; each sub-occurrence counts once.
Read 6 occurrences in 2.7 ms (37 calls to Solid Edge).
```

A document never saved shows `Full path: none (never saved)`. When Solid Edge is not running, `se_status` answers `Solid Edge: not running (...)` with "Start Solid Edge, then call se_status again; this server never starts it.", and the document tools give an error result saying the same.

### Properties and variables

`se_properties` and `se_variables` read one open document: the active one, or the one `document` names, chosen exactly as `se_document` chooses by `name` (the same rules, the same errors, which name `document`). The chosen document is handed to the backend as its position in that list with its listed full path (or, never saved, its name); the backend takes the document at that position, checks that identity on the very object it then reads, and refuses with "the documents changed while reading; call again" when a document was closed, replaced or joined by a namesake in between, so another document is never read in its place. They print no path, except the full paths listed when a bare name matches several documents. A document of a type they do not read is an error result that names the types that work; so is "no document is active".

- `se_properties` without `set` lists the property sets with their sizes; with `set` it finds the set by name (whole, ignoring case; up to 256 sets are searched, and the error for a missing set lists the names) and lists its properties. Values go through `se-com`'s value model: text in quotes, integers, numbers, booleans, dates as ISO text (`2026-01-02T06:00:00`; they are the stored local time with no zone, and the answer says so), exact decimals, `empty`; a value of a type the model cannot convert shows as `(unsupported type 0x2011)` and never fails the set. Names are cut after 260 characters and values after 1,000, each with a note giving the full length; the backend itself keeps at most 4,096 characters of any string.
- `se_variables` lists what Solid Edge's variable table shows: the variables collection's `Query` for every named variable and dimension. When the query is not answered it falls back to the collection itself (variables only, unnamed internal ones included) and says so. Per entry: its display name (else its name), `variable` or `dimension`, its value as Solid Edge stores it, in internal units, not converted to the document's display units, the units type in words from the type libraries' unit-type enumeration (`distance`, `angle`, `density`, `scalar`, ...; an unknown number as `units type <n>`), the formula when it has one, and `exposed as "<name>"` when it is exposed as a custom property. With `filter`, the first 2000 entries' names are scanned, only the matches in the window are read in full, and the answer says how many matched and when the scan did not reach the end.
- Only the window `offset..offset + limit` is read from Solid Edge (100 rows by default, 500 at most); the answer is cut on a whole row under the 24,000-character cap and always ends with the `offset` of the rest. Offsets are positions in the list (with `filter`: match numbers), so an entry that cannot be read is counted in the footer, never repeated or skipped, and a window whose entries could none be read still gives the offset after it. Measured on Solid Edge 2026 with an idle session (debug build): 51 properties of 7 sets in 7 calls took about 3.3 ms per property, each call's search for the document and the set included; a variable table of 2 entries took 17 ms in one call. A property costs three requests (`Item`, `Name`, `Value`), a variable-table entry seven or eight.
- They read only: the document's `Properties` and `Variables`; `Count` and `Name` of the property sets; `Name` and `Value` of a property; `Type`, `DisplayName`, `Name`, `Value`, `UnitsType`, `Formula`, `Expose` and `ExposeName` of a variable-table entry (gets); and the methods `Item(index)` (1-based) of those collections and `Query("*", 2, 3, true)` of the variables collection, which returns a new list and changes nothing. Every one of them is read-only in the installed type libraries.

```text
Property sets of "Widget.par" (part): 2
- "Summary": 2 properties
- "Custom": 4 properties
Next: se_properties with `set` lists the properties of one set.
```

```text
Property set "Custom" of "Widget.par" (part): 4 properties
- "Supplier" = "Acme" (text)
- "Mass" = 1.5 (number)
- "Released" = 2026-01-02T06:00:00 (date)
- "Blob" = (unsupported type 0x2011)
Dates are the stored local time, with no time zone.
```

```text
Variable table of "Widget.par" (part): 3 entries
Values are Solid Edge's internal values, not converted to the document's display units.
- "Width": variable = 0.05 (units: distance)
- "V7": dimension = 0.2 (units: distance); formula "Width*4"
- "Angle1": variable = 0.5 (units: angle); exposed as "Tilt"
```

```text
"Sheet.dft" (draft) cannot be read by se_variables: it reads part, sheet metal and assembly documents (also their weldment and synchronous types).
```

### Selection and features

`se_selection` and `se_features` choose their document like `se_properties` (the active one, or `document` by name or full path, checked on the very object that is then read; a replaced or closed document is refused as not found) and read only the window `offset..offset + limit`, by position in Solid Edge's collection: one row per position, so an object or feature Solid Edge does not return keeps its row (`- 4 (Solid Edge did not return this feature)`), is counted in the footer and is neither repeated nor skipped; a window of such rows only still gives the offset after it, and a page cut by the 24,000-character cap goes on after the last row shown. Names are escaped and cut like every name.

- `se_selection` reads the document's `SelectSet` (its current selection set), the set's `Count`, and per position `Item(index)` (a method, called 1-based), then the object's `Type` and `Name` (gets). Many selectable objects (faces, edges) have no name and show as `(unnamed)`. The selection set's other methods (`Add`, `Remove`, `RemoveAll`, `AddAll`, `Copy`, `Cut`, `Delete`, the display ones) are never called. The session can also report an object's type name from its type information, but the backend's automation seam does not offer that call, so only the `Type` number is used.
- `se_features` reads a part or sheet metal document's `DesignEdgebarFeatures`, which the type libraries describe as the edge bar's ordered features, updated with history changes, then `Count`, `Item(index)` and per feature `Name`, `Type`, `Status` (its optional out-value not passed), `Suppress` and `ModelingModeType` (gets only; `Name` and `Suppress` are never put). `Models` -> `Model.Features` is not used: it is one model's collection of every feature, described without an order. That this list matches the edge bar's order is read from the description and not yet confirmed on a real part. Synchronous part and sheet metal documents are refused as the wrong kind, because the description names ordered features only; so are assemblies, drafts and weldments. Flags come from what each feature answers: `suppressed` (its `Suppress` flag or a suppressed status), `failed`, `warning` and `rolled back` from its status, `synchronous` from its modeling mode; entries that answer no status (sketches and planes may not) are counted in the footer.
- Types are shown in words from a list of 89 type numbers (54 of the feature-type enumeration, 35 of the object-type enumeration), each checked against the index built from the installed type libraries and found in no other enumeration there; any other number is shown as `object type N` with a footer line saying that `se_api_enum` with `value` names it (faces and edges, for one, answer with numbers of their own enumeration).

```text
Selection in "Frame.asm" (assembly): 3 objects selected
- 1 "Bolt.par:1": part occurrence
- 2 "Front": reference plane
- 3 (unnamed): object type 7
"object type N" is a type number this server has no word for; se_api_enum with `value` set to it names the constant.
```

```text
Features of "Widget.par" (part): 6 in tree order
- 1 "Base": reference plane
- 2 "Sketch 1": sketch
- 3 "Extrude 1": extruded protrusion
- 4 "Cut 1": extruded cutout, suppressed
- 5 "Hole 1": hole, failed
- 6 "Hole 2": hole, synchronous
2 entries shown did not answer a status (failed, warning, rolled back and suppressed are shown only when answered).
```

```text
"Frame.asm" (assembly) cannot be read by se_features: it reads part and sheet metal documents (their ordered feature list; synchronous part and sheet metal documents are not read).
```

## What drives what

`se_drives` works on variables and dimensions, never on files. A top assembly often holds the input variables, calculated variables follow them, and parts and subassemblies link back up to the assembly that drives them, so a two-way link between files (the assembly contains the part, the part links to the assembly) is normal. Only a loop between variables is an error.

- A link to another file is a formula like `@'C:\Work\Top.asm'!'1166'`: the file's full path and the source's system number in hexadecimal (`1166` is 4454, system name `V4454`; seen in lower case too). It can be part of a longer formula. A link that cannot be read is kept and shown as such; a link to a file that is not open points to `Top.asm, system name V4454 (not open)`. Nothing is opened.
- Measured in Solid Edge 2026: inside one document Solid Edge refuses a formula that closes a loop (0x80010007). A loop through two files is not refused, by a formula or a pasted link, and an update reports nothing; each update goes round the loop once more and the sizes change again (31.75 mm became 0.004 mm on the first update and 0 on the second). So a loop across files comes first in every answer, marked as an error, and the `formula` check says when Solid Edge would accept a loop. A new link is only taken when it is pasted (Edit, Paste Link); its text typed as a formula is refused (0x80010006), while a formula that uses a variable linked already is taken.
- Links follow only on an update, so a linked value can be older than its source: a formula that is one link and nothing else, whose value differs from its source's value with the same units type, is marked `not updated yet`.
- An assembly variable that follows a variable of a file the assembly contains is a warning, not an error. Containment comes from the top-level occurrences (read only for assemblies whose formulas link elsewhere), followed through open subassemblies; when they do not show it, an assembly following a part is still told, "by document type only".
- Caps: 64 documents, 1000 entries per document, 500 top-level occurrences per assembly, 20 seconds in all. A cut, a document that went away while it was read, or a table that could not be read makes the read partial, and the answer says that a loop could be missed and that Solid Edge will not catch it either.
- Loops are the strongly connected components of the graph, found without recursion; one shortest loop is printed per component.

## Modeling tools

Offered only in `full` mode. They change only documents the session created: `se_part_new` adds a part document and keeps its handle in a small registry under an id (`doc-1`, ...), and every other modeling tool takes that id, so a document the server did not create cannot be named. Sketches are kept the same way (`sketch-1`, ...). The registry is cleared when the connection to Solid Edge is lost. Every argument is checked before anything is sent: an unknown id, a sketch of another document, `se_revolve` on a sketch without an axis, an outline that is not closed and a unit other than `in` or `mm` are refused with nothing sent. Lengths go to Solid Edge in metres and angles in radians. `dry_run: true` stops after the checks; the `se_sketch` dry run lists the relations and driving dimensions it would add.

- Relations and dimensions are derived from the geometry. Each dimension is checked against the drawn size before it is made driving, and one that measures something else, or that Solid Edge finds redundant, is removed and listed as refused. Whether the sketch is fully defined is Solid Edge's own answer (`ProfileSet.IsUnderDefined`).
- After each sketch or feature the window shows the model in the iso view, fitted; a view Solid Edge refuses there does not fail the change. `se_view` shows a named view and returns a picture: Solid Edge saves the window to a new file in a folder of this process under the temporary folder, the server reads it back (at most 8 MiB, checked to be a PNG) and deletes the file and the folder, on errors too. The path is never taken from the client and never shown.
- `se_variable_set` reads the variable table's names and formulas (at most 1000 entries) and refuses a formula that would close a loop, with the whole loop printed (`Width -> TubeOD -> Width`); a name counts as used when it appears as a whole identifier, ignoring case, outside strings and not as a function name. When the table is larger, the answer says the check was partial; Solid Edge still refuses a loop itself. A value goes as text with its unit (`3 in`); an entry that has a formula takes no value, because Solid Edge would accept it and change nothing.
- `se_sketch`'s `dimension_names` names the length of a line, the diameter of a circle or the radius of an arc once it drives, then puts the formula and re-reads the size: when the formula gives another size than was drawn, the formula's size is kept and both are reported. A line whose length the loop's closure would leave open keeps its length when another line of its direction can go without one; otherwise the name is reported as not given, with the reason.
- Plane 1 maps sketch x, y to model X, Y; plane 2 to Y, Z; plane 3 to X, Z. Arcs run counter-clockwise from start to end. With side `right`, a sketch on plane 3 with a vertical axis revolves toward -Y (measured in Solid Edge 2026).
- `se_drawing` adds a draft document (`Documents.Add`), sets the sheet size and looks for a background sheet whose name holds `B-Sheet` (and so on for the other sizes) for the border and title block; when there is none, or Solid Edge refuses it, the template's border stays and the text says so. It links the part by its name (an unsaved part works), adds the front view, folds the top and right views from it and adds the isometric view on its own, all at a trial scale; then it measures each view's frame, picks the scale (`backend::drawing::layout`: the largest standard scale, 1:32 to 8:1 for ANSI and 1:50 to 10:1 for ISO, at which the three flat views with room for their dimensions stay inside the border and clear of the title block at the lower right and the revision table at the upper right), sets it and moves the views. The isometric view goes above the right view at the same or a smaller scale. A `scale` that does not fit is still used, and the text says so and names the largest one that would. The picture is the draft window saved through a temporary file, as for `se_view`; it shows the views and dimensions, not the border. The PDF shows the border and title block. Solid Edge opens a modal "overwrite?" dialog when the PDF file exists, so a path that is not absolute on a drive letter, not `.pdf`, in a folder that does not exist, a UNC or device path, a reserved device name, or a file that exists is refused before anything is sent, and Solid Edge saves to a temporary file, which is then copied to the path, created only if it still does not exist. Nothing is ever overwritten or deleted. Any error after the draft was added says that it was added and is still open. The draft's handle is not kept; the session counts its drafts (at most 6).
- The cutouts need a part with a body (a first `se_extrude` or `se_revolve`); a part without one is refused before anything changes. Solid Edge adds a cutout that misses the body, or goes away from it, without an error: the feature gets a failed status and the volume stays the same (measured in Solid Edge 2026). So the body's volume is read before and after, and a cut that lowered it by no more than a billionth of the volume is an error result; nothing is deleted, so the failed cutout stays in the feature list. Side `right` cuts the same way as a protrusion's `right`; `symmetric` puts half the depth on each side. A through-all cut goes to one side only: a symmetric one removed nothing in Solid Edge 2026, so it is refused with a pointer to a finite symmetric cut.
- `se_extrude`, `se_revolve`, `se_cut_extrude` and `se_cut_revolve` change the model with one add call, then frame the window and re-read the feature list, the body volume and the shell count. An error before the add call, or a refusal of it, means nothing was added. When the add call times out, Solid Edge may still finish it, so the error says the feature may be in the model; when a later step fails, the error says the feature was added. Both say to look at `se_features` before calling again: a second call would add a second feature. The kind of the error stays, so a timeout still comes with what the dialog probe found.
- `se_hole` places hole features, not circles cut through the part, so the kind and the sizes stay editable. Measured in Solid Edge 2026: hole data comes from `HoleDataCollection.Add(type, diameter, ...)` with type 33 (simple), 34 (counterbore, then its diameter and depth) or 35 (countersink, then `0.0`, `0.0`, its diameter and its angle in degrees; without the two zeros the countersink values are ignored and saved defaults are used), and a V bottom is put afterwards as `BottomAngle` in degrees. A hole's depth includes its counterbore and, with a V bottom, ends where the cone starts. The hole data is read back and compared with what was asked before a feature uses it. A profile with several centres (`Profile.Holes2d.Add(x, y)`) gives one hole only, and two holes sharing one hole data share its depth, so every centre gets its own profile, hole data and feature (`Holes.AddFinite(profile, side, depth, hole data)` or `Holes.AddThroughAll(profile, side, hole data)` on the first model). Each centre is held by two driving dimensions from the projected base axes, added and made driving as a sketch's are, and their variable names are reported, so `se_variable_set` moves the hole; a centre on an axis cannot take a distance of zero, so that coordinate gets no dimension and is reported as not driven. A hole off the part, into the wrong side, or with a counterbore that does not fit raises no error: the feature is added with a failed status and removes nothing. Such a hole is deleted again with its profile set (the hole data stays), and the error result names the likely causes and the holes of the call that were added before it and stay. The body's volume is read before the call and after every hole; for a hole with a depth it is compared with the calculated volume (cylinder, counterbore ring or countersink cone, V bottom cone), and a hole that removed less by more than a millionth is said to have only partly met material. A through-all hole is not compared, since its length is the part's. `Hole.Depth` is read for a hole with a depth only (it fails for a through-all hole). Tapped holes need the thread tables of the installed hole database and are refused for now. `tests/live_holes.rs` drives the tool through the server against a stand-in with scripted holes.
- `se_feature_suppress` works through the feature's suppress variable, never through `Feature.Suppress`. Measured in Solid Edge 2026: the feature is found in `Models.Item(1).Features` by its `Name`, and `Feature.SuppressVariable` returns the variable and creates it when there was none, named `<FeatureName>_Suppress` (`Hole_1_Suppress`), value 0, no formula, units type 58; from then on it is an ordinary entry of the variable table, so `se_variables` and `se_drives` show it. Its value 1 suppresses the feature at once (status 1216476313) and 0 brings it back (1216476310); other numbers are rounded, so only 1 and 0 are sent. A formula that is a variable's name or an expression (`IF(Width < 0.025, 1, 0)`, read back respaced) makes the feature follow that variable. A unit inside the comparison (`IF(Width < 25 mm, 1, 0)`) is refused with 0x80010006, so lengths inside a formula are plain numbers in metres, and the error says so. Putting a value on a suppress variable that has a formula succeeds and silently removes the formula (a dimension would change nothing), and `Feature.Suppress` does the same, so `suppressed` is refused for such a variable before anything is sent, naming the formula; `formula: ""` removes the formula and keeps the present state. `name` renames the variable through `VariableTableName` after the change, and a name another entry has is refused first. A loop through a suppress variable is found and refused as for `se_variable_set`. Suppressing the base feature suppresses everything after it and leaves no body: `Body.Volume` then fails, and the volume is reported as "none read", not as an error. Suppressing a feature that later ones build on can make those fail, so the feature list is re-read and every feature that is neither OK nor suppressed is listed in an error result; the change stays. A call that is refused may still have created the suppress variable; that changes nothing in the model.

A 90 degree slip joint elbow in inches, as an AI client called it in Solid Edge 2026:

```text
se_part_new  {}
se_sketch    {"document": "doc-1", "plane": 3, "units": "in",
              "elements": [{"type": "circle", "xc": 1.70, "yc": 0, "r": 0.625},
                           {"type": "circle", "xc": 1.70, "yc": 0, "r": 0.593}],
              "axis": {"x1": 0, "y1": 0, "x2": 0, "y2": 1}}
se_revolve   {"document": "doc-1", "sketch": "sketch-1", "angle_deg": 90}
se_sketch    {"document": "doc-1", "plane": 1, "units": "in",
              "elements": [ the stepped half section of the first leg: tube, taper, socket, nut ring ],
              "axis": { along that leg }}
se_revolve   {"document": "doc-1", "sketch": "sketch-2", "angle_deg": 360}
se_sketch    { the same for the second leg }
se_revolve   {"document": "doc-1", "sketch": "sketch-3", "angle_deg": 360}
se_view      {"document": "doc-1"}
```

The bend is the tube wall (two circles) on plane 3 swept 90 degrees about the model's vertical axis; each leg is a closed half section of lines on plane 1 revolved a full turn about the leg's own axis. The result was one connected solid (`Body shells: 1`) of 1.196093 in^3, and `se_view` returned the iso picture of it.

## Tests

`cargo test -p solidedge-mcp` runs the unit tests of the parser, paths, modes and renderers, the binary's command line, the SDK commands in process (with an injected help decompiler and writability probe, on invented archives and folders written at test time), and the server end to end through rmcp's client (in process and as a spawned binary whose stdout must hold only protocol frames), all on indexes built from the synthetic fixtures of `se-index`. The live tools are tested end to end against a stand-in backend with scripted answers and failures (`tests/live.rs`, `tests/live_properties.rs` for properties and variables, `tests/live_occurrences.rs` for the occurrence tools, against invented assemblies of up to four levels and a few hundred occurrences, `tests/live_selection.rs` for the selection and the feature list, `tests/live_modeling.rs` for the modeling tools and `se_view`, against a stand-in that keeps an in-memory registry, `tests/live_cutouts.rs` for the cutouts, against a stand-in with scripted volumes, `tests/live_drawing.rs` for `se_drawing`, and `tests/live_variables.rs` for `se_variable_set` and dimension names, and `tests/live_drives.rs` for `se_drives`), and the COM readers against a scripted automation double that counts every handle; `ComBackend` itself only for "not running" (on `Scripting.Dictionary`, which is registered but never in the running object table), since a test object for its connector would need `unsafe` code this crate forbids.

Ignored tests run on real data and print counts, sizes and timings only:

- `cargo test -p solidedge-mcp --test live_real -- --ignored --nocapture` reads the running Solid Edge (if any) through `ComBackend`, prints the application name and version, the document count and per document its type and flags with the lengths of its name and path (never the name or path), and checks that no handle is left after each call. It stops at the first timeout or busy answer.
- `cargo test -p solidedge-mcp --test live_properties_real -- --ignored --nocapture` reads the active document's property sets, every set's properties and the variable table through `ComBackend`, printing counts, value types, flags, units types, timings and the LENGTHS of names, values and formulas, and checks that no handle is left after each call. It opens nothing; with no document open it says so and passes.
- `cargo test -p solidedge-mcp --test live_occurrences_real -- --ignored --nocapture` reads the first open assembly's occurrence tree (two levels, at most 200) and bill of materials through `ComBackend`, printing counts, flags and timings per occurrence and per call; with no assembly open it checks that the active document is answered as not an assembly. It never opens or activates a document.
- `cargo test -p solidedge-mcp --test live_selection_real -- --ignored --nocapture` reads the active document's selection (at most 50 objects) and the first open part or sheet metal document's feature list (at most 50) through `ComBackend`, printing counts, type numbers, flags and the lengths of names; with no part or sheet metal open it checks that the active document is answered as the wrong kind. It never changes the selection, opens or activates a document. Not yet run on a real session.
- `cargo test -p solidedge-mcp --test live_cutouts_real -- --ignored --nocapture` creates one new part in the running Solid Edge (if any), extrudes a 40 x 30 x 20 mm block, cuts a 10 mm hole through all and a ring groove by a full-turn revolved cut, and compares each volume removed with the calculated one; then it cuts a small circle through all away from the block and checks that the miss is seen (a failed status, the same volume). It leaves the new part open and unsaved and touches no other document. Not yet run on a real session.
- `cargo test -p solidedge-mcp --test live_holes_real -- --ignored --nocapture` creates one new part in the running Solid Edge (if any), extrudes a 40 x 30 x 20 mm block, places a 6 mm hole through all, a 5 mm hole 10 mm deep with a 9 mm counterbore and a 5 mm hole through all with a 10 mm countersink of 90 degrees, and compares each volume removed with the calculated one within 1e-12 m^3; then it asks for a hole off the block and checks that the miss is an error and that no handle is left behind. It leaves the new part open and unsaved and touches no other document. Not yet run on a real session.
- `cargo test --release -p solidedge-mcp --test real -- --ignored --nocapture` builds from the real installation and, with `SE_MCP_SDK`, an SDK copy, then runs every lookup tool once.
- `$env:SE_MCP_INSTALL = "<install root>"; $env:SE_MCP_SDK_ARCHIVES = "<folder with the two downloads>"; cargo test --release -p solidedge-mcp --test sdk_real -- --ignored --nocapture` (PowerShell) builds with the SDK found under the installation into a scratch index and help cache (cold, then warm), calls every tool once in `engineer` mode with the install tool writing a scratch home, and runs `sdk install` of the two downloads into a scratch home. Nothing is written into the installation.
