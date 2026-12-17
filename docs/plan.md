# Plan

The public plan for solidedge-mcp-rs: what it is for, how it is built, the decisions made, and the work in phases. Each phase is one GitHub milestone and links to its heading here. Change this file in the same pull request as any decision it records.

## Goal

Let an AI client, through the Model Context Protocol, (a) look up the Siemens Solid Edge automation API accurately, from the user's own Solid Edge installation (and, optionally, their own copy of the Solid Edge SDK), and (b) drive a running Solid Edge safely: read first, write only when allowed, and verify what it wrote.

## Architecture

```mermaid
flowchart LR
    client[MCP client] -- stdio --> server[solidedge-mcp]
    server --> index[se-index<br/>SQLite full-text index]
    server --> com[se-com<br/>STA worker, late-bound COM]
    com -- IDispatch --> se[Running Solid Edge]
    com -. later, fallback only .-> addin[C# add-in<br/>named pipe] --> se
    tlb[Installed type libraries] -- index build --> index
    sdk[User's SDK copy, optional] -. index build .-> index
```

- **One binary.** `solidedge-mcp` speaks MCP over stdio, built on the official `rmcp` crate. Its command line is `index build`, `index stats`, `sdk status`, `sdk install` and `serve`.
- **API data from the installation first.** The type libraries in `<Solid Edge install>\Program` (`.tlb` files and the DLLs that embed one) are the primary source of signatures, enums and one-line descriptions; reading them needs nothing but a Solid Edge installation, and `index build` uses them by default (`se_com::typelib`). The SDK is optional enrichment: remarks, examples and guides from its compiled help file (issue #14), and real data for developers' tests. The IDL parser stays for cross-platform tests and as the oracle for the type-library reader.
- **Backend A (primary): pure-Rust late-bound COM.** A dedicated single-threaded-apartment (STA) thread attaches to the running `SolidEdge.Application` and calls members by name through `IDispatch`. Every COM call runs on that thread; tool handlers send it requests and wait with a timeout.
- **Backend B (fallback only, later): a C# add-in.** A thin .NET Framework 4.8 add-in loaded by Solid Edge, reached over a named pipe. It is used only where A falls short: bulk traversals that are too slow cross-process, calls that must run on Solid Edge's main thread, and events. A measured benchmark decides what routes to it (phase 5).

## Decisions

1. **Signatures need only Solid Edge; the SDK is optional; neither the SDK nor the index is ever committed or redistributed.**
   - `index build` reads the type libraries (`.tlb` files and the DLLs that embed one) in `<Solid Edge install>\Program`. There is nothing to download. The installation is found from `SE_MCP_INSTALL` or `--install` (the installation root or its `Program` folder), else from the registry: the `SolidEdge.Application` ProgID, its CLSID and that class's `LocalServer32` path, which does not depend on the version.
   - The SDK is Siemens-owned and optional, with one conventional home: `<Solid Edge install>\SDK`. Solid Edge creates that folder holding only a readme that points at the download. Siemens publishes two archives on its support site (a login is needed; this project never downloads or redistributes them): the SDK archive, whose top-level `SDK` folder holds the compiled help file `sesdk.chm`, `API_Samples` and `Advanced`; and the sample-programs archive, a set of project folders with no single root. The expected layout is `<Solid Edge install>\SDK\sesdk.chm`, `<Solid Edge install>\SDK\API_Samples\`, `<Solid Edge install>\SDK\Advanced\` and `<Solid Edge install>\SDK\Sample_Programs\` (the sample-programs archive extracted there).
   - The SDK is looked up in this order: `--sdk <path>` or `SE_MCP_SDK` (a folder in the layout above, wherever the user downloaded or extracted it, a folder holding an `SDK` folder, the help file `sesdk.chm`, or an already extracted help folder; a path that does not exist is an error), else `<Solid Edge install>\SDK` when it holds at least one recognised part, else the per-user SDK folder `%LOCALAPPDATA%\solidedge-mcp-rs\SDK` when it holds at least one, else none. A home with no recognised part is skipped because Solid Edge ships `<Solid Edge install>\SDK` holding only a readme. When both folders hold parts the installation's wins and `sdk status` says the per-user one is ignored. With none, every lookup tool still works from the signatures and says that remarks, examples and guides are unavailable and how to add them.
   - Missing parts are reported, not fatal. Each part (help file, API samples, sample programs) is detected on its own; `index build` and `index stats` list which parts were found and, for a missing one, say to place it under `<Solid Edge install>\SDK` as above, so every machine looks the same.
   - Setting the SDK up (issue #14): `solidedge-mcp sdk install <archive or folder>... [--sdk <home>] [--install <folder>] [--replace]` and the MCP tool `se_sdk_install` (offered only in `engineer` and `full` mode) take the downloaded archives or extracted folders the user points at, recognise the SDK and the sample programs by their structure, and unpack them through a staging folder into the layout above, placing only the SDK parts (`sesdk.chm`, `API_Samples`, `Advanced`, `Sample_Programs`, and a fifth, `chm_extract`, only when it holds help pages) and reporting anything else as left out; the home is `--sdk` / `SE_MCP_SDK`, else `<Solid Edge install>\SDK` when writable, else the per-user SDK folder, with the reason printed. `solidedge-mcp sdk status` and the read-only tool `se_sdk_status` report the home, each part found or missing, and the next command. Neither downloads anything, and installing never rebuilds the index. A user can set the SDK up by hand, with the command, or by telling their AI client where the downloads are.
   - The index goes to `%LOCALAPPDATA%\solidedge-mcp-rs\index.db`, overridden by `SE_MCP_INDEX`. CI refuses tracked files that could carry Siemens-owned material (`scripts/check-no-siemens.sh`).
   - Contributors need no Siemens files for the normal test suite. The real-data tests are `#[ignore]` and use Solid Edge and/or an SDK copy through `SE_MCP_INSTALL` and `SE_MCP_SDK` (or `sdk/` at the workspace root).
2. **Synthetic test fixtures.** Fixtures are hand-written IDL and HTML that mimic only the shape of the real files and carry the `SYNTHETIC FIXTURE` marker. Tests that need the real SDK are `#[ignore]` and read it from the user's machine.
3. **No arbitrary code execution.** No tool runs scripts or code the client supplies; there is no "run a C# script" escape hatch. Generic `se_get` / `se_call` exist but are validated against the index and live type information and are bound by the permission mode.
4. **Permission modes** via `SE_MCP_MODE`: `readonly` (default) reads only; `engineer` may open, save, export and change properties and variables of documents the session opened; `full` adds modeling. Any unknown value fails closed to `readonly`.
5. **No panics, typed errors, checked input.** Workspace lints deny panicking shortcuts in non-test code. Outside input (SDK files, tool arguments, COM results) is validated at the boundary with size caps. `unsafe` is confined to `se-com`, module by module, each block with a `// SAFETY:` comment.
6. **Licence `MIT OR Apache-2.0`**, permissive dependencies only (`deny.toml`).
7. **Windows only.** Solid Edge runs only on Windows, so the project is built, tested and supported there and nowhere else. Code does not carry branches, tests or hardening for other platforms.
8. **Prior art.** [solidedge-mcp-server](https://github.com/1337332551-dot/solidedge-mcp-server) (C#, MIT) is a source of ideas only; no code is copied.
9. **The COM backend's ground rules** (`se_com::automation`, issue #31). Later work builds on these and must not undo them:
   - Never launch Solid Edge. The backend attaches to the running object with `GetActiveObject` and never calls `CoCreateInstance` on its class; when Solid Edge is not running, requests fail with `NotRunning` and the user starts it.
   - One STA thread owns all COM. A dedicated worker thread enters a single-threaded apartment, holds every interface and makes every COM call; callers on other threads send requests and get plain values and handle ids back, never interfaces, `VARIANT`s or `BSTR`s. The idle worker waits in `MsgWaitForMultipleObjectsEx` and dispatches window messages, because an STA that blocks without pumping stalls calls into it (a test shows it); the message filter of issue #32 is registered on this thread.
   - Busy retry inside the timeout (issue #32). The worker's message filter retries a call the server refuses with `SERVERCALL_RETRYLATER`, silently and with a bounded back-off, until the request's retry budget ends a margin before the caller's own timeout; the call then fails with `ServerBusy`. The budget is never added to the timeout, `SERVERCALL_REJECTED` is not retried, retrying stops once the caller has given up, and the filter never shows a dialog or cancels a call that is merely slow (pending messages: keep waiting; incoming calls: handled).
   - Never touch Solid Edge's windows. The modal-dialog probe only reads window-manager state (enabled, hung, owned popups, title and class) of the window named by the application's `hWnd`, on the caller's thread and without the worker; nothing in the backend sends any window a message, or enables, focuses, moves or closes one.
   - A timed-out call leaves the worker busy. A COM call cannot be abandoned, so the caller gets `Timeout`, new requests fail at once with `Busy` (naming the member and how long it has run) instead of queueing behind it, and the late result is dropped on the worker with its objects released, never added to the handle table. A request still queued when its caller gives up never runs; a merely occupied worker queues a bounded number of requests, each waiting with its own timeout.
   - Handles carry epochs. A handle names its session, its connection epoch, a slot and the slot's generation, so a released handle, one from before a reconnect or one from another session is `StaleHandle` and never another object. A disconnect (the server-gone `HRESULT`s, also when one shows up while a result is converted) on the root, or on an object handle whose root then fails a probe (`GetTypeInfoCount`), drops every handle and the root; on an object handle whose root still answers (or refuses as busy) only that handle is released, as `ObjectGone` (issue #39). A disconnect noticed while converting the result of a call on a handle releases no handle: the object that went away was the result, so with a live root the call is `ObjectGone` and the target handle stays usable. A cut-off proxy sometimes answers `E_NOINTERFACE` instead (31 times in 400 in the run recorded on the pull request of issue #39), so a plain `E_NOINTERFACE` from a member call or `type_name` on a handle is only a candidate: the worker probes that handle, and only a gone answer goes on to the root probe; a live or busy handle is kept and the call fails with `Com`. An exception whose `scode` is a server-gone code (a live Solid Edge 2026 raises some as refusals of variable edits) is a candidate on the root and on handles alike: the called object is probed, and unless it is gone the call fails with the plain `Exception` and nothing is released. After `Disconnected` the session holds no root and no handles; it attaches again only on `attach()` or on the next request on the root (`Target::Root`). `status()` never attaches, and a request on a handle from before the disconnect is `StaleHandle` and does not attach either, so callers must get their child handles again from the root. A new attach starts a new epoch. Live handles are capped, and a result whose objects do not fit is released before its caller is told it is coming, so releasing it can only cost that caller a timeout.
   - No `DISPATCH_PROPERTYPUTREF`. Puts use `DISPATCH_PROPERTYPUT` with the named argument `DISPID_PROPERTYPUT`; a put whose value is an object is refused with a typed error until a tool needs reference assignment. Arguments are positional only.
   - The value model refuses what it cannot convert exactly. `VT_CY` and `VT_DECIMAL` are kept exactly and `VT_DATE` as the OLE `f64`; by-reference values, arrays of more than one dimension, records and other types are a typed `UnsupportedType` until phase 4 fixes their marshaling.
10. **The live tools go through a backend trait** (`solidedge_mcp::backend::Backend`, issue #33): owned plain data, one error with stable kinds (not running, busy, timeout, disconnected, not found, unsupported, failed), no COM types, so the phase 5 add-in can implement it too. `ComBackend` creates its `se_com` session on the first live call (never at server start), keeps it for the server's lifetime, uses `SE_MCP_TIMEOUT_MS` per call, releases every handle before each call returns, and runs on tokio's blocking pool. A member Solid Edge does not answer is "unknown", never a tool failure.
    - Live calls run one at a time with at most two waiting (each up to the call timeout; the rest are told "busy" at once); a busy or silent Solid Edge is explained by the dialog probe, which never waits behind a call.
    - Nothing is inferred that the data does not prove: a document is active only by equal full paths or a provably unique name, and a bare-name lookup in an incomplete list is refused.
    - The variable table is the variables collection's `Query("*", 2, 3, true)` result, not the collection itself, which also holds unnamed internal variables (measured, issue #34); collection `Item` members the type libraries declare as methods are called as methods, 1-based.
    - Occurrence reads (issue #35) never read `OccurrenceDocument` or `SubOccurrenceDocument`, which hand out the referenced document: files are told by the occurrences' file-name strings, and the bill of materials has no property columns until a property read is shown not to load documents.
    - The feature list (issue #36) is a part or sheet metal document's `DesignEdgebarFeatures`, which the type libraries describe as the ordered features; synchronous documents are refused until a real session shows what that list holds there. The selection is the document's `SelectSet`, read through `Count` and `Item` only; its changing methods are never called.
11. **A first modeling slice is pulled forward from phase 6**: `se_part_new`, `se_sketch`, `se_extrude`, `se_revolve` and `se_view`, so an AI client can build and look at a simple revolved or extruded part now.
    - Offered only in `full` mode; `readonly` and `engineer` do not list them.
    - Only documents the session created. `se_part_new` registers its new part under an id (`doc-1`, ...) and every other modeling tool names a document by that id, so a document the server did not create cannot be named or changed. Sketches are registered the same way (`sketch-1`, ...).
    - The registry's handles (the documents, and each sketch's profile and axis) are the one exception to decision 10's rule that every handle is released before a call returns: a document never saved has no path, so a later call could not prove by name that it is the same one. The registry is capped, cleared when the connection is lost and gone with the server.
    - Every dimension is checked against the drawn size before it drives. Dimensions are created driven, so `Constraint` is put to true only after the dimension's `Value` matches the geometry; one that measures something else does not drive and is removed.
    - After each change the window shows the iso view, fitted, and a view Solid Edge refuses there does not fail the change. `se_view` applies a named view and saves the window as a PNG through a new file in a per-process temporary folder, deleted on every path; the client never gives or sees the path.
    - "Fully defined" is Solid Edge's own answer, `ProfileSet.IsUnderDefined` after the profile is ended; when it does not answer, the result says Solid Edge did not say.
    - Measured in Solid Edge 2026: dimensions are created driven, so `Constraint` is put to true. `AddDistanceBetweenObjects` measures the wrong way for some points unless `MeasurementAxisDirection` is put to true. A redundant dimension stays driven and is removed. Plane 1 maps sketch x, y to model X, Y, plane 2 to Y, Z and plane 3 to X, Z. Side `right` on plane 3 with a vertical axis revolves toward -Y. Arcs run counter-clockwise. The named views are `top`, `front`, `right`, `iso`, `dimetric` and `trimetric`; `View.SaveAsImage` writes a PNG when the path ends in `.png`, about 70 to 120 KB at 1280 x 960.
    - Variable-driven dimensions (issue #56, first part): `se_variable_set` adds or edits a variable, and `se_sketch` names its dimensions and gives them formulas. Before a formula is sent, the server reads the variable table's names and formulas and refuses a loop itself, with the loop printed, so the caller learns which names close it; Solid Edge's own refusals arrive as bare codes, which are put in words. A value for an entry that has a formula is refused, and links to other files are not supported yet.
    - Measured in Solid Edge 2026: `Variables.Add(name, formula)`, `Variables.Edit(name, formula)` and `Variables.Translate(name)` (the variable or the dimension). `Add("Width", "2 in")` gives the value 0.0508 m and an empty formula; `Add("Half", "Width/2")` reads back the formula `Width /2`. A sketch dimension takes a name through `VariableTableName` and a formula through `Formula` and stays driving; editing the variable then changes the dimension and the body at once. Putting `Value` on a dimension that has a formula succeeds and changes nothing. A refused name or formula raises an exception with no description and keeps the old formula: 0x80010019 for a variable that uses itself, 0x80010007 for a longer loop (also through a dimension), 0x80010006 for an unknown name, 0x80010005 for a name that exists; the first two equal connection codes, so `se-com` reports them as exceptions while Solid Edge is alive. Formulas take functions such as `IF` and `INT`.
    - A 90 degree slip joint elbow in inches (a tube-wall bend revolved 90 degrees on plane 3, then each leg's stepped half section revolved 360 degrees on plane 1) came out as one connected solid of 1.196093 in^3; the call sequence is in `crates/solidedge-mcp/README.md`.
    - Cutouts (issue #51) join the slice: `se_cut_extrude` (finite, or through all) and `se_cut_revolve` (finite), under the same rules. They need a part with a body and refuse one without, before anything changes.
    - A cut is judged by the body's volume, read before and after: a failed status, or a volume that did not go down by more than a billionth of itself, is an error result. Nothing is deleted; the failed cutout stays in the feature list and the text says to try the other side.
    - Measured in Solid Edge 2026 in a scratch part: the cutouts are added through the first model, `Models.Item(1)`, with `ExtrudedCutouts.AddFinite(profile, profile side, plane side, depth)`, `ExtrudedCutouts.AddThroughAll(profile, profile side, plane side)` and `RevolvedCutouts.AddFinite(profile, axis, profile side, plane side, angle)`; each takes one profile object, not an array, and profile side 1 cuts a closed profile.
    - Measured: plane side `right` cuts the same way as a protrusion's `right` and `left` the other way; `symmetric` on a finite cut puts half the depth on each side. A symmetric through-all cut removed nothing and failed, so through all is offered to the left or right only.
    - Measured: a cut that misses the body, or goes away from it, raises no error. The feature is added with a failed status (1216476311; a good cut answers 1216476310) and the volume is unchanged. A full-turn revolved cut about an axis set with `Profile.SetAxisOfRevolution` removed exactly the calculated volume to either side. Their feature types are 462094714 (extruded cutout) and 462094718 (revolved cutout).

## Repository layout

| Path | What it holds |
|---|---|
| `crates/se-index/` | IDL parser, help-page extractor, sample reader, SQLite full-text index and its queries |
| `crates/se-com/` | Type-library reader; STA worker, attach, late-bound get/call/put, handle table, busy retry, timeouts (Windows only) |
| `crates/solidedge-mcp/` | The binary: command line, MCP tools, permission modes, audit log |
| `addin/` | The C# add-in (phase 5; not there yet) |
| `scripts/` | Repository checks and the triage-label rules |
| `installer/` | The Windows Installer package (WiX source, build, inspection and install-test scripts) |
| `.config/` | The dotnet tool manifest that pins WiX |
| `docs/` | This plan and how CI works |
| `sdk/` | The user's own SDK copy or junction; ignored by git, never committed |

## Phases

### Phase 1: API index

The type-library reader, the IDL parser, the help-page extractor, the samples reader and the SQLite full-text database they fill. Five lookup tools: `se_api_search`, `se_api_type`, `se_api_member`, `se_api_enum`, `se_api_guide`. Command line `index build`, `index stats`, `sdk status`, `sdk install` and `serve`. Signatures, enums and one-line descriptions come from the installed type libraries and need only a Solid Edge installation; the optional SDK adds remarks, examples and guides from its compiled help file (issue #14). The IDL parser covers the same model on every platform and is the oracle the type-library reader is tested against. Tested with synthetic fixtures, plus `#[ignore]` tests on real data.

### Phase 2: COM core and read-only tools

The STA worker, attaching to the running Solid Edge, late-bound get/call/put by name, the handle table, busy retry (a message filter), a timeout per call and a modal-dialog probe. Read-only tools for the connection status, documents, properties, variables, occurrences, the bill of materials, the selection and features. Generic `se_get` / `se_call`, validated against the index and live type information.

### Phase 3: Session, export and safety

Open, new, save and close, limited to documents the session opened. Export to STEP, DXF, PDF and images. The permission modes, an audit log of every write, and write-then-re-read verification.

### Phase 4: API coverage

Use the index to find members the generic path cannot reach (by-ref outputs, SAFEARRAYs, optional arguments, collections), fix their marshaling, and publish a coverage report that holds counts only, no API text.

### Phase 5: Add-in fallback

Backend B: the C# add-in and its named-pipe protocol, with an A-versus-B benchmark that decides which calls route to it.

### Phase 6: Modeling tools

Sketch, extrude, cut, revolve, hole, pattern and sheet metal, each with dry-run validation before it changes a model. A first slice (new part, sketch, extrude, revolve, view) came early; see decision 11.

## Release and packaging

The server ships as one Windows Installer package, `solidedge-mcp-<version>-x64.msi`, built from `installer/` (how to build, the properties, the silent command lines and the test checklist are in [`installer/README.md`](../installer/README.md)). It has its own milestone, outside the phases.

1. **WiX Toolset 7.0.1, pinned once.** The package is authored in WiX (`.wxs`) and built with the `wix` dotnet tool, pinned in `.config/dotnet-tools.json` for local and CI builds alike. WiX v3 to v5 carry no maintenance fee but their security fixes have ended (v5 on 2026-02-05, per the WiX lifecycle table); v6 introduced the Open Source Maintenance Fee for revenue-generating use; v7's terms (OSMF EULA v1.1) exempt anyone who does not use it for revenue-generating activities or earns under US$10,000 a year, which covers this project. v7 requires accepting that EULA explicitly even when no fee is owed, so `installer/build.ps1` passes `-acceptEula wix7` and says so. Dual-scope authoring (`Scope="perUserOrMachine"`) exists since v4. The package also carries the WixUI dialog definitions (MS-RL); no WiX code runs at install time.
2. **One package, two scopes.** Per user is the default and needs no administrator rights: `ALLUSERS=2 MSIINSTALLPERUSER=1` (authored), files in `%LOCALAPPDATA%\Programs\solidedge-mcp`. Per machine needs an administrator: `ALLUSERS=1`, or `MSIINSTALLPERUSER=""`, files in `%ProgramFiles%\solidedge-mcp`. The interactive installer asks "just for me" or "everyone"; "everyone" makes Windows Installer ask for elevation. Measured: a silent per-user install from a non-elevated process logs "Package is a dual mode package and is being installed in Per-User mode. No elevation is required." and succeeds.
3. **No custom action runs code, and no index build during install.** The build fails on any custom action other than property, directory and error setters. Building the index needs Solid Edge, takes about a minute, and deployment tools install as SYSTEM, so each user runs `solidedge-mcp index build` afterwards; the last dialog and the installed readme say so.
4. **Index and settings stay per user** in both scopes, under `%LOCALAPPDATA%\solidedge-mcp-rs` as before. A shared per-machine index is not built.
5. **MCP client registration is documentation only.** The installed `README.txt` and the repository README show the client JSON with the command path for each scope.
6. **PATH is an optional feature, on by default.** The Windows Installer Environment table adds the install folder to the user `PATH` (per user) or the system `Path` (per machine), and uninstall removes exactly what was added. `ADD_TO_PATH=0` (or `ADDLOCAL=Main`) leaves it out. The user entry goes first, because Windows Installer removes an appended entry together with a final `;` the value had (measured), and a prepended one round-trips byte for byte; the user `PATH` follows the system `Path` in every process, so this outranks other user entries only. The system entry goes last, never ahead of the Windows folders.
7. **Upgrades.** One UpgradeCode, `{4052C8D8-F462-4F60-9295-BF80076DFFBB}`, hard-coded in `installer/solidedge-mcp.wxs` and never to change. A newer package replaces an older one in place; an older one is refused (exit 1603, with a message). The product code is derived from the UpgradeCode and the version, so reinstalling one version is a repair and a different build of an installed version is refused (1638). The package version is the `Cargo.toml` workspace version and nothing else; `0.0.0` cannot show an upgrade, so `build.ps1 -Version` stamps test builds, and the release workflow takes the version from the tag and fails when it differs from `Cargo.toml`.
8. **Uninstall removes only what the installer put there.** The index, the help cache, the per-user SDK copy and client configurations stay; `installer/README.md` says where they are and how to remove them by hand.
9. **Installed files:** `solidedge-mcp.exe`, `LICENSE-MIT`, `LICENSE-APACHE` and a short `README.txt` written for the installed product. The Add/Remove Programs entry names the publisher and version and links to the repository. No Start menu shortcut (it is a stdio server, not an app), no desktop icon.
10. **Not code-signed.** SmartScreen warns when the downloaded package is opened; the docs say so.
11. **x64 only.** The code has nothing architecture-specific and its dependencies support `aarch64-pc-windows-msvc`, but an ARM64 build, an ARM64 runner and Solid Edge on Windows on ARM have not been tried.

Releases: pushing a tag `v<version>` whose commit is on `main` runs `.github/workflows/release.yml`, which checks the tag against `Cargo.toml`, builds and validates the package and creates a draft GitHub release with the `.msi` and its `.sha256`. CI builds the package on pull requests that touch the installer, the manifests or the CI workflow.

Follow-ups, not in this release:

- Code signing of the binary and the package.
- A `solidedge-mcp client add` command that writes the client configuration.
- A shared per-machine index for per-machine installs.
- An ARM64 package.
- A winget manifest.

## Risks

- **Siemens-owned content leaking into the repository.** Mitigated by the ignore rules, `scripts/check-no-siemens.sh` in CI, the CodeRabbit instruction and synthetic fixtures.
- **SDK format changes between Solid Edge versions.** The parsers tolerate unknown constructs, report what they skipped, and the index records the SDK version it was built from.
- **The SDK and the installation out of step.** An SDK's IDL dumps can come from an older build than the installed type libraries, with types and members added, moved or changed since. The installed libraries are authoritative for signatures because they are what the running Solid Edge exposes; the SDK only enriches. The oracle test fails on differences only when both sides carry the same MIDL build stamp and otherwise reports them as API changes.
- **No Solid Edge, or an unusual installation.** Without an installation there are no signatures; `SE_MCP_INSTALL` or `--install` points at one the registry does not know. Type libraries embedded in DLLs are found through their registration, so a library that is installed but not registered is only read when named explicitly.
- **Cross-process COM is slow for large traversals.** Measured in phase 2; the add-in fallback (phase 5) covers what is too slow.
- **Solid Edge busy or showing a modal dialog.** Busy retry, per-call timeouts and the modal-dialog probe keep a call from hanging the server.
- **Late binding misses members** (by-ref outputs, SAFEARRAYs, optional arguments). Phase 4 measures and fixes them from the index.
- **Unintended changes to models.** `readonly` by default, writes only to documents the session opened, audit log, re-read verification and dry runs.
