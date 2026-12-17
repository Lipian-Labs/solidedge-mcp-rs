# SPDX-License-Identifier: MIT OR Apache-2.0
<#
.SYNOPSIS
Shows how a built package resolves in both scopes without installing it.

.DESCRIPTION
Prints the rows that decide where things go (summary information, scope properties, directories,
components and their conditions, environment, registry, upgrade, launch conditions, custom
actions), then simulates both scopes: it copies the package into a temporary folder, sets the
scope properties in the copy, opens it as an installer session with the user interface off and
the machine state ignored, runs only the costing actions (CostInitialize, FileCost,
CostFinalize: they compute folders and component states and change nothing on the computer) and
reports the install folder, which PATH component is enabled and whether it targets the user or
the system environment.

This is how the per-machine scope is checked on a machine where it may not be installed. It is a
simulation inside this process, not an installation: nothing is written, no elevation is asked
for, and the temporary copies are deleted.

.PARAMETER Package
The .msi to inspect.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$Package
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'msi-tools.ps1')

$Package = (Resolve-Path -LiteralPath $Package).Path

function Show-Rows([string]$Title, $Rows) {
    Write-Host ''
    Write-Host "== $Title"
    if ($Rows.Count -eq 0) { Write-Host '   (no rows)'; return }
    $Rows | Format-Table -AutoSize -Wrap | Out-String -Width 220 | ForEach-Object { $_.TrimEnd() } | Write-Host
}

$db = Open-MsiDatabase $Package
try {
    $summary = Get-MsiSummary $db
    Write-Host "Package: $([IO.Path]::GetFileName($Package))"
    Write-Host "Template (platform;language): $($summary.Template)"
    Write-Host "Minimum Windows Installer:    $($summary.PageCount) (500 = 5.0, needed for MSIINSTALLPERUSER)"
    $wordCount = [int]$summary.WordCount
    $noElevation = ($wordCount -band 8) -ne 0
    Write-Host "Word Count:                   $wordCount (bit 3, 'elevated privileges are not required', is $(if ($noElevation) { 'SET' } else { 'clear' }))"
    Write-Host "Package code:                 $($summary.PackageCode)"

    $propNames = @('ProductCode', 'ProductVersion', 'UpgradeCode', 'ALLUSERS', 'MSIINSTALLPERUSER', 'ADD_TO_PATH',
        'ARPHELPLINK', 'ARPURLINFOABOUT', 'ARPURLUPDATEINFO', 'Manufacturer', 'SecureCustomProperties')
    $props = foreach ($name in $propNames) { [pscustomobject]@{ Property = $name; Value = Get-MsiProperty $db $name } }
    Show-Rows 'Property (scope, upgrade and Add/Remove Programs)' @($props)

    Show-Rows 'Directory' (Get-MsiRows $db 'SELECT `Directory`, `Directory_Parent`, `DefaultDir` FROM `Directory`' @('Directory', 'Parent', 'DefaultDir'))

    $components = Get-MsiRows $db 'SELECT `Component`, `Directory_`, `Attributes`, `Condition`, `KeyPath` FROM `Component`' @('Component', 'Directory', 'Attributes', 'Condition', 'KeyPath')
    foreach ($c in $components) {
        $c | Add-Member -NotePropertyName Is64Bit -NotePropertyValue ((([int]$c.Attributes) -band 256) -ne 0)
    }
    Show-Rows 'Component (Attributes 256 = 64-bit; an empty KeyPath means the directory)' $components

    $envRows = @()
    if (Test-MsiTable $db 'Environment') {
        $envRows = Get-MsiRows $db 'SELECT `Environment`, `Name`, `Value`, `Component_` FROM `Environment`' @('Environment', 'Name', 'Value', 'Component')
        foreach ($e in $envRows) {
            $prefix = ($e.Name -replace '[^=+\-!*].*$', '')
            $target = if ($prefix.Contains('*')) { 'SYSTEM environment (HKLM)' } else { 'USER environment (HKCU)' }
            $removal = if ($prefix.Contains('-')) { 'removed on uninstall' } else { 'kept on uninstall' }
            $where = if ($e.Value.StartsWith('[~]')) { 'appends' } elseif ($e.Value.EndsWith('[~]')) { 'prepends' } else { 'replaces' }
            $e | Add-Member -NotePropertyName Meaning -NotePropertyValue "$target, $removal; [~] is the existing value, so this $where"
        }
    }
    Show-Rows "Environment (Name prefix: '=' set, '-' remove on uninstall, '*' system variable)" $envRows

    $regRows = @()
    if (Test-MsiTable $db 'Registry') {
        $regRows = Get-MsiRows $db 'SELECT `Registry`, `Root`, `Key`, `Name`, `Value`, `Component_` FROM `Registry`' @('Registry', 'Root', 'Key', 'Name', 'Value', 'Component')
    }
    Show-Rows 'Registry (Root -1 = HKCU per user, HKLM per machine)' $regRows
    if ($regRows.Count -eq 0) {
        Write-Host '   The package writes no registry value of its own. Windows Installer registers the product (for the user or for the machine) and writes the Add/Remove Programs entry itself.'
    }

    Show-Rows 'Upgrade' (Get-MsiRows $db 'SELECT `UpgradeCode`, `VersionMin`, `VersionMax`, `Attributes`, `ActionProperty` FROM `Upgrade`' @('UpgradeCode', 'VersionMin', 'VersionMax', 'Attributes', 'ActionProperty'))

    $launch = @()
    if (Test-MsiTable $db 'LaunchCondition') {
        $launch = Get-MsiRows $db 'SELECT `Condition`, `Description` FROM `LaunchCondition`' @('Condition', 'Description')
    }
    Show-Rows 'LaunchCondition' $launch

    Show-Rows 'CustomAction (base types 19, 35 and 51 run no code)' (Get-MsiCustomActions $db)

    $features = Get-MsiRows $db 'SELECT `Feature`, `Feature_Parent`, `Level`, `Attributes` FROM `Feature`' @('Feature', 'Parent', 'Level', 'Attributes')
    Show-Rows 'Feature' $features
    if (Test-MsiTable $db 'Condition') {
        Show-Rows 'Condition (feature levels)' (Get-MsiRows $db 'SELECT `Feature_`, `Level`, `Condition` FROM `Condition`' @('Feature', 'Level', 'Condition'))
    }
} finally {
    Close-ComObject $db
}

