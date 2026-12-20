# solidedge-mcp-rs

An open-source [Model Context Protocol](https://modelcontextprotocol.io) (MCP) server, written in Rust on the official `rmcp` crate, that lets an AI client work with Siemens Solid Edge in two ways:

- **Look up the Solid Edge automation API** from a search index built locally from your own Solid Edge installation, optionally enriched with your own copy of the Solid Edge SDK.
- **Drive a running Solid Edge** through late-bound COM: read documents, properties, variables, assemblies and features, and later export, edit and model.

Not affiliated with or endorsed by Siemens. See [Disclaimer](#disclaimer).

## Status

Early. Phase 1 works: `index build` builds the API index from your installation (and the optional SDK, which it finds and unpacks by itself) and `serve` answers five read-only lookup tools plus two SDK tools over MCP. Driving a running Solid Edge (phase 2 onwards) is not there yet. The plan, the decisions and the phases are in [`docs/plan.md`](docs/plan.md).

## Architecture

```
MCP client ──stdio──▶ solidedge-mcp (one binary)
                        ├─ se-index: SQLite full-text index of the API, built from your installation (and optional SDK)
                        └─ se-com:   STA worker thread ──late-bound COM (IDispatch)──▶ running Solid Edge
                                       └─ later, fallback only: C# add-in over a named pipe
```

- One stdio binary, `solidedge-mcp`, with no runtime besides Solid Edge itself.
- Backend A (primary): pure-Rust late-bound COM from a dedicated single-threaded-apartment thread attached to `SolidEdge.Application`.
- Backend B (later, fallback only): a thin .NET Framework 4.8 add-in reached over a named pipe, for what A cannot do well (bulk traversals, main-thread-only calls, events). A measured benchmark decides what routes to it.
- No tool runs arbitrary code; `se_call` never runs methods named for macros, commands, file dialogs, opening, saving, closing or quitting, in any mode, and `se_set` never writes properties of the application object (alerts, visibility and the other application settings) nor `Dirty`, `ReadOnly` or `DisplayAlerts` on any object. Permission modes (`SE_MCP_MODE`): `readonly` (default), `engineer`, `full`; an unknown value falls back to `readonly`. Every call of a tool that can change something is recorded in a local audit log (`SE_MCP_AUDIT`, else `%LOCALAPPDATA%\solidedge-mcp-rs\audit`). A call whose start record cannot be written is refused before it does anything; when only its end record cannot be written, the answer says so in one added sentence. See [the audit log](crates/solidedge-mcp/README.md#audit-log).

## Where the API data comes from

Nothing Siemens-owned is in this repository or built from it here: the index is built on your machine from your own Solid Edge files.

- **Signatures need only Solid Edge.** `index build` reads the type libraries (`.tlb` files and the DLLs that embed one) in `<Solid Edge install>\Program`, which every installation has. There is nothing to download. The installation is found from `SE_MCP_INSTALL` or `--install` (the installation root or its `Program` folder), else from the registry.
- **The SDK is optional and has one conventional home: `<Solid Edge install>\SDK`.** Solid Edge creates that folder with only a readme that points at the download. Siemens publishes two archives on its support site (a login is needed; this project never downloads or redistributes them): the SDK archive, whose top-level `SDK` folder holds the compiled help file `sesdk.chm`, `API_Samples` and `Advanced`; and the sample-programs archive, a set of project folders with no single root. They add remarks, examples and guides to the signatures. Expected layout:
  - `<Solid Edge install>\SDK\sesdk.chm`
  - `<Solid Edge install>\SDK\API_Samples\`
  - `<Solid Edge install>\SDK\Advanced\`
  - `<Solid Edge install>\SDK\Sample_Programs\` (the sample-programs archive extracted here)
- **Lookup order for the SDK:** `--sdk <path>` or `SE_MCP_SDK` (a folder in the layout above, wherever you downloaded or extracted it, a folder holding such an `SDK` folder, the help file itself, or an already extracted help folder, with or without its `.hhc` contents file), else `<Solid Edge install>\SDK` when it holds at least one part, else the per-user SDK folder `%LOCALAPPDATA%\solidedge-mcp-rs\SDK` (used when the installation folder is not writable) when it holds at least one part, else none. Solid Edge creates `<Solid Edge install>\SDK` with only a readme in it; such a folder is passed over. When both hold parts, the installation's wins and `sdk status` says the per-user one is ignored. An `--sdk` or `SE_MCP_SDK` path that does not exist is an error, never a silent fallback. With no SDK, every lookup tool still works from the signatures and says that remarks, examples and guides are unavailable and how to add them.
- **Missing parts are reported, not fatal.** Each part (help file, API samples, advanced material, sample programs) is detected on its own; `sdk status`, `index build` and `index stats` list which parts were found and used and, for a missing one, where it belongs in the SDK home, so every machine looks the same.
- **Setting it up:** `solidedge-mcp sdk install <archive or folder>...` (and the `se_sdk_install` MCP tool) takes the downloaded archives (or extracted folders, or the help file) you point at, checks that they look like the SDK or the sample programs, and extracts them into the layout above, falling back to the per-user folder with a clear message when the installation folder is not writable. It never downloads anything. You can also set the SDK up by hand.
- The index goes to `%LOCALAPPDATA%\solidedge-mcp-rs\index.db` by default; `SE_MCP_INDEX` overrides it.

For contributors: the normal test suite needs no Siemens files. The real-data tests are `#[ignore]` and use Solid Edge and/or an SDK copy through `SE_MCP_INSTALL` and `SE_MCP_SDK` (or `sdk/` at the workspace root, which git ignores). CI refuses any tracked file that could carry Siemens-owned material (`scripts/check-no-siemens.sh`); tests use hand-written synthetic fixtures.

## Installing

Download `solidedge-mcp-<version>-x64.msi` (and its `.sha256`) from the [releases page](https://github.com/Lipian-Labs/solidedge-mcp-rs/releases). The package is not code-signed yet, so Windows SmartScreen warns when you open it: More info, then Run anyway. Check the download first if you like: `Get-FileHash -Algorithm SHA256 solidedge-mcp-<version>-x64.msi` must print the hash in the `.sha256` file.

The one package installs in either of two ways:

- **Just for you** (the default, no administrator rights): double-click it and keep "Just for me", or run `msiexec /i solidedge-mcp-<version>-x64.msi /qn ALLUSERS=2 MSIINSTALLPERUSER=1`. It goes to `%LOCALAPPDATA%\Programs\solidedge-mcp` and onto your own `PATH`.
- **For everyone on the computer** (administrator rights): choose "For everyone" and approve the elevation prompt, or run `msiexec /i solidedge-mcp-<version>-x64.msi /qn ALLUSERS=1` from an elevated prompt. It goes to `%ProgramFiles%\solidedge-mcp` and onto the system `PATH`.

`ADD_TO_PATH=0` leaves `PATH` alone. Then, in a new terminal: `solidedge-mcp --version`, `solidedge-mcp index build` (needs Solid Edge, about a minute; the installer does not build the index, and every user builds their own), and add the server to your MCP client with the full path of `solidedge-mcp.exe` in the install folder (the client configuration is below; the installed `README.txt` shows it for both folders). Uninstalling (Settings > Apps) removes the program and its `PATH` entry and keeps your index in `%LOCALAPPDATA%\solidedge-mcp-rs`. Silent upgrade, repair and uninstall command lines, exit codes and deployment notes for administrators are in [`installer/README.md`](installer/README.md).

To update an installed copy, run `solidedge-mcp update check` (asks the project's GitHub releases for the latest version, downloads nothing) and `solidedge-mcp update install` (downloads the newer package and its `.sha256`, checks the SHA-256 and runs Windows Installer in the scope of your install; a per-machine install makes Windows ask for elevation; `--dry-run` stops before running it). The checksum proves the download is intact, not who made it: the package is not code-signed. Restart your MCP clients afterwards. The MCP tool `se_update_status` tells a client whether an update exists; the server never updates itself and never checks in the background. `SE_MCP_UPDATE_CHECK=off`, or the installer property `UPDATECHECK=off`, switches all of this off. Details: [`crates/solidedge-mcp/README.md`](crates/solidedge-mcp/README.md#updates).

## Getting started

Build the binary (it lands in `target/release/solidedge-mcp.exe`):

```sh
cargo build --release -p solidedge-mcp
```

Build the index once from your Solid Edge installation, then check what it holds:

```sh
solidedge-mcp index build
solidedge-mcp index stats
```

`index build` finds the installation through `--install <folder>`, `SE_MCP_INSTALL` or the registry, reads every type library in its `Program` folder (a library that fails to read is reported and skipped) and writes the index to `%LOCALAPPDATA%\solidedge-mcp-rs\index.db` (`--index <file>` or `SE_MCP_INDEX` to change it). A failed build leaves the previous index in place. `--idl <folder>` builds from IDL files instead of type libraries; it is a developer option for tests.

The SDK is optional. It adds remarks, examples, the programmer's guide, the API samples and the sample programs to the signatures; without it every tool still works and says what is missing. To add it, download the SDK and the sample programs from Siemens (two zip archives; a login is needed) and either:

- run `solidedge-mcp sdk install <SDK archive> <sample-programs archive>`: it checks both and unpacks them into `<Solid Edge install>\SDK`. That folder is under Program Files, so without administrator rights the command uses the per-user folder `%LOCALAPPDATA%\solidedge-mcp-rs\SDK` instead and says so; run it from an elevated prompt to use the conventional place. `--sdk <home>` picks another home, `--replace` replaces parts already there;
- extract them into the layout above by hand, or anywhere and point `--sdk` / `SE_MCP_SDK` at it;
- or tell your AI client where the downloads are: the `se_sdk_install` tool does the same as the command, but only when the server runs with `SE_MCP_MODE=engineer` (or `full`); in the default `readonly` mode the tool is not offered.

`solidedge-mcp sdk status` shows where the SDK is, which parts are there and what to do next. Then run `solidedge-mcp index build` again: it finds the SDK by itself. The first build decompiles the SDK's compiled help file with the `hh.exe` that ships with Windows into a cache next to the index (`%LOCALAPPDATA%\solidedge-mcp-rs\help-cache`, or `SE_MCP_HELP_CACHE`), which takes about a minute; later builds reuse the cache and take under twenty seconds. Every decompile is checked against the list of pages the help file holds before it is cached (`hh.exe` cannot write files whose path is longer than 257 characters, so keep `SE_MCP_HELP_CACHE` short if you set it). If decompiling fails, the index is still built, without help pages, and the report says why and what to do.

Then let your MCP client start the server over stdio. A generic client configuration (the path is a placeholder):

```json
{
  "mcpServers": {
    "solidedge": {
      "command": "C:\\path\\to\\solidedge-mcp.exe",
      "args": ["serve"]
    }
  }
}
```

To let the client set the SDK up for you, add `"env": {"SE_MCP_MODE": "engineer"}` to that entry; without it the server runs in `readonly` mode.

The server starts even before the index exists; the tools then answer with the command that builds it, and pick the index up as soon as it is built, without a restart. The lookup tools are read-only, take case-insensitive names and answer in compact text, paged with `offset` when long:

| Tool | What it returns |
|---|---|
| `se_api_search` | Ranked matches across types, members, enums, enum values, guide topics and samples, one line each |
| `se_api_type` | One interface or class: kind, library, twin names, description, then its properties, methods and events with signatures |
| `se_api_member` | One method, property or event: signature, dispatch id, parameters, return type, description, and remarks and examples when help was added |
| `se_api_enum` | One enumeration with its values, or the constants matching a name or number |
| `se_api_guide` | The programmer's guide contents, a topic's text, or a sample or sample-program file (needs the SDK) |
| `se_sdk_status` | Where the SDK is, which of its parts are there and what to do next (read-only) |
| `se_update_status` | The running version and whether a newer release exists, with the command the user runs to install it (the server never updates itself); keeps a result for an hour and a failed check for five minutes, so it asks GitHub at most that often; switched off by `SE_MCP_UPDATE_CHECK=off` (read-only, every mode) |
| `se_sdk_install` | Sets the SDK up from downloads the user names by absolute path; only in `engineer` or `full` mode. Afterwards run `solidedge-mcp index build` |
| `se_status` | Whether Solid Edge is running: name, version, visible, the active document, the document count and whether a dialog holds it, plus the permission mode and whether the index is built (read-only; never starts Solid Edge) |
| `se_documents` | The open documents: name, type (part, assembly, sheet metal, draft, ...), active, modified and read-only flags; names only, no paths; paged with `offset` (read-only) |
| `se_document` | One open document by name or full path, or the active one: the same fields plus its full path (read-only) |
| `se_properties` | A document's file properties: its property sets with their sizes, or one set's properties with values and types (read-only) |
| `se_variables` | The variable table of a part, sheet metal or assembly document: variables and dimensions with value, units type, formula and exposed name; filter by name (read-only) |
| `se_occurrences` | The occurrence tree of an assembly (the active one, or one by name or full path), indented by level: each occurrence's name, referenced file, and flags (assembly, quantity, hidden, reference only, not in reports); `depth` levels, a cap on occurrences read and a `from` path to go on; suppressed top-level occurrences, which are not in the tree, in a section after it (read-only) |
| `se_bom` | The bill of materials of an assembly: one row per distinct file with its total quantity (each top-level occurrence's quantity multiplied down its subtree, not yet confirmed on a real assembly), top level or all levels; reference-only and not-in-reports occurrences left out and counted, and suppressed top-level occurrences counted as left out (read-only) |
| `se_selection` | What is selected in a document (the active one, or one by name or full path): how many objects, and per object its type in words (or the raw number) and its name; paged with `offset` (read-only; never changes the selection) |
| `se_features` | The feature list of a part or sheet metal document in tree order: each feature's name, type in words (or the raw number) and flags (suppressed, failed, warning, rolled back, synchronous); paged with `offset` (read-only) |
| `se_drives` | What drives what among the variables and dimensions of all open documents: loops first (a loop across files is an error Solid Edge does not report; every update changes the sizes again), per document the counts of entries, formulas and links to other files, the inputs, and warnings (an assembly following a file it contains, links not updated yet, links to files not open); with `name` the trees of what drives one entry and what follows it, and with `formula` a check for a loop before the formula is sent; file names only unless `paths` (read-only) |
| `se_part_new` | Creates a new part document (ordered modeling) and returns its id, `doc-1`, ...; only documents created this way can be changed by the modeling tools; never saved or closed by the server; `dry_run` checks only. `full` mode only |
| `se_plane` | Adds a reference plane to such a document, parallel to base plane 1, 2 or 3 or to a plane it made before, at a distance in inches or millimetres: positive to the plane's right side, negative to its left; or at an angle in degrees to one, turning about its line with a second plane; an optional name; reads the plane back (name, status, global) and answers its id for `se_sketch`; a plane that does not read back as a real one is deleted again; `dry_run` checks only. `full` mode only |
| `se_sketch` | Draws a closed profile of lines, arcs and circles on base plane 1, 2 or 3 of such a document, or on a plane `se_plane` made, in inches or millimetres, with an optional axis of revolution; adds relations and driving dimensions derived from the geometry and says which were refused and whether Solid Edge finds the sketch fully defined; `dry_run` lists what would be added. `full` mode only |
| `se_extrude` | Extrudes a sketch into a protrusion, by a distance, to the next face of the body or through all of it, and re-reads the feature list: the new feature's status (a failed one is an error), the body volume and its number of shells; `dry_run` checks only. `full` mode only |
| `se_revolve` | Revolves a sketch with an axis by up to 360 degrees, with the same re-read as `se_extrude`; `dry_run` checks only. `full` mode only |
| `se_cut_extrude` | Cuts a sketch from the part's body, a given depth, through all or to the next face, and reports the volume removed; a cut that removes nothing or fails is an error that says to try the other side (a finite cutout stays in the feature list, a through one is deleted again); `dry_run` checks only. `full` mode only |
| `se_cut_revolve` | Cuts a sketch with an axis from the body by revolving it up to 360 degrees, reported like `se_cut_extrude`; `dry_run` checks only. `full` mode only |
| `se_hole` | Places hole features (simple, counterbore, countersink, or tapped from a hole database's thread size, which is read back and refused when Solid Edge does not offer it, with a cosmetic or a modelled thread; with a depth or through all) at up to 16 centres on a base plane of such a part, each held by two driving dimensions whose variables are reported; reports each hole's name and the volume it removed, against the calculated volume for a hole with a depth; a hole that removes nothing is deleted again and is an error that names the likely causes; `dry_run` checks only. `full` mode only |
| `se_sweep` | Sweeps one closed section (a sketch with one loop) along an open path of lines and arcs on a base plane, for wire and bar shapes; the tool draws the path and ties its ends, and checks first that the section's plane is square to the path where it starts or ends; reports the feature's name, the path's length, the corners (mitred), the body volume before and after and the gain; a sweep that makes no body is deleted again and is an error that names the likely causes; `dry_run` checks only. `full` mode only |
| `se_view` | Shows a document created by `se_part_new` from a named view (iso, dimetric, trimetric, top, front, right), fits it and returns a PNG picture of the window with a short text; changes the window, never the model. `full` mode only |
| `se_drawing` | Makes a new draft of a part created by `se_part_new`: front, top and right views (third angle) and an isometric view on a wide ANSI or ISO sheet, at the largest standard scale that fits or the one asked for (saying plainly when it does not fit), with the model's dimensions; returns a text and a PNG picture of the sheet, and writes a PDF copy to a new file when asked (an existing file is refused, never overwritten). The draft stays open and unsaved; `dry_run` checks only. `full` mode only |
| `se_variable_set` | Adds a variable to such a document or changes one, by formula (`Width/2`, `2 in`, `IF(...)`) or by value with a unit; refuses a loop between formulas with the loop printed (`Width -> TubeOD -> Width`), a value for an entry that has a formula, and links to other files; then re-reads the variable, what follows it directly, the body volume before and after, and any failed feature. `expose`, `expose_name` and `comment` expose an entry as a custom property of the file (or stop that), set the name it is exposed under and set or clear its comment, each read back; they are enough alone for an existing entry, and an exposed name another exposed entry has is refused before anything is sent. `se_sketch` names its dimensions and gives them formulas with `dimension_names`. `full` mode only |
| `se_feature_suppress` | Suppresses a feature of such a part or brings it back, by hand or with a formula on the feature's suppress variable (suppressed when it gives 1, present when it gives 0: `NoHole`, `IF(Width < 0.025, 1, 0)`), so one model switches features on and off from its variable table; refuses a state by hand when the variable has a formula, and a loop between formulas; then re-reads the feature, the variable and what its formula uses, the body volume before and after, and any feature now failed. `full` mode only |
| `se_links` | The links between Solid Edge files on disk below a file named by absolute path, read through Design Manager without opening anything in Solid Edge: each link's status, missing files, links that lead outside a `folder` (a copied assembly whose links lead to the original's folder opens the originals), totals; `depth` up to 10 (read-only, every mode) |
| `se_links_repoint` | Points direct links of a file at other files inside one folder, after checking every path and change; a dry run unless `apply` is true; each change is written at once and re-read, and the answer says how to go back. `full` mode only |
| `se_get` | Reads one property by name of the application, the active document or an object handle it returned, after checking the member and its arguments against the API index for the object's live type; object results are kept as handles (at most 64). Every mode |
| `se_call` | Calls one method by name the same way. In `readonly` and `engineer` mode only methods known to change nothing (the collection lookup `Item`); in `full` mode any indexed method except names starting `Open`, `Save`, `Close`, `Quit`, `Exit`, `Export`, `Print`, `Run`, `StartCommand` or the file dialogs `GetOpenFileName`, `GetSaveAsFileName`, `GetTemplateFileName`, containing `Macro`, or `SetGlobalParameter`, which no mode allows. An output parameter takes `{"out": true}` (an in out one also a start value); outputs come back by parameter name after the result. An array of objects takes an array of handles, and an input declared with a pointer (`double*`) a plain value (both tools) |
| `se_release` | Gives back handles `se_get` and `se_call` kept: some by name, or all. Every mode |
| `se_items` | Lists a collection (a type the API index gives `Count` and `Item`) in one call: the count, then for each item from `start` (20 at a time, at most 100) its type and its `Name` or up to 5 other plain properties where its type has them; items are not kept unless `keep` is true. Every mode |
| `se_data_files` | Checks the files the running Solid Edge reads: each configured location (local or on a network drive, there or not), the hole database workbooks (sheets, columns such as `Pitch`, empty cells) and the material libraries (materials without a density); a location on a network drive is a finding, since Solid Edge may not start when the share is down. Changes and repairs nothing. Every mode |
| `se_set` | Writes one property by name on the same targets as `se_get`, after checking it against the API index: a property with a put accessor and no parameters, and a value of its declared type (a string only for text, a boolean only for a boolean, an integer or number for a number, a handle or null for an object; no arrays), since Solid Edge converts a value of another type instead of refusing it. Reads the property before and after and says whether the value took; a value that reads back different is an error, since Solid Edge can take a value that is not valid with no error and no change. Never writes properties of the application object, nor `Dirty`, `ReadOnly` or `DisplayAlerts`, in any mode; `dry_run` checks and reads only. `full` mode only |
| `se_open` | Opens a Solid Edge file (.par, .psm, .asm, .dft, .pwd) by absolute path and returns its id, `doc-1`, ..., with its kind, read-only flag and full path; a missing, empty or other file is refused before anything is sent, and a file already open in Solid Edge is not taken over (unless this session opened it). `engineer` and `full` mode |
| `se_save` | Saves a document the session created or opened to its own file, or with `as` to a new file in a local folder (never over an existing file); a document never saved or read-only needs `as`; then re-reads it and reports each check (no unsaved changes, the full path, the file on disk); `dry_run` checks only. `engineer` and `full` mode |
| `se_close` | Closes a document the session created or opened, never saving it; one with unsaved changes only with `discard: true`; forgets its id and sketches and reports the document count before and after. `engineer` and `full` mode |
| `se_export` | Writes a copy of a document the session created or opened to a new file in a local folder (never over an existing file), the format by the extension: a part or sheet metal part to .stp, .step, .x_t, .igs, .stl, .jt, .pdf or .dxf, an assembly to the same but .dxf, a draft to .pdf, .dxf or .dwg; any other pair is refused, since Solid Edge would silently write a copy in its own format under the foreign name. Checks the file afterwards (there, not empty, not a native copy, the format's own first bytes) and that the document kept its name and unsaved-changes flag; pictures come from `se_view`; `dry_run` checks only. `engineer` and `full` mode |

`se_status` through `se_features`, and `se_drives`, read the running Solid Edge (they never start it or change anything) and work in every mode; each call to Solid Edge times out after `SE_MCP_TIMEOUT_MS` milliseconds (default 10000). The thirteen modeling tools, `se_part_new` to `se_feature_suppress`, are offered only with `SE_MCP_MODE=full` and change only documents the session created or opened (the modeling tools only parts; `se_variable_set` and `se_view` also sheet metal and assemblies). `se_set` is offered only with `SE_MCP_MODE=full` too, and writes properties of any object the generic tools reach, within its checks and deny rule. `se_open`, `se_save`, `se_close` and `se_export` are offered with `SE_MCP_MODE=engineer` or `full`; [`crates/solidedge-mcp/README.md`](crates/solidedge-mcp/README.md#modeling-tools) has a worked example.

To see how much of the API `se_get` and `se_call` reach, and why the rest is refused, run `solidedge-mcp coverage` (`--out <file>` writes the report to a file). It reads only the index and writes counts per verdict, per refusal reason and per library, and how many writable properties `se_set` writes, never a type or member name; [`docs/coverage.md`](docs/coverage.md) is made with it.

To see how many members of the API types each modeling tool drives it uses, offers as an option or leaves out, run `solidedge-mcp tool-members`; it covers `se_hole`, `se_extrude`, `se_cut_extrude`, `se_revolve`, `se_cut_revolve`, `se_sweep`, `se_variable_set`, `se_feature_suppress` and `se_plane` so far (`--out <file>` writes the report to a file, `--names` adds the missing member names for local use). It fails when a tool's manifest names a member the index does not have. [`docs/tool-members.md`](docs/tool-members.md) is made with it.

## Alerts

Solid Edge's question dialogs (`DisplayAlerts`) stay on. `se_open`, `se_call` and `se_set` take `alerts: "off"` to turn them off for that one call, so opening a sub-assembly does not stop to ask whether to open its parent; they are turned back on when the call ends, also when it fails. With alerts off Solid Edge would also overwrite a file on save without asking, so `se_save` and `se_export` never take the argument. Every write call checks alerts at its start and end and turns them back on if something left them off, and says so in its answer; `se_status` shows them, and the server turns them on when it attaches and when it shuts down. Details in [the server's README](crates/solidedge-mcp/README.md#alerts).

## Building

Needs the Rust toolchain pinned in `rust-toolchain.toml` (rustup installs it on first use). Windows only: Solid Edge runs only on Windows, and the project is built and tested there.

```sh
cargo build --workspace
cargo test --workspace
```

The checks a pull request must pass are listed in [`CONTRIBUTING.md`](CONTRIBUTING.md).

## Licence

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT licence](LICENSE-MIT) at your option. Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this work by you, as defined in the Apache-2.0 licence, shall be dual licensed as above, without any additional terms or conditions.

## Disclaimer

This project is not affiliated with, endorsed by or sponsored by Siemens. Solid Edge is a trademark or registered trademark of Siemens Industry Software Inc. or its affiliates. You need your own licensed copy of Solid Edge; the Solid Edge SDK is optional and, if you use it, must be your own copy too.

Prior art: [solidedge-mcp-server](https://github.com/1337332551-dot/solidedge-mcp-server) (C#, MIT) showed the idea; no code is copied from it.
