[CmdletBinding()]
param(
    [string]$OutDir = '',

    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $repoRoot 'dist'
}

$stageDir = Join-Path $OutDir 'mechrevo-ctl-windows-x64'
$zipPath = Join-Path $OutDir 'mechrevo-ctl-windows-x64.zip'
$releaseDir = Join-Path $repoRoot 'target\release'
$driverSrc = Join-Path $repoRoot 'drivers\windows\UWACPIDriver'
$iccSrc = Join-Path $repoRoot 'drivers\windows\ICCProfile'
$iconSrc = Join-Path $repoRoot 'gui\controlcenter_MR.ico'
$installScript = Join-Path $PSScriptRoot 'install.ps1'

if (-not $SkipBuild) {
    $runningGui = Get-Process -Name 'mechrevo-gui' -ErrorAction SilentlyContinue
    if ($runningGui) {
        $lockedByRelease = $false
        foreach ($p in $runningGui) {
            if ($p.Path -and ($p.Path -eq (Join-Path $releaseDir 'mechrevo-gui.exe'))) {
                $lockedByRelease = $true
            }
        }
        if ($lockedByRelease) {
            throw 'target\release\mechrevo-gui.exe is currently running and locking the output binary. Quit it first.'
        }
    }

    Write-Host '[*] Building Release binaries (cargo build --locked --release --bins)...'
    Push-Location $repoRoot
    try {
        $global:LASTEXITCODE = $null
        & cargo build --locked --release --bins
        if ($LASTEXITCODE -ne 0) {
            throw "Release build failed (exit=$LASTEXITCODE)"
        }
    } finally {
        Pop-Location
    }
}

$binaries = @('mechrevo-ctl.exe', 'mechrevo-ctld.exe', 'mechrevo-gui.exe')
foreach ($bin in $binaries) {
    $src = Join-Path $releaseDir $bin
    if (-not (Test-Path -LiteralPath $src)) {
        throw "Missing Release binary: $src"
    }
}

if ((Split-Path -Leaf $stageDir) -ne 'mechrevo-ctl-windows-x64') {
    throw "Unexpected stage directory: $stageDir"
}
if (Test-Path -LiteralPath $stageDir) {
    Remove-Item -LiteralPath $stageDir -Recurse -Force
}
if (Test-Path -LiteralPath $zipPath) {
    Remove-Item -LiteralPath $zipPath -Force
}

New-Item -ItemType Directory -Path $stageDir -Force | Out-Null
New-Item -ItemType Directory -Path (Join-Path $stageDir 'driver') -Force | Out-Null
New-Item -ItemType Directory -Path (Join-Path $stageDir 'gui') -Force | Out-Null

foreach ($bin in $binaries) {
    Copy-Item -LiteralPath (Join-Path $releaseDir $bin) -Destination (Join-Path $stageDir $bin) -Force
}
Copy-Item -Path (Join-Path $driverSrc 'UWACPIDriver.*') -Destination (Join-Path $stageDir 'driver') -Force
if (Test-Path -LiteralPath $iccSrc) {
    $iccFiles = Get-ChildItem -LiteralPath $iccSrc -File -ErrorAction SilentlyContinue | Where-Object {
        ($_.Extension -in '.icm', '.icc') -and ($_.Length -gt 0)
    }
    if ($iccFiles) {
        $stageIcc = Join-Path $stageDir 'icc'
        New-Item -ItemType Directory -Path $stageIcc -Force | Out-Null
        foreach ($f in $iccFiles) {
            Copy-Item -LiteralPath $f.FullName -Destination (Join-Path $stageIcc $f.Name) -Force
        }
    }
}
if (Test-Path -LiteralPath $iconSrc) {
    Copy-Item -LiteralPath $iconSrc -Destination (Join-Path (Join-Path $stageDir 'gui') 'controlcenter_MR.ico') -Force
}

$stagedInstall = Join-Path $stageDir 'install.ps1'
Copy-Item -LiteralPath $installScript -Destination $stagedInstall -Force

if (Get-Command powershell.exe -ErrorAction SilentlyContinue) {
    $global:LASTEXITCODE = $null
    $escapedPath = $stagedInstall.Replace("'", "''")
    $parseCmd = "`$errs = `$null; [void][System.Management.Automation.Language.Parser]::ParseFile('$escapedPath', [ref]`$null, [ref]`$errs); if (`$errs.Count -gt 0) { `$errs | ForEach-Object { [Console]::Error.WriteLine(`$_.Message) }; exit 1 }"
    & powershell.exe -NoProfile -Command $parseCmd
    if ($LASTEXITCODE -ne 0) {
        throw "Windows PowerShell 5.1 syntax check failed: $stagedInstall"
    }
}