# --- Simulated costing per scope ---------------------------------------------------------------------
# msiOpenPackageFlagsIgnoreMachineState = 1: the session does not look at what is installed.
# Installer.UILevel 2 = msiUILevelNone: nothing can show, so nothing can prompt.
$scenarios = @(
    [pscustomobject]@{ Name = 'Per user (default: ALLUSERS=2, MSIINSTALLPERUSER=1)'; AllUsers = '2'; PerUser = '1' },
    [pscustomobject]@{ Name = 'Per machine (ALLUSERS=2, MSIINSTALLPERUSER="")'; AllUsers = '2'; PerUser = $null },
    [pscustomobject]@{ Name = 'Per machine (ALLUSERS=1)'; AllUsers = '1'; PerUser = $null }
)

$work = Join-Path ([IO.Path]::GetTempPath()) ("se-mcp-inspect-" + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
try {
    $i = 0
    foreach ($s in $scenarios) {
        $i++
        $copy = Join-Path $work "scenario$i.msi"
        Copy-Item -LiteralPath $Package -Destination $copy
        $cdb = Open-MsiDatabase $copy 1
        try {
            foreach ($q in @(
                    "DELETE FROM ``Property`` WHERE ``Property`` = 'ALLUSERS'",
                    "DELETE FROM ``Property`` WHERE ``Property`` = 'MSIINSTALLPERUSER'",
                    "INSERT INTO ``Property`` (``Property``, ``Value``) VALUES ('ALLUSERS', '$($s.AllUsers)')")) {
                $v = Invoke-ComMethod $cdb 'OpenView' @($q); [void](Invoke-ComMethod $v 'Execute'); [void](Invoke-ComMethod $v 'Close'); Close-ComObject $v
            }
            if ($null -ne $s.PerUser) {
                $v = Invoke-ComMethod $cdb 'OpenView' @("INSERT INTO ``Property`` (``Property``, ``Value``) VALUES ('MSIINSTALLPERUSER', '$($s.PerUser)')")
                [void](Invoke-ComMethod $v 'Execute'); [void](Invoke-ComMethod $v 'Close'); Close-ComObject $v
            }
            [void](Invoke-ComMethod $cdb 'Commit')
        } finally {
            Close-ComObject $cdb
        }

        $installer = Get-MsiInstaller
        Set-ComProperty $installer 'UILevel' @(2)
        # Called directly: OpenPackage takes a VARIANT (path or database) that InvokeMember mismatches.
        $session = $installer.OpenPackage($copy, 1)
        try {
            foreach ($action in @('CostInitialize', 'FileCost', 'CostFinalize')) {
                $r = Invoke-ComMethod $session 'DoAction' @($action)
                if ($r -ne 1) { throw "$action returned $r" }
            }
            $prop = { param($n) Get-ComProperty $session 'Property' @($n) }
            $cond = { param($c) [int](Invoke-ComMethod $session 'EvaluateCondition' @($c)) -eq 1 }
            $pathUser = & $cond 'NOT ALLUSERS'
            $pathSystem = & $cond 'ALLUSERS = 1'
            Write-Host ''
            Write-Host "== Simulated: $($s.Name)"
            Write-Host "   ALLUSERS after costing:   '$(& $prop 'ALLUSERS')'"
            Write-Host "   ProgramFiles64Folder:     $(& $prop 'ProgramFiles64Folder')"
            Write-Host "   INSTALLFOLDER:            $(& $prop 'INSTALLFOLDER')"
            Write-Host "   PathUser   (NOT ALLUSERS, user PATH):    $(if ($pathUser) { 'ENABLED' } else { 'disabled' })"
            Write-Host "   PathSystem (ALLUSERS = 1, system PATH):  $(if ($pathSystem) { 'ENABLED' } else { 'disabled' })"
            Write-Host "   Product registered:       $(if ((& $prop 'ALLUSERS') -eq '1') { 'per machine (every user)' } else { 'per user (this user only)' })"
            Write-Host "   Privileged:               '$(& $prop 'Privileged')'   (this process is $(if (([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { 'elevated' } else { 'not elevated' }))"
        } finally {
            Close-ComObject $session
            Close-ComObject $installer
        }
    }
} finally {
    [GC]::Collect(); [GC]::WaitForPendingFinalizers()
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
