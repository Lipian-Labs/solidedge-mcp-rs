# SPDX-License-Identifier: MIT OR Apache-2.0
# Shared helpers for build.ps1, inspect-package.ps1 and test-install.ps1: read an .msi through the
# Windows Installer automation object (WindowsInstaller.Installer), which ships with Windows.
# Dot-source it: `. "$PSScriptRoot\msi-tools.ps1"`. Nothing here installs or changes anything.

Set-StrictMode -Version Latest

function Get-MsiInstaller {
    New-Object -ComObject WindowsInstaller.Installer
}

# Late-bound COM calls through InvokeMember work the same in Windows PowerShell 5.1 and PowerShell 7,
# including the parameterized properties (StringData, Property, ProductInfo) that the dot syntax
# handles differently between the two.
# The leading comma returns a collection object (a StringList, for example) as one object instead
# of letting PowerShell unroll it into its items.
function Invoke-ComMethod($Object, [string]$Name, [object[]]$Arguments = @()) {
    , $Object.GetType().InvokeMember($Name, [Reflection.BindingFlags]::InvokeMethod, $null, $Object, $Arguments)
}

function Get-ComProperty($Object, [string]$Name, [object[]]$Arguments = @()) {
    , $Object.GetType().InvokeMember($Name, [Reflection.BindingFlags]::GetProperty, $null, $Object, $Arguments)
}

function Set-ComProperty($Object, [string]$Name, [object[]]$Arguments) {
    [void]$Object.GetType().InvokeMember($Name, [Reflection.BindingFlags]::SetProperty, $null, $Object, $Arguments)
}

function Close-ComObject($Object) {
    if ($null -ne $Object) {
        [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($Object)
    }
}

# Opens a package. Mode 0 is read-only, 1 is transacted (changes need Commit).
function Open-MsiDatabase([string]$Path, [int]$Mode = 0) {
    $installer = Get-MsiInstaller
    Invoke-ComMethod $installer 'OpenDatabase' @($Path, $Mode)
}

# Runs a SELECT and returns one PSCustomObject per row, with the given column names.
function Get-MsiRows($Database, [string]$Query, [string[]]$Columns) {
    $rows = @()
    $view = $null
    try {
        $view = Invoke-ComMethod $Database 'OpenView' @($Query)
        [void](Invoke-ComMethod $view 'Execute')
        while ($true) {
            $record = Invoke-ComMethod $view 'Fetch'
            if ($null -eq $record) { break }
            $row = [ordered]@{}
            for ($i = 0; $i -lt $Columns.Count; $i++) {
                $row[$Columns[$i]] = Get-ComProperty $record 'StringData' @($i + 1)
            }
            $rows += [pscustomobject]$row
            Close-ComObject $record
        }
    } finally {
        if ($null -ne $view) {
            [void](Invoke-ComMethod $view 'Close')
            Close-ComObject $view
        }
    }
    , $rows
}

# True when the database has the table (a table with no rows is not stored at all).
function Test-MsiTable($Database, [string]$Table) {
    $rows = Get-MsiRows $Database "SELECT ``Name`` FROM ``_Tables`` WHERE ``Name`` = '$Table'" @('Name')
    $rows.Count -gt 0
}

function Get-MsiProperty($Database, [string]$Name) {
    $rows = Get-MsiRows $Database "SELECT ``Value`` FROM ``Property`` WHERE ``Property`` = '$Name'" @('Value')
    if ($rows.Count -eq 0) { return $null }
    $rows[0].Value
}

# Summary information stream: 7 Template (platform;language), 9 Revision (package code),
# 14 Page Count (minimum installer version), 15 Word Count (bit 3 = no elevation needed).
function Get-MsiSummary($Database) {
    $info = Get-ComProperty $Database 'SummaryInformation' @(0)
    try {
        [pscustomobject]@{
            Template     = Get-ComProperty $info 'Property' @(7)
            PackageCode  = Get-ComProperty $info 'Property' @(9)
            PageCount    = Get-ComProperty $info 'Property' @(14)
            WordCount    = Get-ComProperty $info 'Property' @(15)
            Subject      = Get-ComProperty $info 'Property' @(3)
        }
    } finally {
        Close-ComObject $info
    }
}

# Custom action base types (the low six bits of CustomAction.Type) that run no code: 19 shows an
# error and ends the installation, 35 sets a directory, 51 sets a property. Every other base type
# runs a DLL, an EXE or a script.
$script:MsiCodeFreeCustomActionTypes = @(19, 35, 51)

function Get-MsiCustomActions($Database) {
    if (-not (Test-MsiTable $Database 'CustomAction')) { return , @() }
    $rows = Get-MsiRows $Database 'SELECT `Action`, `Type`, `Source`, `Target` FROM `CustomAction`' @('Action', 'Type', 'Source', 'Target')
    foreach ($row in $rows) {
        $base = ([int]$row.Type) -band 0x3F
        $row | Add-Member -NotePropertyName BaseType -NotePropertyValue $base
        $row | Add-Member -NotePropertyName RunsCode -NotePropertyValue (-not ($script:MsiCodeFreeCustomActionTypes -contains $base))
    }
    , $rows
}
