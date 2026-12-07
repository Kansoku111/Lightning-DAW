# Builds the release EXE and puts it where the taskbar pin points.
# The pinned path never changes, so every run updates what the pin opens.
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

$dest = Join-Path $env:LOCALAPPDATA 'Programs\Lightning DAW'
$exe = Join-Path $dest 'lightning_daw.exe'

cargo build --release
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$running = Get-Process lightning_daw -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -eq $exe }
if ($running) {
    Write-Host 'Lightning DAW is running. Close it and run install.ps1 again.'
    exit 2
}

New-Item -ItemType Directory -Force $dest | Out-Null
Copy-Item 'target\release\lightning_daw.exe' $exe -Force

# Start menu entry (pin it from here or from the running window)
$lnk = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Lightning DAW.lnk'
$sh = New-Object -ComObject WScript.Shell
$s = $sh.CreateShortcut($lnk)
$s.TargetPath = $exe
$s.WorkingDirectory = $dest
$s.Save()

Write-Host "Installed: $exe ($((Get-Item $exe).LastWriteTime))"
