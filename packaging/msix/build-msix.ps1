<#
  Builds the MSIX package for the Microsoft Store from release binaries.

    ./packaging/msix/build-msix.ps1 -Version 0.1.16 -BinDir target/release `
      -IdentityName "12345Publisher.AgentDeck" -Publisher "CN=..." -PublisherDisplayName "..." `
      -Out AgentDeck-0.1.16-store.msix

  Identity values come from Partner Center > (the MSIX app) > Product identity.
  The package is not signed: the Store signs it when it is published.
  With -LayoutOnly it only prepares the folder (for `Add-AppxPackage -Register` tests).
#>
param(
  [Parameter(Mandatory)] [string] $Version,
  [Parameter(Mandatory)] [string] $IdentityName,
  [Parameter(Mandatory)] [string] $Publisher,
  [Parameter(Mandatory)] [string] $PublisherDisplayName,
  # must be a name reserved for the app in Partner Center (the app itself is still "AgentDeck")
  [string] $DisplayName = "AgentDeck",
  [string] $BinDir = "target/release",
  [string] $Out = "AgentDeck-$Version-store.msix",
  [string] $Layout = "target/msix-layout",
  [switch] $LayoutOnly
)
$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path

# MSIX versions have four parts and the Store wants the last one to be 0
$v = ($Version.TrimStart("v") -split "[-+]")[0]
$parts = @($v -split "\.") + @("0", "0", "0", "0")
$msixVersion = ($parts[0..2] -join ".") + ".0"

if (Test-Path $Layout) { Remove-Item -Recurse -Force $Layout }
New-Item -ItemType Directory -Force "$Layout/Assets" | Out-Null
Copy-Item "$BinDir/agentdeck.exe", "$BinDir/agentdeck-app.exe" $Layout
Copy-Item "$here/Assets/*.png" "$Layout/Assets"
Copy-Item "$here/../../LICENSE" $Layout

$manifest = Get-Content -Raw "$here/AppxManifest.xml"
$manifest = $manifest.Replace("__IDENTITY_NAME__", $IdentityName).
  Replace("__PUBLISHER__", [System.Security.SecurityElement]::Escape($Publisher)).
  Replace("__PUBLISHER_DISPLAY_NAME__", [System.Security.SecurityElement]::Escape($PublisherDisplayName)).
  Replace("__DISPLAY_NAME__", [System.Security.SecurityElement]::Escape($DisplayName)).
  Replace("__VERSION__", $msixVersion)
Set-Content -Encoding utf8 "$Layout/AppxManifest.xml" $manifest
Write-Host "layout ready in $Layout (version $msixVersion)"
if ($LayoutOnly) { return }

# makeappx.exe ships with the Windows SDK (present on GitHub's Windows runners)
$makeappx = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\makeappx.exe" -ErrorAction SilentlyContinue |
  Sort-Object FullName -Descending | Select-Object -First 1
if (-not $makeappx) { throw "makeappx.exe not found: install the Windows 10/11 SDK" }
& $makeappx.FullName pack /d $Layout /p $Out /o
if ($LASTEXITCODE -ne 0) { throw "makeappx failed ($LASTEXITCODE)" }
Write-Host "built $Out"
