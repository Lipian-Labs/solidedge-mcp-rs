# SPDX-License-Identifier: MIT OR Apache-2.0
<#
.SYNOPSIS
Builds the Windows Installer package for solidedge-mcp: target\installer\solidedge-mcp-<version>-x64.msi
and its .sha256 file.

.DESCRIPTION
1. Builds the release binary (cargo build --release --locked -p solidedge-mcp) unless -SkipBuild.
2. Takes the version from [workspace.package] in Cargo.toml, or from -Version for test builds.
3. Restores WiX from the dotnet tool manifest (.config\dotnet-tools.json, the one pinned version)
   and its UI extension of the same version.
4. Writes the licence text for the UI (License.rtf, from LICENSE-MIT and LICENSE-APACHE) and the
   installed README.txt (from installer\package-readme.txt) into the intermediate folder.
5. Runs `wix build`, then the ICE validation (`wix msi validate`) and the custom-action check
   (no custom action may run code) unless -SkipValidation. Warnings fail the build.
6. Writes <msi>.sha256 ("<hash>  <file name>", the format sha256sum -c reads).

Building with WiX v7 requires accepting the WiX Toolset's Open Source Maintenance Fee EULA; this
script accepts it on the command line (-acceptEula). See installer\README.md, "WiX version and
licence", before you run it.

.PARAMETER Version
MSI version to stamp instead of the Cargo.toml version (major.minor.build, each part within the
Windows Installer limits 255.255.65535). For test builds only: the binary still reports the
Cargo.toml version.

.PARAMETER SkipBuild
Package the existing target\release\solidedge-mcp.exe instead of building it.

.PARAMETER SkipValidation
Skip the ICE validation and the custom-action check.

.PARAMETER OutDir
Output folder; default target\installer.
#>
[CmdletBinding()]
param(
    [string]$Version,
    [switch]$SkipBuild,
    [switch]$SkipValidation,
    [string]$OutDir
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'msi-tools.ps1')

$RepoRoot = Split-Path -Parent $PSScriptRoot
if (-not $OutDir) { $OutDir = Join-Path $RepoRoot 'target\installer' }
$OutDir = [IO.Path]::GetFullPath($OutDir)
$ObjDir = Join-Path $OutDir 'obj'
$WxsMain = Join-Path $PSScriptRoot 'solidedge-mcp.wxs'
$WxsUi = Join-Path $PSScriptRoot 'ui.wxs'

function Invoke-Native([string]$File, [string[]]$Arguments) {
    & $File @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$File $($Arguments -join ' ') exited with $LASTEXITCODE" }
}

function Get-WorkspaceVersion([string]$CargoToml) {
    $section = ''
    foreach ($line in Get-Content -LiteralPath $CargoToml) {
        if ($line -match '^\s*\[([^\]]+)\]\s*(#.*)?$') { $section = $Matches[1].Trim(); continue }
        if ($section -eq 'workspace.package' -and $line -match '^\s*version\s*=\s*"([^"]+)"') { return $Matches[1] }
    }
    throw "No version in [workspace.package] of $CargoToml"
}

# Windows Installer's ProductVersion is major.minor.build with major and minor up to 255 and build
# up to 65535; a fourth field is ignored by upgrades, so it is not accepted here.
function Assert-MsiVersion([string]$Value, [string]$Source) {
    if ($Value -notmatch '^(\d+)\.(\d+)\.(\d+)$') {
        throw "$Source '$Value' is not a Windows Installer version (major.minor.build, digits only, no pre-release suffix)."
    }
    if ([int]$Matches[1] -gt 255 -or [int]$Matches[2] -gt 255 -or [int]$Matches[3] -gt 65535) {
        throw "$Source '$Value' is out of range: major and minor go up to 255, build up to 65535."
    }
}

# A name-based (version 5, SHA-1) UUID, RFC 4122 section 4.3.
function New-NameBasedGuid([Guid]$Namespace, [string]$Name) {
    $ns = $Namespace.ToByteArray()
    [Array]::Reverse($ns, 0, 4); [Array]::Reverse($ns, 4, 2); [Array]::Reverse($ns, 6, 2)
    $data = [byte[]]($ns + [Text.Encoding]::UTF8.GetBytes($Name))
    $sha1 = [Security.Cryptography.SHA1]::Create()
    try { $hash = $sha1.ComputeHash($data) } finally { $sha1.Dispose() }
    $bytes = [byte[]]$hash[0..15]
    $bytes[6] = ($bytes[6] -band 0x0F) -bor 0x50
    $bytes[8] = ($bytes[8] -band 0x3F) -bor 0x80
    [Array]::Reverse($bytes, 0, 4); [Array]::Reverse($bytes, 4, 2); [Array]::Reverse($bytes, 6, 2)
    New-Object Guid (, $bytes)
}

