# The Windows installer

One Windows Installer package (`solidedge-mcp-<version>-x64.msi`) installs the `solidedge-mcp` server either **per user** (the default, no administrator rights) or **per machine** (for everyone, administrator rights needed). The decisions behind it are in [`docs/plan.md`](../docs/plan.md), "Release and packaging".

| File | What it is |
|---|---|
| `solidedge-mcp.wxs` | The package: files, the PATH feature, upgrade rules, Add/Remove Programs links |
| `ui.wxs` | The dialog set: the WixUI feature-tree flow plus a scope dialog ("just me" / "everyone") |
| `package-readme.txt` | The `README.txt` installed with the product (`@VERSION@` is filled in by the build) |
| `build.ps1` | Builds the binary and the package, validates it, writes the `.sha256` |
| `inspect-package.ps1` | Prints the tables that decide where things go and simulates both scopes without installing |
| `test-install.ps1` | The per-user silent install test (install, repair, upgrade, downgrade, uninstall) |
| `msi-tools.ps1` | Helpers the scripts share (the Windows Installer automation object) |

The pinned WiX version lives in [`.config/dotnet-tools.json`](../.config/dotnet-tools.json); nothing else names it.

## Building

Needs the Rust toolchain (`rust-toolchain.toml`), the .NET SDK (any recent one; WiX 7 runs on the .NET 8 runtime) and network access the first time (`dotnet tool restore` and the WiX UI extension come from nuget.org).

```powershell
powershell -ExecutionPolicy Bypass -File installer\build.ps1              # release build, version from Cargo.toml
powershell -ExecutionPolicy Bypass -File installer\build.ps1 -SkipBuild   # package the existing target\release\solidedge-mcp.exe
powershell -ExecutionPolicy Bypass -File installer\build.ps1 -Version 0.0.2 -OutDir target\installer\test   # a test build
```

The result is `target\installer\solidedge-mcp-<version>-x64.msi` and `target\installer\solidedge-mcp-<version>-x64.msi.sha256` (`<hash>  <file name>`, the format `sha256sum -c` reads). The intermediate files (the licence RTF built from `LICENSE-MIT` and `LICENSE-APACHE`, the installed `README.txt`, the WiX UI extension cache, the `.wixpdb`) go to `target\installer\obj`.

- **Version.** The package version is the `[workspace.package]` version in `Cargo.toml`; nothing else holds it. Windows Installer versions are `major.minor.build` (255.255.65535 at most, no pre-release suffix); the script refuses anything else. `0.0.0`, the unreleased workspace version, builds but cannot show an upgrade, so `-Version` stamps another version for test builds. The binary inside still reports the `Cargo.toml` version.
- **Product code.** Derived from the UpgradeCode and the version (a name-based UUID), so every build of one version has the same product code: reinstalling it repairs, and a *different* build of an installed version is refused with 1638 rather than installed twice.
- **Validation** (skipped with `-SkipValidation`): `wix msi validate` runs Windows Installer's ICE suite (99 ICEs with WiX 7.0.1, ICE105, the per-user check, among them) with warnings as errors, then the script refuses any custom action that runs code (only types 19, 35 and 51 are allowed). It needs Windows (it drives the Windows Installer engine) and nothing else. Current result: no errors, no warnings; one custom action, the type 51 setter of `ARPINSTALLLOCATION`.
- **Unsigned.** The package and the binary are not code-signed. Windows SmartScreen warns when a downloaded unsigned package is opened ("Windows protected your PC" → "More info" → "Run anyway"). Signing is a follow-up.

### WiX version and licence

