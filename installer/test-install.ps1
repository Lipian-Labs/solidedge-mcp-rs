# SPDX-License-Identifier: MIT OR Apache-2.0
<#
.SYNOPSIS
Installs, repairs, upgrades, downgrades and uninstalls the package PER USER, silently, into a
scratch folder, and checks every step. Leaves the computer as it found it.

.DESCRIPTION
Builds two test packages, version A and a higher version B (installer\build.ps1 -Version), unless
-PackageA and -PackageB name existing ones, then runs:

  1. install A (PATH feature on)  files, --version, Add/Remove Programs entry, per-user context,
                                  default folder resolution, user PATH holds the folder once,
                                  the folder resolves from a fresh PATH, system PATH untouched
  2. repair A (/fa)               a deleted file comes back
  2b. a rebuild of version A      refused with 1638 (same ProductCode, different package)
  3. upgrade to B                 files are B's, one Add/Remove Programs entry, B's product code
  4. downgrade to A               refused with 1603, B still installed
  5. uninstall B                  files and entry gone, user PATH exactly as before
  6. install B, ADD_TO_PATH=0     user PATH unchanged, AddToPath feature absent
  7. uninstall B                  nothing left

and checks at the end that a fake index seeded in the scratch data folder and the real per-user
data folder are untouched. Every msiexec command line carries ALLUSERS=2 MSIINSTALLPERUSER=1, so
nothing is ever installed per machine, and /qn, so no dialog or elevation prompt can appear.
Whatever fails, the finally block uninstalls every per-user copy of the product this run
installed.

It refuses to start from an elevated (administrator) process, and when the product is already
installed. -AllowElevatedCiRunner lets it run elevated on a disposable CI runner (GitHub-hosted
runners are elevated): it is honoured only when the CI environment variable is "true", and the
installs stay per user.

Logs go to <ScratchRoot>\logs. Exit code 0 when every check passed, 1 otherwise.

.PARAMETER ScratchRoot
Folder for the install folder, the logs and the fake data folder. Default: %TEMP%\solidedge-mcp-msi-test.
It must not exist or must be empty.
#>
[CmdletBinding()]
param(
    [string]$ScratchRoot = (Join-Path ([IO.Path]::GetTempPath()) 'solidedge-mcp-msi-test'),
    [string]$VersionA = '0.0.1',
    [string]$VersionB = '0.0.2',
    [string]$PackageA,
    [string]$PackageB,
    [string]$PackageARebuilt,
    [switch]$AllowElevatedCiRunner
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'msi-tools.ps1')

$RepoRoot = Split-Path -Parent $PSScriptRoot
$ExitDowngradeRefused = 1603   # ERROR_INSTALL_FAILURE: the LaunchCondition NOT WIX_DOWNGRADE_DETECTED fails.
$PerUserArgs = 'ALLUSERS=2 MSIINSTALLPERUSER=1'

$script:results = New-Object Collections.Generic.List[object]
$script:failed = $false

function Write-Step([string]$Text) { Write-Host ''; Write-Host "=== $Text" }

function Check([string]$Name, [bool]$Ok, [string]$Detail = '') {
    $script:results.Add([pscustomobject]@{ Check = $Name; Result = $(if ($Ok) { 'PASS' } else { 'FAIL' }); Detail = $Detail })
    $mark = if ($Ok) { 'PASS' } else { 'FAIL' }
    Write-Host ("  [{0}] {1}{2}" -f $mark, $Name, $(if ($Detail) { " -- $Detail" } else { '' }))
    if (-not $Ok) { $script:failed = $true; throw "Check failed: $Name $Detail" }
}

