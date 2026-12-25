[CmdletBinding()]
param(
  [string]$Version = $env:ORBWEAVE_VERSION,
  [string]$InstallDir = $env:ORBWEAVE_INSTALL_DIR,
  [switch]$NoModifyPath = ($env:ORBWEAVE_NO_MODIFY_PATH -eq "1")
)

function Install-Orbweave {
  param([string]$Version, [string]$InstallDir, [bool]$NoModifyPath)

  $ErrorActionPreference = "Stop"
  $ProgressPreference = "SilentlyContinue"
  $releases = if ($env:ORBWEAVE_RELEASES_URL) { $env:ORBWEAVE_RELEASES_URL.TrimEnd("/") } else { "https://github.com/pulkitxm/orbweave/releases" }
  if ($releases -notmatch "^https?://") {
    throw "ORBWEAVE_RELEASES_URL must be an http or https URL"
  }
  if ($releases -match "^https://") {
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
  }

  if ($PSVersionTable.PSVersion.Major -lt 5) {
    throw "orbweave needs PowerShell 5 or newer"
  }
  $onWindows = [System.Environment]::OSVersion.Platform -eq [System.PlatformID]::Win32NT
  if (-not $onWindows) {
    throw "install.ps1 is for Windows; on macOS and Linux run: curl -LsSf https://orbweave.pulkit.page/install.sh | sh"
  }

  $machine = $null
  try { $machine = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString() } catch {}
  if (-not $machine) {
    $machine = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
  }
  switch ($machine) {
    { $_ -in @("X64", "AMD64") } { $arch = "x64" }
    "ARM64" { $arch = "arm64" }
    default { throw "Windows on $machine is not supported; orbweave ships x64 and arm64 builds" }
  }

  if ($Version) {
    $tag = "v" + $Version.TrimStart("v")
  } else {
    $request = [System.Net.WebRequest]::Create("$releases/latest")
    $request.Method = "HEAD"
    $request.AllowAutoRedirect = $true
    try {
      $response = $request.GetResponse()
      $final = $response.ResponseUri.AbsoluteUri
      $response.Close()
    } catch {
      throw "could not find the latest release at $releases; orbweave may not be released yet"
    }
    if ($final -notmatch "/tag/(v[^/]+)$") {
      throw "could not find the latest release at $releases; orbweave may not be released yet"
    }
    $tag = $Matches[1]
  }
  $Version = $tag.Substring(1)
  if ($Version -notmatch "^[0-9A-Za-z.-]+$") {
    throw "version $Version is not valid"
  }
  $channel = "stable"
  if ($Version -match "-beta") { $channel = "beta" }
  if ($Version -match "-nightly") { $channel = "nightly" }

  if (-not $InstallDir) {
    $InstallDir = Join-Path $env:LOCALAPPDATA "Programs\Orbweave"
  }
  $receiptPath = Join-Path $InstallDir "install.json"
  if (Test-Path $receiptPath) {
    $existing = Get-Content -Raw $receiptPath | ConvertFrom-Json
    if ($existing.layout -eq "msi") {
      throw "orbweave in $InstallDir was installed with the MSI installer; update it with 'orbweave update' or 'winget upgrade Pulkitxm.Orbweave'"
    }
  }

  $asset = "orbweave-$Version-windows-$arch.exe"
  $temp = Join-Path ([System.IO.Path]::GetTempPath()) ("orbweave-" + [System.Guid]::NewGuid().ToString("N"))
  New-Item -ItemType Directory -Force -Path $temp | Out-Null
  try {
    Write-Host "Downloading orbweave $Version for windows-$arch"
    $sumsPath = Join-Path $temp "SHA256SUMS"
    $assetPath = Join-Path $temp $asset
    try {
      Invoke-WebRequest -UseBasicParsing -Uri "$releases/download/$tag/SHA256SUMS" -OutFile $sumsPath
    } catch {
      throw "could not download SHA256SUMS for $tag; check that the version exists"
    }
    try {
      Invoke-WebRequest -UseBasicParsing -Uri "$releases/download/$tag/$asset" -OutFile $assetPath
    } catch {
      throw "could not download $asset"
    }
    $expected = $null
    foreach ($line in Get-Content $sumsPath) {
      if ($line -match "^([0-9a-f]{64}) [ *](.+)$" -and $Matches[2] -eq $asset) {
        $expected = $Matches[1]
        break
      }
    }
    if (-not $expected) {
      throw "SHA256SUMS has no entry for $asset"
    }
    $stream = [System.IO.File]::OpenRead($assetPath)
    try {
      $sha = [System.Security.Cryptography.SHA256]::Create()
      $actual = -join ($sha.ComputeHash($stream) | ForEach-Object { $_.ToString("x2") })
    } finally {
      $stream.Dispose()
    }
    if ($actual -ne $expected) {
      throw "checksum mismatch for ${asset}: expected $expected, got $actual"
    }
    Write-Host "Verified SHA-256 $actual"

    New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
    $exe = Join-Path $InstallDir "orbweave.exe"
    $old = Join-Path $InstallDir "orbweave.old.exe"
    if (Test-Path $old) {
      Remove-Item -Force $old -ErrorAction SilentlyContinue
    }
    if (Test-Path $exe) {
      Move-Item -Force $exe $old
    }
    Move-Item -Force $assetPath $exe
    if (Test-Path $old) {
      Remove-Item -Force $old -ErrorAction SilentlyContinue
    }
    $receipt = '{"schema":1,"source":"direct","layout":"exe","channel":"' + $channel + '"}'
    [System.IO.File]::WriteAllText($receiptPath, $receipt + "`n", (New-Object System.Text.UTF8Encoding($false)))
    Write-Host "Installed orbweave to $exe"

    $programs = [Environment]::GetFolderPath("Programs")
    if ($programs -and -not $env:ORBWEAVE_NO_SHORTCUT) {
      $shell = New-Object -ComObject WScript.Shell
      $link = $shell.CreateShortcut((Join-Path $programs "Orbweave.lnk"))
      $link.TargetPath = $exe
      $link.WorkingDirectory = $InstallDir
      $link.Description = "Agent-first browser with Spaces"
      $link.Save()
    }

    $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $entries = @()
    if ($userPath) { $entries = $userPath.Split(";") | Where-Object { $_ } }
    $onPath = $entries | Where-Object { $_.TrimEnd("\") -ieq $InstallDir.TrimEnd("\") }
    if (-not $onPath) {
      if ($NoModifyPath) {
        Write-Host "Add $InstallDir to your PATH to run orbweave from any terminal."
      } else {
        [Environment]::SetEnvironmentVariable("Path", (($entries + $InstallDir) -join ";"), "User")
        Write-Host "Added $InstallDir to your user PATH. Open a new terminal to use it."
      }
    }
    if (($env:Path.Split(";") | Where-Object { $_.TrimEnd("\") -ieq $InstallDir.TrimEnd("\") }).Count -eq 0) {
      $env:Path = "$env:Path;$InstallDir"
    }

    $webview = @(
      "HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
      "HKLM:\SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
      "HKCU:\Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
    ) | Where-Object { Test-Path $_ }
    if (-not $webview) {
      Write-Host ""
      Write-Host "orbweave needs the Microsoft Edge WebView2 runtime, which ships with Windows 11."
      Write-Host "Install it from https://go.microsoft.com/fwlink/p/?LinkId=2124703"
    }

    Write-Host ""
    Write-Host "Next steps:"
    Write-Host "  orbweave --version"
    Write-Host "  orbweave                  open the browser"
    Write-Host "  orbweave skills install   connect your coding agents"
    Write-Host "Docs: https://orbweave.pulkit.page/docs/quickstart/"
  } finally {
    Remove-Item -Recurse -Force $temp -ErrorAction SilentlyContinue
  }
}

Install-Orbweave -Version $Version -InstallDir $InstallDir -NoModifyPath $NoModifyPath.IsPresent
