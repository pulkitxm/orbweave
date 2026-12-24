$ErrorActionPreference = 'Stop'
$shortcut = Join-Path ([Environment]::GetFolderPath('CommonPrograms')) 'Orbweave.lnk'
if (Test-Path $shortcut) {
  Remove-Item $shortcut -Force
}