function ConvertTo-RtfText([string]$Text) {
    $sb = New-Object Text.StringBuilder
    foreach ($ch in $Text.Replace("`r`n", "`n").ToCharArray()) {
        $code = [int]$ch
        if ($ch -eq [char]'\') { [void]$sb.Append('\\') }
        elseif ($ch -eq [char]'{') { [void]$sb.Append('\{') }
        elseif ($ch -eq [char]'}') { [void]$sb.Append('\}') }
        elseif ($ch -eq [char]"`n") { [void]$sb.Append("\par`r`n") }
        elseif ($code -gt 127) {
            if ($code -gt 32767) { $code -= 65536 }
            [void]$sb.Append("\u$code?")
        } else { [void]$sb.Append($ch) }
    }
    $sb.ToString()
}

$started = Get-Date

# --- Version -------------------------------------------------------------------------------------
$cargoVersion = Get-WorkspaceVersion (Join-Path $RepoRoot 'Cargo.toml')
if ($Version) {
    Assert-MsiVersion $Version '-Version'
    $productVersion = $Version
    if ($Version -ne $cargoVersion) {
        Write-Host "Test build: package version $Version, binary version $cargoVersion (Cargo.toml)."
    }
} else {
    Assert-MsiVersion $cargoVersion 'The Cargo.toml workspace version'
    $productVersion = $cargoVersion
    if ($productVersion -eq '0.0.0') {
        Write-Warning 'Version 0.0.0 (the unreleased workspace version): fine for checking the package, useless for upgrades. Pass -Version for upgrade tests.'
    }
}

# --- WiX version: the one pinned in the tool manifest ----------------------------------------------
$manifest = Get-Content -Raw -LiteralPath (Join-Path $RepoRoot '.config\dotnet-tools.json') | ConvertFrom-Json
$wixVersion = $manifest.tools.wix.version
if (-not $wixVersion) { throw 'No wix entry in .config\dotnet-tools.json' }
$eulaId = 'wix' + $wixVersion.Split('.')[0]

# --- UpgradeCode (single source: the .wxs) and the ProductCode derived from it ----------------------
$wxsText = Get-Content -Raw -LiteralPath $WxsMain
if ($wxsText -notmatch 'UpgradeCode="([0-9A-Fa-f-]{36})"') { throw "No UpgradeCode in $WxsMain" }
$upgradeCode = [Guid]$Matches[1]
$productCode = (New-NameBasedGuid $upgradeCode "solidedge-mcp/x64/$productVersion").ToString().ToUpperInvariant()

# --- Binary --------------------------------------------------------------------------------------
$binDir = Join-Path $RepoRoot 'target\release'
$exe = Join-Path $binDir 'solidedge-mcp.exe'
Push-Location $RepoRoot
try {
    if (-not $SkipBuild) {
        Write-Host '== cargo build --release --locked -p solidedge-mcp'
        Invoke-Native 'cargo' @('build', '--release', '--locked', '-p', 'solidedge-mcp')
    }
    if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw "$exe not found; build it or drop -SkipBuild." }

    Write-Host "== dotnet tool restore (wix $wixVersion)"
    Invoke-Native 'dotnet' @('tool', 'restore')
} finally {
    Pop-Location
}

# --- Intermediate files ----------------------------------------------------------------------------
New-Item -ItemType Directory -Force -Path $OutDir, $ObjDir | Out-Null

$licenceText = "solidedge-mcp is licensed under either of the two licences below, at your option.`n`n" +
    "========== MIT licence (LICENSE-MIT) ==========`n`n" +
    (Get-Content -Raw -LiteralPath (Join-Path $RepoRoot 'LICENSE-MIT')).TrimEnd() +
    "`n`n========== Apache License, Version 2.0 (LICENSE-APACHE) ==========`n`n" +
    (Get-Content -Raw -LiteralPath (Join-Path $RepoRoot 'LICENSE-APACHE')).TrimEnd() + "`n"