# Pure-ASCII batch wrappers invoke PowerShell 7 (preferred) or 5.1 with UAC elevation.
$installCmd = @'
@echo off
cd /d "%~dp0"
net session >nul 2>&1
if %errorlevel% neq 0 (
    powershell -NoProfile -ExecutionPolicy Bypass -Command "Start-Process -FilePath '%~f0' -Verb RunAs"
    exit /b
)
where pwsh >nul 2>&1
if %errorlevel% equ 0 (
    pwsh -NoProfile -ExecutionPolicy Bypass -File "%~dp0install.ps1" -Action Install
) else (
    powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0install.ps1" -Action Install
)
pause
'@
[System.IO.File]::WriteAllText((Join-Path $stageDir 'install.cmd'), $installCmd, [System.Text.UTF8Encoding]::new($false))

$uninstallLines = @(
    '@echo off'
    'cd /d "%TEMP%"'
    'net session >nul 2>&1'
    'if %errorlevel% neq 0 ('
    '    powershell -NoProfile -ExecutionPolicy Bypass -Command "Start-Process -FilePath ''%~f0'' -WorkingDirectory $env:TEMP -Verb RunAs"'
    '    exit /b'
    ')'
    'set "TMP_PS1=%TEMP%\mechrevo-uninstall-%RANDOM%-%RANDOM%.ps1"'
    'copy /y "%~dp0install.ps1" "%TMP_PS1%" >nul'
    'if not exist "%TMP_PS1%" ('
    '    echo [ERROR] Missing install.ps1 in "%~dp0".'
    '    pause'
    '    exit /b 1'
    ')'
    'set "PS_EXE=powershell"'
    'where pwsh >nul 2>&1'
    'if %errorlevel% equ 0 set "PS_EXE=pwsh"'
    '(goto) 2>nul & ("%PS_EXE%" -NoProfile -ExecutionPolicy Bypass -File "%TMP_PS1%" -Action Uninstall || echo [ERROR] Uninstall failed.) & del /f /q "%TMP_PS1%" >nul 2>&1 & pause'
)
$uninstallCmd = ($uninstallLines -join "`r`n") + "`r`n"
[System.IO.File]::WriteAllText((Join-Path $stageDir 'uninstall.cmd'), $uninstallCmd, [System.Text.UTF8Encoding]::new($false))

$readmeTxt = @'
MECHREVO Control Center (Rust Native) Offline Package
=====================================================

1. Install
   - Double-click install.cmd (accept UAC prompt if shown).
   - Or run in Administrator PowerShell: .\install.ps1 -Action Install
   - The installer automatically:
     * Installs bundled WHQL-signed UWACPIDriver (if not already present)
     * Deploys bundled ICC calibration profiles to C:\Program Files\MechrevoCtl\icc and disables OEM GCUBridge
     * Deploys binaries, install.ps1, and uninstall.cmd to C:\Program Files\MechrevoCtl and registers service MechrevoCtld
     * Creates a Start Menu shortcut "MECHREVO Control Center"

2. Uninstall
   - Run C:\Program Files\MechrevoCtl\uninstall.cmd (or the package uninstall.cmd)
   - Or run in Administrator PowerShell: .\install.ps1 -Action Uninstall

3. Common CLI commands (after adding C:\Program Files\MechrevoCtl to PATH)
   - mechrevo-ctl status                          # Hardware telemetry status
   - mechrevo-ctl profile turbo                   # Power mode (office / balanced / turbo)
   - mechrevo-ctl battery 80                      # Battery charge limit (20..100)
   - mechrevo-ctl fan-boost on|off                # Fan Boost toggle
   - mechrevo-ctl mux hybrid|dgpu|igpu            # MUX switch (reboot required)
   - mechrevo-ctl refresh [60|165]                # Query or set display refresh rate
   - mechrevo-ctl switch                          # Fast & device hardware switches
   - mechrevo-ctl sysinfo                         # On-demand CPU/GPU/RAM/SSD SMART
   - mechrevo-ctl color [status|preset|reset|icc] # Display color enhancement & WCS ICC
'@
[System.IO.File]::WriteAllText((Join-Path $stageDir 'README.txt'), $readmeTxt, [System.Text.UTF8Encoding]::new($false))

Compress-Archive -Path (Join-Path $stageDir '*') -DestinationPath $zipPath -Force

$zipSizeMb = [math]::Round((Get-Item -LiteralPath $zipPath).Length / 1MB, 2)
Write-Host "[+] Package created: $zipPath ($zipSizeMb MB)"
Get-ChildItem -LiteralPath $stageDir -Recurse -File | ForEach-Object {
    $rel = $_.FullName.Substring($stageDir.Length + 1)
    $kb = [math]::Round($_.Length / 1KB, 1)
    Write-Host "    $rel ($kb KB)"
}
