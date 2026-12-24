param(
  [Parameter(Mandatory = $true)][string]$Version,
  [Parameter(Mandatory = $true)][string]$Channel,
  [Parameter(Mandatory = $true)][ValidateSet("x64", "arm64")][string]$Arch,
  [Parameter(Mandatory = $true)][string]$Binary,
  [Parameter(Mandatory = $true)][string]$OutDir
)
$ErrorActionPreference = "Stop"
$root = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
$name = "orbweave-$Version-windows-$Arch"
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$out = (Resolve-Path $OutDir).Path
$work = Join-Path ([System.IO.Path]::GetTempPath()) ([System.Guid]::NewGuid().ToString())
$dir = Join-Path $work $name
New-Item -ItemType Directory -Force -Path $dir | Out-Null
try {
  Copy-Item $Binary (Join-Path $dir "orbweave.exe")
  Copy-Item (Join-Path $root "LICENSE") (Join-Path $dir "LICENSE.txt")
  Copy-Item (Join-Path $root "README.md") (Join-Path $dir "README.md")
  $zip = Join-Path $out "$name.zip"
  if (Test-Path $zip) { Remove-Item $zip }
  Compress-Archive -Path $dir -DestinationPath $zip
  Copy-Item $Binary (Join-Path $out "$name.exe")

  $receipt = Join-Path $work "install.json"
  $json = '{"schema":1,"source":"direct","layout":"msi","channel":"' + $Channel + '"}'
  [System.IO.File]::WriteAllText($receipt, $json + "`n", (New-Object System.Text.UTF8Encoding($false)))
  $msiVersion = ($Version -split "-")[0]
  $productCode = (& node (Join-Path $root "packaging\scripts\render.mjs") product-code $Version $Arch).Trim()
  if ($LASTEXITCODE -ne 0) { throw "product code failed" }
  $msi = Join-Path $out "$name.msi"
  & wix build -arch $Arch -o $msi `
    -d "Version=$msiVersion" `
    -d "FullVersion=$Version" `
    -d "ProductCode=$productCode" `
    -d "ExeFile=$Binary" `
    -d "ReceiptFile=$receipt" `
    -d "LicenseFile=$(Join-Path $root 'LICENSE')" `
    -d "IconFile=$(Join-Path $root 'packaging\windows\orbweave.ico')" `
    (Join-Path $root "packaging\windows\orbweave.wxs")
  if ($LASTEXITCODE -ne 0) { throw "wix build failed with $LASTEXITCODE" }
  Remove-Item -Force (Join-Path $out "$name.wixpdb") -ErrorAction SilentlyContinue
}
finally {
  Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