function Test-Elevated {
    ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Invoke-Msiexec([string]$Arguments, [string]$LogName) {
    $log = Join-Path $script:LogDir "$LogName.log"
    $all = "$Arguments /qn /norestart /l*v `"$log`""
    Write-Host "  msiexec $all"
    $p = Start-Process -FilePath 'msiexec.exe' -ArgumentList $all -Wait -PassThru
    Write-Host "  exit code $($p.ExitCode)"
    [pscustomobject]@{ ExitCode = $p.ExitCode; Log = $log }
}

function Get-UserPath {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment')
    try {
        if ($null -eq $key -or -not ($key.GetValueNames() -contains 'PATH')) { return [pscustomobject]@{ Exists = $false; Kind = ''; Value = '' } }
        [pscustomobject]@{ Exists = $true; Kind = [string]$key.GetValueKind('PATH'); Value = [string]$key.GetValue('PATH', '', 'DoNotExpandEnvironmentNames') }
    } finally { if ($null -ne $key) { $key.Close() } }
}

function Get-SystemPath {
    $key = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey('SYSTEM\CurrentControlSet\Control\Session Manager\Environment')
    try { [string]$key.GetValue('Path', '', 'DoNotExpandEnvironmentNames') } finally { $key.Close() }
}

function Format-PathState($State) { "{0}|{1}|{2}" -f $State.Exists, $State.Kind, $State.Value }

function Get-PathEntryCount([string]$PathValue, [string]$Folder) {
    $want = $Folder.TrimEnd('\')
    @($PathValue.Split(';') | Where-Object { $_ -and ([Environment]::ExpandEnvironmentVariables($_).TrimEnd('\') -ieq $want) }).Count
}

function Get-RelatedProducts([string]$UpgradeCode) {
    $installer = Get-MsiInstaller
    $list = Get-ComProperty $installer 'RelatedProducts' @($UpgradeCode)
    $codes = @()
    $count = Get-ComProperty $list 'Count'
    for ($i = 0; $i -lt $count; $i++) { $codes += [string](Get-ComProperty $list 'Item' @($i)) }
    , $codes
}

function Get-ProductInfo([string]$ProductCode, [string]$Attribute) {
    $installer = Get-MsiInstaller
    try { [string](Get-ComProperty $installer 'ProductInfo' @($ProductCode, $Attribute)) } catch { '' }
}

function Get-UninstallEntries([Microsoft.Win32.RegistryKey]$Hive) {
    # Emits the entries one by one: wrap the call in @() to count them.
    $key = $Hive.OpenSubKey('Software\Microsoft\Windows\CurrentVersion\Uninstall')
    if ($null -eq $key) { return }
    try {
        $found = @()
        foreach ($name in $key.GetSubKeyNames()) {
            $sub = $key.OpenSubKey($name)
            if ($null -eq $sub) { continue }
            try {
                if ([string]$sub.GetValue('DisplayName', '') -eq 'solidedge-mcp') {
                    $found += [pscustomobject]@{
                        Key = $name; DisplayVersion = [string]$sub.GetValue('DisplayVersion', '')
                        Publisher = [string]$sub.GetValue('Publisher', ''); HelpLink = [string]$sub.GetValue('HelpLink', '')
                        URLInfoAbout = [string]$sub.GetValue('URLInfoAbout', '')
                        InstallLocation = [string]$sub.GetValue('InstallLocation', '')
                    }
                }
            } finally { $sub.Close() }
        }
        $found
    } finally { $key.Close() }
}

# Windows Installer's packed form of a GUID: each of the first three groups reversed, then each
# byte of the last two groups with its two hex digits swapped.
function ConvertTo-PackedGuid([string]$Guid) {
    $g = $Guid.Trim('{', '}').Replace('-', '').ToUpperInvariant()
    $rev = { param($x) -join ($x.ToCharArray()[($x.Length - 1)..0]) }
    $out = (& $rev $g.Substring(0, 8)) + (& $rev $g.Substring(8, 4)) + (& $rev $g.Substring(12, 4))
    for ($i = 16; $i -lt 32; $i += 2) { $out += $g.Substring($i + 1, 1) + $g.Substring($i, 1) }
    $out
}

function Test-UserProductRegistration([string]$ProductCode) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Software\Microsoft\Installer\Products\$(ConvertTo-PackedGuid $ProductCode)")
    if ($null -eq $key) { return $false }
    $key.Close()
    $true
}

function Get-PackageInfo([string]$Path) {
    $db = Open-MsiDatabase $Path
    try {
        [pscustomobject]@{
            Path = (Resolve-Path -LiteralPath $Path).Path
            ProductCode = Get-MsiProperty $db 'ProductCode'
            UpgradeCode = Get-MsiProperty $db 'UpgradeCode'
            Version = Get-MsiProperty $db 'ProductVersion'
        }
    } finally { Close-ComObject $db }
}

function Get-FolderSnapshot([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return '<absent>' }
    (Get-ChildItem -LiteralPath $Path -Force | Sort-Object Name | ForEach-Object { "{0}|{1}|{2:o}" -f $_.Name, $(if ($_.PSIsContainer) { 'dir' } else { $_.Length }), $_.LastWriteTimeUtc }) -join "`n"
}

# --- Refusals ----------------------------------------------------------------------------------------
if (Test-Elevated) {
    if (-not ($AllowElevatedCiRunner -and $env:CI -eq 'true')) {
        Write-Error 'Refusing to run elevated: this test installs per user only and must run from a standard (non-administrator) prompt. On a disposable CI runner pass -AllowElevatedCiRunner (needs CI=true).'
        exit 2
    }
    Write-Host 'Elevated, but on a CI runner (-AllowElevatedCiRunner, CI=true): every install stays per user.'
}

$ScratchRoot = [IO.Path]::GetFullPath($ScratchRoot)
if ((Test-Path -LiteralPath $ScratchRoot) -and @(Get-ChildItem -LiteralPath $ScratchRoot -Force).Count -gt 0) {
    Write-Error "Scratch folder $ScratchRoot is not empty; remove it or pass another -ScratchRoot."
    exit 2
}
$script:LogDir = Join-Path $ScratchRoot 'logs'
$InstallDir = Join-Path $ScratchRoot 'install\solidedge-mcp\'
$FakeDataDir = Join-Path $ScratchRoot 'data\solidedge-mcp-rs'
New-Item -ItemType Directory -Force -Path $script:LogDir, $FakeDataDir | Out-Null

# --- Packages ------------------------------------------------------------------------------------------
if (-not $PackageA -or -not $PackageB -or -not $PackageARebuilt) {
    $testOut = Join-Path $RepoRoot 'target\installer\test'
    Write-Step "Building test packages $VersionA (twice) and $VersionB into $testOut"
    & (Join-Path $PSScriptRoot 'build.ps1') -Version $VersionA -OutDir $testOut
    & (Join-Path $PSScriptRoot 'build.ps1') -Version $VersionA -OutDir (Join-Path $testOut 'rebuilt') -SkipBuild
    & (Join-Path $PSScriptRoot 'build.ps1') -Version $VersionB -OutDir $testOut -SkipBuild
    $PackageA = Join-Path $testOut "solidedge-mcp-$VersionA-x64.msi"
    $PackageARebuilt = Join-Path $testOut "rebuilt\solidedge-mcp-$VersionA-x64.msi"
    $PackageB = Join-Path $testOut "solidedge-mcp-$VersionB-x64.msi"
}
$A = Get-PackageInfo $PackageA
$A2 = Get-PackageInfo $PackageARebuilt
$B = Get-PackageInfo $PackageB
if ($A2.ProductCode -ne $A.ProductCode -or $A2.Version -ne $A.Version) { throw 'The rebuilt package A must have the same version and ProductCode as A.' }
if ($A.UpgradeCode -ne $B.UpgradeCode) { throw 'The two packages have different UpgradeCodes.' }
if ([version]$B.Version -le [version]$A.Version) { throw "Package B ($($B.Version)) must be newer than A ($($A.Version))." }
$upgradeCode = $A.UpgradeCode

$cargoVersion = $null
foreach ($line in Get-Content -LiteralPath (Join-Path $RepoRoot 'Cargo.toml')) {
    if ($line -match '^\s*version\s*=\s*"([^"]+)"') { $cargoVersion = $Matches[1]; break }
}

$already = Get-RelatedProducts $upgradeCode
if ($already.Count -gt 0) {
    Write-Error "solidedge-mcp is already installed ($($already -join ', ')). Uninstall it first; this test needs a clean state."
    exit 2
}

# --- Starting state ------------------------------------------------------------------------------------
$userPathBefore = Get-UserPath
$systemPathBefore = Get-SystemPath
$realDataDir = Join-Path $env:LOCALAPPDATA 'solidedge-mcp-rs'
$realDataBefore = Get-FolderSnapshot $realDataDir
$fakeIndex = Join-Path $FakeDataDir 'index.db'
[IO.File]::WriteAllText($fakeIndex, "FAKE INDEX written by installer/test-install.ps1; the installer must never touch it.`n")
$fakeHashBefore = (Get-FileHash -Algorithm SHA256 -LiteralPath $fakeIndex).Hash

Write-Host "Package A: $($A.Version) $($A.ProductCode)"
Write-Host "Package B: $($B.Version) $($B.ProductCode)"
Write-Host "Install folder: $InstallDir"
Write-Host "User PATH before: $($userPathBefore.Kind), $($userPathBefore.Value.Length) characters"

$installedHere = @{}
$exe = Join-Path $InstallDir 'solidedge-mcp.exe'
$expectedFiles = @('solidedge-mcp.exe', 'LICENSE-MIT', 'LICENSE-APACHE', 'README.txt')

function Assert-Installed($Package, [bool]$PathFeature) {
    foreach ($f in $expectedFiles) { Check "file $f present" (Test-Path -LiteralPath (Join-Path $InstallDir $f) -PathType Leaf) }
    $out = (& $exe --version 2>&1 | Out-String).Trim()
    Check 'solidedge-mcp.exe --version runs' ($LASTEXITCODE -eq 0) $out
    Check 'binary reports the Cargo.toml version' ($out -eq "solidedge-mcp $cargoVersion") "expected 'solidedge-mcp $cargoVersion'"
    $readme = Get-Content -Raw -LiteralPath (Join-Path $InstallDir 'README.txt')
    Check "README.txt is version $($Package.Version)" ($readme.StartsWith("solidedge-mcp $($Package.Version)"))

    # Measured on Windows 11: for a per-user install the Windows Installer service writes the
    # Add/Remove Programs key under HKLM\...\Uninstall\{ProductCode}, not under HKCU, and registers
    # the product for the user (HKCU\Software\Microsoft\Installer\Products\<packed code>).
    $entries = @(Get-UninstallEntries ([Microsoft.Win32.Registry]::LocalMachine)) + @(Get-UninstallEntries ([Microsoft.Win32.Registry]::CurrentUser))
    Check 'one Add/Remove Programs entry (HKLM or HKCU Uninstall)' ($entries.Count -eq 1) "found $($entries.Count)"
    $entry = $entries[0]
    Check 'entry is this product code' ($entry.Key -eq $Package.ProductCode) $entry.Key
    Check "entry DisplayVersion $($Package.Version)" ($entry.DisplayVersion -eq $Package.Version) $entry.DisplayVersion
    Check 'entry Publisher' ($entry.Publisher -eq 'The solidedge-mcp-rs contributors') $entry.Publisher
    Check 'entry help and about links' ($entry.HelpLink -like 'https://github.com/Lipian-Labs/solidedge-mcp-rs*' -and $entry.URLInfoAbout -eq 'https://github.com/Lipian-Labs/solidedge-mcp-rs')
    Check 'entry InstallLocation is the install folder' ($entry.InstallLocation -ieq $InstallDir) $entry.InstallLocation
    Check 'installed per user (AssignmentType 0)' ((Get-ProductInfo $Package.ProductCode 'AssignmentType') -eq '0')
    Check 'registered for this user (HKCU Installer\Products)' (Test-UserProductRegistration $Package.ProductCode)
    $related = Get-RelatedProducts $upgradeCode
    Check 'exactly one installed product with our UpgradeCode' ($related.Count -eq 1 -and $related[0] -eq $Package.ProductCode) ($related -join ', ')

    $userPath = Get-UserPath
    $count = Get-PathEntryCount $userPath.Value $InstallDir
    if ($PathFeature) {
        Check 'user PATH holds the install folder exactly once' ($count -eq 1) "found $count"
        Check 'user PATH value kind unchanged' ($userPath.Kind -eq $userPathBefore.Kind -or -not $userPathBefore.Exists) $userPath.Kind
        $installer = Get-MsiInstaller
        Check 'AddToPath feature installed' ([int](Get-ComProperty $installer 'FeatureState' @($Package.ProductCode, 'AddToPath')) -eq 3)
        # A new shell: PATH as Windows builds it for a new process (system, then user).
        $saved = $env:Path
        try {
            $env:Path = [Environment]::ExpandEnvironmentVariables((Get-SystemPath) + ';' + $userPath.Value)
            $where = @(& where.exe solidedge-mcp 2>$null)
            Check 'a fresh PATH finds the installed solidedge-mcp' (@($where | Where-Object { $_ -ieq $exe }).Count -eq 1) ($where -join '; ')
        } finally { $env:Path = $saved }
    } else {
        Check 'user PATH unchanged (PATH feature off)' ((Format-PathState $userPath) -ceq (Format-PathState $userPathBefore))
        $installer = Get-MsiInstaller
        Check 'AddToPath feature absent' ([int](Get-ComProperty $installer 'FeatureState' @($Package.ProductCode, 'AddToPath')) -eq 2)
    }
    Check 'system PATH untouched' ((Get-SystemPath) -ceq $systemPathBefore)
}

function Assert-Uninstalled {
    $left = @(Get-ChildItem -LiteralPath $InstallDir -Force -ErrorAction SilentlyContinue)
    Check 'install folder holds no files' ($left.Count -eq 0) (($left | ForEach-Object { $_.Name }) -join ', ')
    Check 'no Add/Remove Programs entry (HKLM and HKCU Uninstall)' ((@(Get-UninstallEntries ([Microsoft.Win32.Registry]::LocalMachine)).Count + @(Get-UninstallEntries ([Microsoft.Win32.Registry]::CurrentUser)).Count) -eq 0)
    Check 'no per-user product registration left' (-not (Test-UserProductRegistration $A.ProductCode) -and -not (Test-UserProductRegistration $B.ProductCode))
    Check 'no installed product with our UpgradeCode' ((Get-RelatedProducts $upgradeCode).Count -eq 0)
    Check 'user PATH exactly as before' ((Format-PathState (Get-UserPath)) -ceq (Format-PathState $userPathBefore))
    Check 'system PATH untouched' ((Get-SystemPath) -ceq $systemPathBefore)
}

$folderArg = "INSTALLFOLDER=`"$InstallDir`""
try {
    Write-Step "1. Install $($A.Version) per user, PATH feature on (the default)"
    $r = Invoke-Msiexec "/i `"$($A.Path)`" $PerUserArgs $folderArg" '1-install-A'
    $installedHere[$A.ProductCode] = $true
    Check 'msiexec exit code 0' ($r.ExitCode -eq 0) "$($r.ExitCode)"
    $log = Get-Content -LiteralPath $r.Log
    if (-not (Test-Elevated)) {
        # The line records Windows Installer's no-elevation decision; checked only when not elevated
        # (on a CI runner the process is elevated already and the line may not be written).
        Check 'Windows Installer: dual mode package, per-user mode, no elevation required' (@($log | Select-String -SimpleMatch 'MSI_LUA: Package is a dual mode package and is being installed in Per-User mode. No elevation is required.').Count -ge 1)
    }
    $pf64 = @($log | Select-String -Pattern '^Property\(S\): ProgramFiles64Folder = (.*)$' | ForEach-Object { $_.Matches[0].Groups[1].Value.Trim() }) | Select-Object -Last 1
    $expectedPf = (Join-Path $env:LOCALAPPDATA 'Programs') + '\'
    Check 'per-user context resolves ProgramFiles64Folder to %LOCALAPPDATA%\Programs' ($pf64 -ieq $expectedPf) $pf64
    $allusers = @($log | Select-String -Pattern '^Property\(S\): ALLUSERS = ' ).Count
    Check 'server-side ALLUSERS reset to empty (per-user context)' ($allusers -eq 0) 'no ALLUSERS line in the server property dump'
    $userComp = @($log | Select-String -Pattern 'Component: PathUser; Installed: Absent;\s+Request: Local;\s+Action: Local').Count
    $systemComp = @($log | Select-String -Pattern 'Component: PathSystem; Installed: Absent;\s+Request: \w+;\s+Action: Null').Count
    Check 'PathUser component installed, PathSystem left out' ($userComp -ge 1 -and $systemComp -ge 1)
    Assert-Installed $A $true

    Write-Step "2. Repair $($A.Version) (/fa) after deleting README.txt"
    Remove-Item -LiteralPath (Join-Path $InstallDir 'README.txt')
    $r = Invoke-Msiexec "/fa `"$($A.Path)`"" '2-repair-A'
    Check 'msiexec exit code 0' ($r.ExitCode -eq 0) "$($r.ExitCode)"
    Check 'README.txt restored' (Test-Path -LiteralPath (Join-Path $InstallDir 'README.txt'))
    Assert-Installed $A $true

    Write-Step "2b. A different build of the installed version $($A.Version) is refused"
    $r = Invoke-Msiexec "/i `"$($A2.Path)`" $PerUserArgs $folderArg" '2b-rebuilt-A'
    Check 'msiexec exit code 1638 (another version of this product is already installed)' ($r.ExitCode -eq 1638) "$($r.ExitCode)"
    Assert-Installed $A $true

    Write-Step "3. Upgrade $($A.Version) -> $($B.Version)"
    $r = Invoke-Msiexec "/i `"$($B.Path)`" $PerUserArgs $folderArg" '3-upgrade-B'
    $installedHere[$B.ProductCode] = $true
    Check 'msiexec exit code 0' ($r.ExitCode -eq 0) "$($r.ExitCode)"
    Check "$($A.Version) is no longer installed" ((Get-ProductInfo $A.ProductCode 'VersionString') -eq '')
    Assert-Installed $B $true

    Write-Step "4. Downgrade $($B.Version) -> $($A.Version) is refused"
    $r = Invoke-Msiexec "/i `"$($A.Path)`" $PerUserArgs $folderArg" '4-downgrade-A'
    Check "msiexec exit code $ExitDowngradeRefused" ($r.ExitCode -eq $ExitDowngradeRefused) "$($r.ExitCode)"
    Check 'the log carries the downgrade message' (@(Get-Content -LiteralPath $r.Log | Select-String -SimpleMatch 'A newer version of solidedge-mcp is already installed').Count -ge 1)
    Assert-Installed $B $true

    Write-Step "5. Uninstall $($B.Version)"
    $r = Invoke-Msiexec "/x `"$($B.Path)`"" '5-uninstall-B'
    Check 'msiexec exit code 0' ($r.ExitCode -eq 0) "$($r.ExitCode)"
    $installedHere.Remove($B.ProductCode); $installedHere.Remove($A.ProductCode)
    Assert-Uninstalled

    Write-Step "6. Install $($B.Version) with ADD_TO_PATH=0"
    $r = Invoke-Msiexec "/i `"$($B.Path)`" $PerUserArgs $folderArg ADD_TO_PATH=0" '6-install-B-nopath'
    $installedHere[$B.ProductCode] = $true
    Check 'msiexec exit code 0' ($r.ExitCode -eq 0) "$($r.ExitCode)"
    Assert-Installed $B $false

    Write-Step "7. Uninstall $($B.Version)"
    $r = Invoke-Msiexec "/x $($B.ProductCode)" '7-uninstall-B'
    Check 'msiexec exit code 0' ($r.ExitCode -eq 0) "$($r.ExitCode)"
    $installedHere.Remove($B.ProductCode)
    Assert-Uninstalled
} catch {
    $script:failed = $true
    Write-Host ''
    Write-Host "STOPPED: $($_.Exception.Message)"
} finally {
    Write-Step 'Cleanup and final state'
    foreach ($code in (Get-RelatedProducts $upgradeCode)) {
        if ((Get-ProductInfo $code 'AssignmentType') -eq '0') {
            Write-Host "  still installed per user: $code; uninstalling"
            $r = Invoke-Msiexec "/x $code" "cleanup-$code"
            if ($r.ExitCode -ne 0) { Write-Host "  CLEANUP FAILED ($($r.ExitCode)); remove it with: msiexec /x $code" }
        } else {
            Write-Host "  installed per machine, not by this test, left alone: $code"
        }
    }
    $finalPath = Get-UserPath
    $pathOk = (Format-PathState $finalPath) -ceq (Format-PathState $userPathBefore)
    $fakeOk = (Test-Path -LiteralPath $fakeIndex) -and ((Get-FileHash -Algorithm SHA256 -LiteralPath $fakeIndex).Hash -eq $fakeHashBefore)
    $realOk = (Get-FolderSnapshot $realDataDir) -ceq $realDataBefore
    $installLeft = @(Get-ChildItem -LiteralPath (Join-Path $ScratchRoot 'install') -Recurse -Force -File -ErrorAction SilentlyContinue)
    $final = @(
        [pscustomobject]@{ Check = 'final: user PATH identical to the start'; Result = $(if ($pathOk) { 'PASS' } else { 'FAIL' }); Detail = '' },
        [pscustomobject]@{ Check = 'final: no product with our UpgradeCode'; Result = $(if ((Get-RelatedProducts $upgradeCode).Count -eq 0) { 'PASS' } else { 'FAIL' }); Detail = '' },
        [pscustomobject]@{ Check = 'final: no installed files left in the scratch install folder'; Result = $(if ($installLeft.Count -eq 0) { 'PASS' } else { 'FAIL' }); Detail = (($installLeft | ForEach-Object { $_.FullName }) -join ', ') },
        [pscustomobject]@{ Check = 'final: fake index in the scratch data folder untouched'; Result = $(if ($fakeOk) { 'PASS' } else { 'FAIL' }); Detail = '' },
        [pscustomobject]@{ Check = 'final: real per-user data folder untouched'; Result = $(if ($realOk) { 'PASS' } else { 'FAIL' }); Detail = '' },
        [pscustomobject]@{ Check = 'final: system PATH untouched'; Result = $(if ((Get-SystemPath) -ceq $systemPathBefore) { 'PASS' } else { 'FAIL' }); Detail = '' }
    )
    foreach ($f in $final) {
        $script:results.Add($f)
        Write-Host ("  [{0}] {1}{2}" -f $f.Result, $f.Check, $(if ($f.Detail) { " -- $($f.Detail)" } else { '' }))
        if ($f.Result -ne 'PASS') { $script:failed = $true }
    }
    if (-not $pathOk) {
        Write-Host "  User PATH at the start: $(Format-PathState $userPathBefore)"
        Write-Host "  User PATH now:          $(Format-PathState $finalPath)"
    }
    $pass = @($script:results | Where-Object { $_.Result -eq 'PASS' }).Count
    $fail = @($script:results | Where-Object { $_.Result -ne 'PASS' }).Count
    Write-Host ''
    Write-Host "Checks: $pass passed, $fail failed. Logs: $script:LogDir"
}
if ($script:failed) { exit 1 }
exit 0
