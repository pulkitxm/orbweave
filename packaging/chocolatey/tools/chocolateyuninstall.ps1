$ErrorActionPreference = 'Stop'
$toolsDir = Split-Path -Parent $MyInvocation.MyCommand.Definition
$exe = Get-ChildItem -Path $toolsDir -Filter 'orbweave.exe' -Recurse | Select-Object -First 1
if ($exe) {
  & $exe.FullName default browser remove | Out-Null
}
$shortcut = Join-Path ([Environment]::GetFolderPath('CommonPrograms')) 'Orbweave.lnk'
if (Test-Path $shortcut) {
  Remove-Item $shortcut -Force
}
