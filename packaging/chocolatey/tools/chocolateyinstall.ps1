$ErrorActionPreference = 'Stop'
$toolsDir = Split-Path -Parent $MyInvocation.MyCommand.Definition
$osArch = $null
try { $osArch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString() } catch {}
$arm64 = $osArch -eq 'Arm64' -or $env:PROCESSOR_ARCHITECTURE -eq 'ARM64' -or $env:PROCESSOR_ARCHITEW6432 -eq 'ARM64'
$arch = if ($arm64) { 'arm64' } else { 'x64' }
$checksums = @{
  x64   = '@SHA_WINDOWS_X64_ZIP@'
  arm64 = '@SHA_WINDOWS_ARM64_ZIP@'
}
$name = "orbweave-@VERSION@-windows-$arch"
$packageArgs = @{
  packageName    = $env:ChocolateyPackageName
  unzipLocation  = $toolsDir
  url64bit       = "https://github.com/pulkitxm/orbweave/releases/download/v@VERSION@/$name.zip"
  checksum64     = $checksums[$arch]
  checksumType64 = 'sha256'
}
Install-ChocolateyZipPackage @packageArgs
$exe = Join-Path $toolsDir "$name\orbweave.exe"
$shortcut = Join-Path ([Environment]::GetFolderPath('CommonPrograms')) 'Orbweave.lnk'
Install-ChocolateyShortcut -ShortcutFilePath $shortcut -TargetPath $exe -WorkingDirectory (Split-Path $exe)