WiX **7.0.1**, the newest release, pinned in the tool manifest for local and CI builds. WiX v3 to v5 owe no fee, but their security fixes have ended (v5 on 2026-02-05: <https://docs.firegiant.com/wix/#lifecycle>); v6 and v7 come with the fee terms below.

- The WiX source is under the Microsoft Reciprocal License; its binary releases (the `wix` NuGet package included) come with the Open Source Maintenance Fee EULA. For WiX v7 (OSMF EULA v1.1, <https://github.com/wixtoolset/wix/blob/main/OSMFEULA.txt>): "The Fee applies only to Users that use the Software as part of revenue-generating activities and have an annual gross revenue greater than or equal to US$10,000. Users whose annual gross revenue is less than US$10,000 are exempt from this Fee." This project is open source and generates no revenue, so it owes no fee. If you build it as part of revenue-generating work, check the terms for yourself.
- WiX v7 requires accepting that EULA explicitly even when no fee is owed (<https://docs.firegiant.com/wix/osmf/>: "Starting in WiX v7, accept the EULA before you build, even if you have coverage or are exempt from the fee"; without it the build fails with `WIX7015`). `build.ps1` passes `-acceptEula wix7` on every `wix` call and prints that it does: **running `build.ps1` accepts the WiX OSMF EULA v1.1.**
- Dual-scope authoring (`Package/@Scope="perUserOrMachine"`) has been in WiX since v4.0 RC2; v7 also fixes 64-bit folders in the WixUI dialogs.
- The package carries the WixUI dialog definitions and bitmaps from `WixToolset.UI.wixext` (MS-RL); no WiX code runs during installation.

## Properties

| Property | Values | Effect |
|---|---|---|
| `ALLUSERS` | `2` (authored), `1` | With `2`, `MSIINSTALLPERUSER` picks the scope. `1` forces per machine. |
| `MSIINSTALLPERUSER` | `1` (authored), empty | With `ALLUSERS=2`: `1` per user, `""` per machine. |
| `INSTALLFOLDER` | a folder | Where the files go. Default `%LOCALAPPDATA%\Programs\solidedge-mcp\` per user, `%ProgramFiles%\solidedge-mcp\` per machine. |
| `ADD_TO_PATH` | `1` (default), `0` | `0` leaves the PATH feature out of a first install. |
| `UPDATECHECK` | unset (default), `off` | `off` (any case) writes `SE_MCP_UPDATE_CHECK=off` into the environment of the installed scope (user or system), which switches the update check off: `solidedge-mcp update check`, `update install` and the `se_update_status` tool make no request. Uninstall removes the variable. Not remembered by an upgrade: pass it again when you upgrade by hand. |
| `ADDLOCAL` / `REMOVE` | feature names `Main`, `AddToPath` | Standard feature selection: `ADDLOCAL=Main` installs without the PATH feature; `REMOVE=AddToPath` on an installed product takes the PATH entry away. |

What goes where:

| | Per user | Per machine |
|---|---|---|
| Files | `%LOCALAPPDATA%\Programs\solidedge-mcp\` | `%ProgramFiles%\solidedge-mcp\` |
| PATH feature | user `PATH` (`HKCU\Environment`), install folder put **first** | system `Path` (`HKLM\...\Session Manager\Environment`), install folder put **last** |
| Product registration | for the installing user only | for every user |
| Add/Remove Programs key | written by the Windows Installer service; measured on Windows 11: `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{ProductCode}` (not under HKCU), with the product registered for the installing user (`HKCU\Software\Microsoft\Installer\Products\<packed code>`) | `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{ProductCode}` (not verified here) |
| Elevation | none (the verbose log says "MSI_LUA: Package is a dual mode package and is being installed in Per-User mode. No elevation is required.") | required |
| API index, help cache, SDK copy | per user, `%LOCALAPPDATA%\solidedge-mcp-rs\` (never touched by the installer) | the same: per user |

The PATH entry is removed on uninstall, exactly as added. Measured: Windows Installer takes an appended entry off together with a final `;` the value already had, which is why the user entry is put first (it then round-trips byte for byte). The system entry is put last so it never comes before the Windows folders; if the system `Path` ended in `;` before the install, that final `;` is gone after the uninstall (harmless). The user `PATH` comes after the system `Path` in every process, so putting the folder first in it outranks only other user entries.

The package writes no registry value of its own (apart from the environment variables above, through the Environment table) and runs no custom action that executes code. The index is not built during installation: it needs Solid Edge, takes about a minute, and deployment tools install as SYSTEM. After installing, each user runs `solidedge-mcp index build`; the last dialog and the installed `README.txt` say so.

## Silent command lines

The lines below are for a command prompt (`cmd`); in PowerShell, `MSIINSTALLPERUSER=""` loses its quotes, so use `ALLUSERS=1` there or run the line through `cmd /c`. Add `/l*v <log file>` to every command to get a verbose log; `/qn` shows no user interface at all, `/norestart` never restarts (nothing in this package needs a restart). `msiexec` returns at once from an interactive shell: use `start /wait msiexec ...` in `cmd` or `Start-Process msiexec -ArgumentList '...' -Wait -PassThru` in PowerShell to wait and read the exit code.

RUN means `test-install.ps1` ran exactly this command (with a scratch `INSTALLFOLDER`) on Windows 11 and checked the result; NOT RUN means it was not executed (per machine needs administrator rights and was never run on the development machine).

```bat
rem Install, per user (no administrator rights)                          RUN, exit 0
msiexec /i solidedge-mcp-0.1.0-x64.msi /qn /norestart /l*v install.log ALLUSERS=2 MSIINSTALLPERUSER=1
rem   ... into another folder                                             RUN, exit 0
msiexec /i solidedge-mcp-0.1.0-x64.msi /qn /norestart /l*v install.log ALLUSERS=2 MSIINSTALLPERUSER=1 INSTALLFOLDER="D:\Tools\solidedge-mcp\"
rem   ... without the PATH entry                                          RUN, exit 0
msiexec /i solidedge-mcp-0.1.0-x64.msi /qn /norestart /l*v install.log ALLUSERS=2 MSIINSTALLPERUSER=1 ADD_TO_PATH=0

rem Install, per machine (elevated prompt)                                NOT RUN
msiexec /i solidedge-mcp-0.1.0-x64.msi /qn /norestart /l*v install.log ALLUSERS=1
rem   the same, the dual-scope way                                        NOT RUN
msiexec /i solidedge-mcp-0.1.0-x64.msi /qn /norestart /l*v install.log ALLUSERS=2 MSIINSTALLPERUSER=""

rem Upgrade: the install command with the newer package, in the SAME scope.     per user RUN, exit 0; per machine NOT RUN
rem Pass INSTALLFOLDER again if the installed copy is not in the default folder.
msiexec /i solidedge-mcp-0.2.0-x64.msi /qn /norestart /l*v upgrade.log ALLUSERS=2 MSIINSTALLPERUSER=1
msiexec /i solidedge-mcp-0.2.0-x64.msi /qn /norestart /l*v upgrade.log ALLUSERS=1

rem Repair (puts back missing or changed files), with the package of the installed version.   per user RUN, exit 0; per machine NOT RUN
msiexec /fa solidedge-mcp-0.1.0-x64.msi /qn /norestart /l*v repair.log

rem Uninstall, by package or by product code (Add/Remove Programs shows it; the uninstall entry's key name).   per user RUN (both forms), exit 0; per machine NOT RUN
msiexec /x solidedge-mcp-0.2.0-x64.msi /qn /norestart /l*v uninstall.log
msiexec /x {PRODUCT-CODE} /qn /norestart /l*v uninstall.log
```

Repair and uninstall take the scope of the installed product by themselves; run them elevated for a per-machine installation. A per-machine package does not upgrade or remove a per-user installation (or the other way round); uninstall the other one first. That rule is Windows Installer's, not verified here.

Without any property the package installs **per user**, also when run as SYSTEM: a deployment tool that installs in system context must pass `ALLUSERS=1`.

### Exit codes

From Microsoft's list (<https://learn.microsoft.com/en-us/windows/win32/msi/error-codes>):

| Code | Meaning |
|---|---|
| 0 | Success. |
| 1602 | The user cancelled the installation. |
| 1603 | Fatal error during installation. This package also returns it when a **newer version is already installed** (the downgrade is refused; the log carries "A newer version of solidedge-mcp is already installed", measured). |
| 1618 | Another installation is already in progress; retry when it has finished. |
| 1638 | Another version of this product is already installed: here, a different build of the version that is installed (measured). |
| 1641 | Success; the installer started a restart. This package never asks for one. |
| 3010 | Success; a restart is required to finish. This package never asks for one. |

### Deployment tools (Group Policy, Intune, Configuration Manager)

What holds for any MSI:

- Deploy to **devices / in system context** → per machine. Pass `ALLUSERS=1` explicitly; this package's default is per user and SYSTEM has a profile of its own.
- Deploy to **users / in user context** → per user: `ALLUSERS=2 MSIINSTALLPERUSER=1` (the default). No administrator rights are needed.
- Use `/qn` (most tools add it), keep `ADD_TO_PATH=0` in mind if PATH is managed centrally, and treat 3010 and 1641 as success.
- Detection: the product code is in the uninstall entry's key name and in Windows Installer's product list; the UpgradeCode, the same for every version, is `{4052C8D8-F462-4F60-9295-BF80076DFFBB}`.

## Updating with `solidedge-mcp update install`

An installed copy can update itself on request: `solidedge-mcp update install` downloads the newer release's package and `.sha256` from GitHub, checks the SHA-256 and runs `%SystemRoot%\System32\msiexec.exe /i <package> /passive /norestart` with the properties of the scope it finds the program in (`ALLUSERS=2 MSIINSTALLPERUSER=1` in `%LOCALAPPDATA%\Programs\solidedge-mcp`, `ALLUSERS=1` in `%ProgramFiles%\solidedge-mcp`; elsewhere it asks for `--scope user` or `--scope machine`). `--dry-run` prints the command without running it. The checksum proves integrity, not authorship: the package is not code-signed. The command never runs on its own, and the server never runs it. Sites that manage versions themselves install with `UPDATECHECK=off`. Details: [`crates/solidedge-mcp/README.md`](../crates/solidedge-mcp/README.md#updates).

`test-install.ps1` does not cover this yet: it would need a local release feed serving a test package over HTTPS or on `127.0.0.1` (`SE_MCP_UPDATE_FEED`) and a way to run the installed copy against it. Until it does, check it by hand on the clean VM (below, steps 9 and 10).

## What uninstall leaves behind

The four installed files, the install folder (when empty) and the PATH entry go. These stay, per user, on purpose:

- `%LOCALAPPDATA%\solidedge-mcp-rs\index.db` (or wherever `SE_MCP_INDEX` pointed): the API index
- `%LOCALAPPDATA%\solidedge-mcp-rs\help-cache\` (or `SE_MCP_HELP_CACHE`): decompiled SDK help
- `%LOCALAPPDATA%\solidedge-mcp-rs\SDK\`: the per-user SDK copy, when `sdk install` used it
- MCP client configurations that name the server, and any `SE_MCP_*` environment variables you set

To remove them, delete `%LOCALAPPDATA%\solidedge-mcp-rs` (for each user who used the server) and the client entries by hand.

## Testing

### Automated, per user

```powershell
powershell -ExecutionPolicy Bypass -File installer\test-install.ps1 [-ScratchRoot <empty folder>]
```

Builds test packages 0.0.1 (twice) and 0.0.2 into `target\installer\test`, then, silently and per user into the scratch folder: installs 0.0.1, repairs it, refuses a rebuild of 0.0.1 (1638), upgrades to 0.0.2, refuses the downgrade (1603), uninstalls, installs 0.0.2 with `ADD_TO_PATH=0` and uninstalls again. After every step it checks the files, `solidedge-mcp.exe --version`, the Add/Remove Programs entry (one, with the right version, publisher, links and folder), that the product is registered per user, the user PATH (the folder exactly once, found from a fresh PATH; byte for byte as before after an uninstall or with the feature off), and that the system PATH did not change. It refuses to start elevated or with the product already installed, and its `finally` block uninstalls whatever it installed. On a CI runner, which is always elevated, `-AllowElevatedCiRunner` (honoured only with `CI=true`) lets it run; every install still carries `ALLUSERS=2 MSIINSTALLPERUSER=1`.

### Without installing, both scopes

```powershell
powershell -ExecutionPolicy Bypass -File installer\inspect-package.ps1 -Package target\installer\solidedge-mcp-<version>-x64.msi
```

Prints the summary information, the scope properties, the Directory, Component, Environment, Registry, Upgrade, LaunchCondition, CustomAction and Feature rows, then opens copies of the package as installer sessions (no user interface, machine state ignored), runs only the costing actions and shows, per scope, the install folder, which PATH component is enabled and whether the product is registered per user or per machine. Nothing is installed.

### Manual checklist for a clean virtual machine

Use a fresh Windows 10 or 11 x64 VM with a standard user and an administrator account. After every step open a **new** terminal, run `solidedge-mcp --version` (expect `solidedge-mcp <version>`) and `where solidedge-mcp`, and note what is in Settings > Apps.

1. **Interactive, per user, as the standard user.** Double-click the `.msi`. SmartScreen warns (unsigned): More info → Run anyway. Welcome → accept the licence (shows the MIT and Apache-2.0 texts) → scope: keep "Just for me" → features: both on → Install. Expect: no elevation prompt (the Install button may still show the shield: the stock WixUI button shows it whenever `ALLUSERS` is set, and it is 2 here); the last page says to run `solidedge-mcp index build`; files in `%LOCALAPPDATA%\Programs\solidedge-mcp`; the folder first in the user `PATH` (`reg query HKCU\Environment /v PATH`); the system `Path` unchanged; the app in Settings > Apps for this user only (sign in as the other user: not listed).
2. **Interactive, per machine, as the standard user, then as the administrator.** Uninstall step 1 first. Choose "For everyone": the Install button shows the shield and Windows asks for administrator credentials (standard user) or consent (administrator). Decline once and note what the installer reports, then accept. Expect: files in `C:\Program Files\solidedge-mcp`, the folder last in the system `Path`, the user `PATH` unchanged, the app listed for both users, both users can run `solidedge-mcp --version` in a new terminal. Also try "Browse" on the features page to change the folder.
3. **Silent, per machine, from an elevated prompt.** `msiexec /i <msi> /qn /norestart /l*v pm.log ALLUSERS=1`; expect exit 0 and the same result as step 2. Check the log for `ALLUSERS = 1` in the server properties.
4. **Silent, per user, from a standard prompt.** `msiexec /i <msi> /qn /norestart /l*v pu.log ALLUSERS=2 MSIINSTALLPERUSER=1`; expect exit 0, no prompt, the log line "MSI_LUA: ... Per-User mode. No elevation is required.", the result of step 1.
5. **Upgrade.** With version A installed (each scope in turn), run the install command of the same scope with a newer package B: exit 0, one entry in Settings > Apps showing B, `README.txt` in the install folder starts with B's version, the PATH entry once. Then run A's package: exit 1603 with the "newer version" message, B still installed.
6. **Repair.** Delete `README.txt` from the install folder; `msiexec /fa <msi of the installed version> /qn /l*v repair.log` (elevated for per machine): exit 0, the file is back. Also Settings > Apps > Modify > Repair in the UI.
7. **Silent uninstall.** `msiexec /x <msi> /qn /norestart /l*v x.log` (elevated for per machine): exit 0; the install folder is gone, the PATH entry is gone (compare `reg query` output with the one saved before step 1; for the system `Path` a final `;` may be gone), the app is not in Settings > Apps, `solidedge-mcp --version` in a new terminal is "not recognized"; `%LOCALAPPDATA%\solidedge-mcp-rs` is still there if `index build` was run.
8. **System context.** Install with `ALLUSERS=1` as SYSTEM (for example through the deployment tool or `psexec -s`), then check step 3's result; and once without any property, to see the per-user install into SYSTEM's profile that the deployment note warns about.
9. **Update, per user.** Install an older package per user (step 4, with a version below the latest release). Run `solidedge-mcp update check`: it names both versions and says a newer one is available. Run `solidedge-mcp update install --dry-run`: it prints the trust note, `checksum matches: <hash>` (compare with the release's `.sha256`), `Installing per user (from the folder this copy runs from)` and the `msiexec` command with `ALLUSERS=2 MSIINSTALLPERUSER=1`, and leaves the package in a folder under `%TEMP%`. Then run `solidedge-mcp update install` with no MCP client open: no elevation prompt, exit 0, `solidedge-mcp --version` in a new terminal shows the new version, Settings > Apps shows one entry. Repeat with an MCP client holding the server open and note the exit code (3010 means Windows finishes at the next restart).
10. **Update, per machine, and the off switch.** With an older package installed per machine (step 3), run `solidedge-mcp update install` from a standard prompt: it says Windows will ask for elevation, the prompt appears; accept, expect exit 0 and the new version for both users. Uninstall, install the older package again with `UPDATECHECK=off` (each scope in turn): `reg query HKCU\Environment /v SE_MCP_UPDATE_CHECK` (per user) or the system environment key (per machine) shows `off`; in a new terminal `solidedge-mcp update check` prints "update checks are switched off on this machine (SE_MCP_UPDATE_CHECK)" and exits 1; after uninstalling, the variable is gone.
