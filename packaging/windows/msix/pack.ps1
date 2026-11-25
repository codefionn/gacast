<#
.SYNOPSIS
Builds gacast's MSIX package for the Microsoft Store.

.DESCRIPTION
The package takes a gacast.exe built without the self-update feature, since the Store updates
it and its files are read-only:

  cargo build --release --locked -p gacast --no-default-features
  packaging\windows\msix\pack.ps1 -SourceDir target\release -Version 0.2.0 -IdentityName <name> -Publisher 'CN=...' -PublisherDisplayName 'Fionn Langhans'

-IdentityName, -Publisher and -PublisherDisplayName are the values Partner Center shows under
Product identity. The Store signs the package it publishes. To install the package locally
first, sign it with signtool and a certificate whose subject is -Publisher.

Needs the Windows SDK for makepri.exe and makeappx.exe.
#>
param(
    [Parameter(Mandatory = $true)] [string] $SourceDir,
    [Parameter(Mandatory = $true)] [string] $Version,
    [Parameter(Mandatory = $true)] [string] $IdentityName,
    [Parameter(Mandatory = $true)] [string] $Publisher,
    [Parameter(Mandatory = $true)] [string] $PublisherDisplayName,
    [string] $OutFile
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# MSIX versions are four numbers; the Store wants the last one 0, which the manifest adds.
if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "-Version must be major.minor.patch, not $Version" }
if (-not $OutFile) { $OutFile = Join-Path (Get-Location) "gacast-$Version-windows-x86_64.msix" }
$OutFile = [System.IO.Path]::GetFullPath($OutFile)

function Find-SdkTool([string] $Name) {
    $kits = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Windows Kits\10\bin'
    $tool = Get-ChildItem -Path $kits -Filter $Name -Recurse -ErrorAction SilentlyContinue |
        Where-Object { $_.Directory.Name -eq 'x64' } |
        Sort-Object FullName |
        Select-Object -Last 1
    if (-not $tool) { throw "no $Name under $kits; install the Windows SDK" }
    return $tool.FullName
}

function Invoke-Tool([string] $Tool, [string[]] $Arguments) {
    & $Tool @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$(Split-Path -Leaf $Tool) exited with $LASTEXITCODE" }
}

function ConvertTo-XmlText([string] $Text) {
    return [System.Security.SecurityElement]::Escape($Text)
}

$makepri = Find-SdkTool 'makepri.exe'
$makeappx = Find-SdkTool 'makeappx.exe'

$work = Join-Path ([System.IO.Path]::GetTempPath()) ('gacast-msix-' + [guid]::NewGuid())
$stage = Join-Path $work 'package'
New-Item -ItemType Directory -Path $stage | Out-Null
try {
    # The same files release.yml ships: gacast.exe and the DLLs a build script put next to it.
    $exe = Join-Path $SourceDir 'gacast.exe'
    if (-not (Test-Path -LiteralPath $exe)) { throw "no gacast.exe in $SourceDir" }
    Copy-Item -LiteralPath $exe -Destination $stage
    Get-ChildItem -LiteralPath $SourceDir -Filter '*.dll' | Copy-Item -Destination $stage
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'Assets') -Destination $stage -Recurse

    $manifest = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'AppxManifest.xml') -Raw
    $manifest = $manifest.Replace('@IDENTITY_NAME@', (ConvertTo-XmlText $IdentityName))
    $manifest = $manifest.Replace('@PUBLISHER_DISPLAY_NAME@', (ConvertTo-XmlText $PublisherDisplayName))
    $manifest = $manifest.Replace('@PUBLISHER@', (ConvertTo-XmlText $Publisher))
    $manifest = $manifest.Replace('@VERSION@', $Version)
    $manifestPath = Join-Path $stage 'AppxManifest.xml'
    [System.IO.File]::WriteAllText($manifestPath, $manifest, (New-Object System.Text.UTF8Encoding $false))

    # resources.pri lets Windows pick the asset for each scale and size, such as
    # Square44x44Logo.scale-200.png for Assets\Square44x44Logo.png.
    $config = Join-Path $work 'priconfig.xml'
    Invoke-Tool $makepri @('createconfig', '/cf', $config, '/dq', 'en-US', '/o')
    Invoke-Tool $makepri @('new', '/pr', $stage, '/cf', $config, '/mn', $manifestPath, '/of', (Join-Path $stage 'resources.pri'), '/o')
    Invoke-Tool $makeappx @('pack', '/d', $stage, '/p', $OutFile, '/o')
    Write-Output "Built $OutFile"
} finally {
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