$rtf = "{\rtf1\ansi\ansicpg1252\deff0\uc1{\fonttbl{\f0\fswiss\fcharset0 Tahoma;}}\viewkind4\pard\f0\fs16 " +
    (ConvertTo-RtfText $licenceText) + "}"
[IO.File]::WriteAllText((Join-Path $ObjDir 'License.rtf'), $rtf, (New-Object Text.ASCIIEncoding))

$readme = (Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'package-readme.txt')).Replace('@VERSION@', $productVersion)
$readme = $readme.Replace("`r`n", "`n").Replace("`n", "`r`n")
[IO.File]::WriteAllText((Join-Path $ObjDir 'README.txt'), $readme, (New-Object Text.UTF8Encoding $false))

# The UI extension, cached in the intermediate folder (.wix\extensions), never in the user profile.
Push-Location $ObjDir
try {
    Write-Host "== wix extension add WixToolset.UI.wixext/$wixVersion"
    Invoke-Native 'dotnet' @('tool', 'run', 'wix', 'extension', 'add', '-acceptEula', $eulaId, "WixToolset.UI.wixext/$wixVersion")

    # --- Build -----------------------------------------------------------------------------------
    $name = "solidedge-mcp-$productVersion-x64"
    $msi = Join-Path $OutDir "$name.msi"
    $pdb = Join-Path $ObjDir "$name.wixpdb"
    Remove-Item -LiteralPath $msi, "$msi.sha256", $pdb -ErrorAction SilentlyContinue

    Write-Host "== wix build $name.msi (ProductCode {$productCode})"
    Write-Host "   Building with WiX $wixVersion accepts its Open Source Maintenance Fee EULA ($eulaId): https://github.com/wixtoolset/wix/blob/main/OSMFEULA.txt"
    Invoke-Native 'dotnet' @(
        'tool', 'run', 'wix', 'build', '-nologo', '-wx',
        '-arch', 'x64',
        '-acceptEula', $eulaId,
        '-culture', 'en-US',
        '-ext', "WixToolset.UI.wixext/$wixVersion",
        '-d', "ProductVersion=$productVersion",
        '-d', "ProductCode=$productCode",
        '-d', "BinDir=$binDir",
        '-d', "ObjDir=$ObjDir",
        '-d', "RepoRoot=$RepoRoot",
        '-intermediateFolder', (Join-Path $ObjDir 'wix'),
        '-pdb', $pdb,
        '-o', $msi,
        $WxsMain, $WxsUi)

    # --- Validation ----------------------------------------------------------------------------
    if (-not $SkipValidation) {
        Write-Host '== wix msi validate (Windows Installer ICE validation, warnings are errors)'
        Invoke-Native 'dotnet' @('tool', 'run', 'wix', 'msi', 'validate', '-nologo', '-wx', '-acceptEula', $eulaId,
            '-intermediateFolder', (Join-Path $ObjDir 'validate'), '-pdb', $pdb, $msi)
        Write-Host '   ICE validation passed.'

        Write-Host '== custom actions (none may run code)'
        $db = Open-MsiDatabase $msi
        try {
            $actions = Get-MsiCustomActions $db
        } finally {
            Close-ComObject $db
        }
        foreach ($action in $actions) {
            Write-Host ("   {0,-40} type {1,5} (base {2})" -f $action.Action, $action.Type, $action.BaseType)
        }
        $codeActions = @($actions | Where-Object { $_.RunsCode })
        if ($codeActions.Count -gt 0) {
            throw "Custom actions that run code: $(($codeActions | ForEach-Object { $_.Action }) -join ', ')"
        }
        Write-Host "   $($actions.Count) custom action(s), none runs code."
    }
} finally {
    Pop-Location
}

# --- Checksum ----------------------------------------------------------------------------------------
$hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $msi).Hash.ToLowerInvariant()
[IO.File]::WriteAllText("$msi.sha256", "$hash  $name.msi`n", (New-Object Text.ASCIIEncoding))

$size = (Get-Item -LiteralPath $msi).Length
$elapsed = [int]((Get-Date) - $started).TotalSeconds
Write-Host ''
Write-Host "Package:  $msi"
Write-Host ("Size:     {0:N0} bytes ({1:N2} MiB)" -f $size, ($size / 1MB))
Write-Host "SHA-256:  $hash"
Write-Host "Version:  $productVersion   ProductCode: {$productCode}   UpgradeCode: {$($upgradeCode.ToString().ToUpperInvariant())}"
Write-Host "Took:     $elapsed s"
