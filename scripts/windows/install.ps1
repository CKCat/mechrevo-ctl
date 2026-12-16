[CmdletBinding()]
param(
    [ValidateSet('Install', 'Uninstall')]
    [string]$Action = 'Install',

    [string]$InstallDir = 'C:\Program Files\MechrevoCtl',

    [string]$SourceDir = '',

    [string]$DriverDir = '',

    [string]$IccDir = '',

    [switch]$SkipDriver,

    [switch]$SkipShortcut
)

$ErrorActionPreference = 'Stop'

function Assert-Admin {
    $principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
    if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        Write-Error 'Please run this installer as Administrator (Administrator PowerShell).'
        exit 1
    }
}

function Invoke-Sc {
    param([Parameter(Mandatory = $true)][string]$ArgumentString)

    $outTmp = [System.IO.Path]::GetTempFileName()
    $errTmp = [System.IO.Path]::GetTempFileName()
    try {
        $p = Start-Process -FilePath 'sc.exe' -ArgumentList $ArgumentString -NoNewWindow -PassThru -RedirectStandardOutput $outTmp -RedirectStandardError $errTmp
        $null = $p.Handle
        $p.WaitForExit()
        $code = $p.ExitCode
        if ($code -ne 0) {
            $detail = ((Get-Content -LiteralPath $outTmp -ErrorAction SilentlyContinue) + (Get-Content -LiteralPath $errTmp -ErrorAction SilentlyContinue)) -join "`n"
            throw "sc.exe failed (exit=$code): $detail"
        }
    } finally {
        Remove-Item -LiteralPath $outTmp, $errTmp -Force -ErrorAction SilentlyContinue
    }
}

function Deploy-BundledIccProfiles {
    param(
        [string]$IccSourceDir,
        [string]$InstallDir
    )
    if ([string]::IsNullOrWhiteSpace($IccSourceDir) -or (-not (Test-Path -LiteralPath $IccSourceDir))) {
        return
    }
    $icmFiles = @(Get-ChildItem -LiteralPath $IccSourceDir -File -ErrorAction SilentlyContinue | Where-Object {
        ($_.Extension -in '.icm', '.icc') -and ($_.Length -gt 0)
    })
    if ($icmFiles.Count -eq 0) {
        return
    }

    $destIcc = Join-Path $InstallDir 'icc'
    New-Item -ItemType Directory -Path $destIcc -Force | Out-Null

    foreach ($f in $icmFiles) {
        Copy-Item -LiteralPath $f.FullName -Destination (Join-Path $destIcc $f.Name) -Force
    }
    Write-Host "[+] Deployed $($icmFiles.Count) bundled ICC profile(s) to $destIcc"
}

function Write-UninstallWrapper {
    param([Parameter(Mandatory = $true)][string]$InstallDir)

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
    $uninstallContent = ($uninstallLines -join "`r`n") + "`r`n"
    $destPath = Join-Path $InstallDir 'uninstall.cmd'
    [System.IO.File]::WriteAllText($destPath, $uninstallContent, [System.Text.UTF8Encoding]::new($false))
}

function Remove-GuiShortcuts {
    param(
        [string]$ShortcutDir,
        [string]$TargetExe,
        [string]$KeepPath = ''
    )
    if (-not (Test-Path -LiteralPath $ShortcutDir)) {
        return
    }
    try {
        $shell = New-Object -ComObject WScript.Shell
        foreach ($lnk in (Get-ChildItem -LiteralPath $ShortcutDir -Filter '*.lnk' -File -ErrorAction SilentlyContinue)) {
            if (-not [string]::IsNullOrWhiteSpace($KeepPath) -and ($lnk.FullName -ieq $KeepPath)) {
                continue
            }
            $sc = $shell.CreateShortcut($lnk.FullName)
            if ($sc.TargetPath -ieq $TargetExe) {
                Remove-Item -LiteralPath $lnk.FullName -Force -ErrorAction SilentlyContinue
                Write-Host "[+] Removed Start Menu shortcut: $($lnk.FullName)"
            }
        }
    } catch {
        Write-Warning "Shortcut cleanup skipped: $($_.Exception.Message)"
    }
}

function Stop-InstalledGui {
    param([Parameter(Mandatory = $true)][string]$TargetExe)

    $procs = @(Get-Process -Name 'mechrevo-gui' -ErrorAction SilentlyContinue | Where-Object {
        $_.Path -and ($_.Path -ieq $TargetExe)
    })
    if ($procs.Count -eq 0) {
        return
    }

    Write-Host "[*] Stopping running GUI process ($TargetExe)..."
    foreach ($p in $procs) {
        try {
            if ($p.MainWindowHandle -ne [IntPtr]::Zero) {
                $null = $p.CloseMainWindow()
                if ($p.WaitForExit(3000)) {
                    continue
                }
            }
        } catch {
        }

        Stop-Process -Id $p.Id -Force -ErrorAction Stop
        try {
            $null = $p.WaitForExit(5000)
        } catch {
        }
        if (-not $p.HasExited) {
            throw "Timed out waiting for $TargetExe (PID=$($p.Id)) to exit."
        }
    }
    Write-Host '[+] Stopped running GUI process'
}

function Resolve-DefaultPaths {
    if ([string]::IsNullOrWhiteSpace($script:SourceDir)) {
        $localCtl = Join-Path $PSScriptRoot 'mechrevo-ctl.exe'
        if (Test-Path -LiteralPath $localCtl) {
            $script:SourceDir = $PSScriptRoot
        } else {
            $script:SourceDir = Join-Path (Join-Path $PSScriptRoot '..\..') 'target\release'
        }
    }

    if ([string]::IsNullOrWhiteSpace($script:DriverDir)) {
        $localInf = Join-Path (Join-Path $PSScriptRoot 'driver') 'UWACPIDriver.inf'
        if (Test-Path -LiteralPath $localInf) {
            $script:DriverDir = Join-Path $PSScriptRoot 'driver'
        } else {
            $script:DriverDir = Join-Path (Join-Path $PSScriptRoot '..\..') 'drivers\windows\UWACPIDriver'
        }
    }

    if ([string]::IsNullOrWhiteSpace($script:IccDir)) {
        $localIcc = Join-Path $PSScriptRoot 'icc'
        if (Test-Path -LiteralPath $localIcc) {
            $script:IccDir = $localIcc
        } else {
            $script:IccDir = Join-Path (Join-Path $PSScriptRoot '..\..') 'drivers\windows\ICCProfile'
        }
    }
}

Assert-Admin

$serviceName = 'MechrevoCtld'
$oemServiceName = 'GCUBridge'
$driverServiceName = 'UWACPIDriver'
$programData = if ($env:ProgramData) { $env:ProgramData } else { 'C:\ProgramData' }
$shortcutDir = Join-Path $programData 'Microsoft\Windows\Start Menu\Programs'
$shortcutPath = Join-Path $shortcutDir 'MECHREVO Control Center.lnk'
$targetGuiExe = Join-Path $InstallDir 'mechrevo-gui.exe'

if ($Action -eq 'Uninstall') {
    Write-Host '[*] Uninstalling MECHREVO Control Center...'

    Stop-InstalledGui -TargetExe $targetGuiExe

    $svc = Get-Service -Name $serviceName -ErrorAction SilentlyContinue
    if ($svc) {
        if ($svc.Status -ne 'Stopped') {
            Stop-Service -Name $serviceName -Force
            $svc.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(15))
        }
        Invoke-Sc -ArgumentString "delete $serviceName"
        Write-Host "[+] Stopped and deleted Windows service: $serviceName"
    }

    if (Test-Path -LiteralPath $shortcutPath) {
        Remove-Item -LiteralPath $shortcutPath -Force
        Write-Host "[+] Removed Start Menu shortcut: $shortcutPath"
    }
    Remove-GuiShortcuts -ShortcutDir $shortcutDir -TargetExe $targetGuiExe

    $runReg = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
    if (Test-Path -LiteralPath $runReg) {
        $prop = Get-ItemProperty -LiteralPath $runReg -Name 'MechrevoControlCenter' -ErrorAction SilentlyContinue
        if ($prop) {
            Remove-ItemProperty -LiteralPath $runReg -Name 'MechrevoControlCenter' -Force
            Write-Host '[+] Removed HKCU Run autostart entry'
        }
    }

    if (Test-Path -LiteralPath $InstallDir) {
        if ($InstallDir -match 'MechrevoCtl') {
            $resolvedInstallDir = (Resolve-Path -LiteralPath $InstallDir).Path.TrimEnd('\')
            $currentLocation = (Get-Location).Path.TrimEnd('\')
            if ($currentLocation.Equals($resolvedInstallDir, [System.StringComparison]::OrdinalIgnoreCase) -or
                $currentLocation.StartsWith(($resolvedInstallDir + '\'), [System.StringComparison]::OrdinalIgnoreCase)) {
                $safeDir = if ($env:TEMP -and (Test-Path -LiteralPath $env:TEMP)) { $env:TEMP } else { [System.IO.Path]::GetTempPath() }
                Set-Location -LiteralPath $safeDir
            }

            $removed = $false
            for ($attempt = 1; $attempt -le 5; $attempt++) {
                try {
                    Remove-Item -LiteralPath $InstallDir -Recurse -Force
                    $removed = $true
                    break
                } catch {
                    if ($attempt -ge 5) {
                        throw
                    }
                    [System.Threading.Thread]::Sleep(200)
                }
            }
            if ($removed) {
                Write-Host "[+] Removed install directory: $InstallDir"
            }
        } else {
            Write-Warning "Safety guard: skipped removing non-default directory $InstallDir"
        }
    }

    Write-Host '[*] Note: UWACPIDriver, saved configuration files, and factory NVRAM backup (C:\ProgramData\mechrevo\nvram_backup.bin) were preserved.'
    Write-Host '[+] Uninstall complete.'
    exit 0
}

Resolve-DefaultPaths

$binaries = @('mechrevo-ctl.exe', 'mechrevo-ctld.exe', 'mechrevo-gui.exe')
foreach ($bin in $binaries) {
    $src = Join-Path $SourceDir $bin
    if (-not (Test-Path -LiteralPath $src)) {
        throw "Missing required binary: $src"
    }
}

# 1. Install or verify UWACPIDriver
if (-not $SkipDriver) {
    $drvSvc = Get-Service -Name $driverServiceName -ErrorAction SilentlyContinue
    if (-not $drvSvc) {
        $infPath = Join-Path $DriverDir 'UWACPIDriver.inf'
        if (-not (Test-Path -LiteralPath $infPath)) {
            throw "UWACPIDriver INF not found: $infPath"
        }
        Write-Host "[*] Installing UWACPIDriver ($infPath)..."
        $global:LASTEXITCODE = $null
        & pnputil.exe /add-driver $infPath /install
        if (($LASTEXITCODE -ne 0) -and ($LASTEXITCODE -ne 3010)) {
            throw "pnputil driver install failed (exit=$LASTEXITCODE)"
        }
        $drvSvc = Get-Service -Name $driverServiceName -ErrorAction SilentlyContinue
    }

    if ($drvSvc -and ($drvSvc.Status -ne 'Running')) {
        try {
            Start-Service -Name $driverServiceName
        } catch {
            Write-Warning "Could not start $driverServiceName (may load on demand via ACPI root): $($_.Exception.Message)"
        }
    }
    Write-Host "[+] Kernel driver $driverServiceName is ready"
}

# 2. Disable conflicting GCUBridge if present
$oemSvc = Get-Service -Name $oemServiceName -ErrorAction SilentlyContinue
if ($oemSvc) {
    if ($oemSvc.Status -ne 'Stopped') {
        Write-Host "[*] Stopping conflicting OEM service $oemServiceName..."
        Stop-Service -Name $oemServiceName -Force
        $oemSvc.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(15))
    }
    Set-Service -Name $oemServiceName -StartupType Disabled
    Write-Host "[+] Disabled OEM service $oemServiceName"
}

# 3. Ensure target binaries are not locked before copying
Stop-InstalledGui -TargetExe $targetGuiExe

$existingSvc = Get-Service -Name $serviceName -ErrorAction SilentlyContinue
if ($existingSvc -and ($existingSvc.Status -ne 'Stopped')) {
    Write-Host "[*] Stopping existing $serviceName service..."
    Stop-Service -Name $serviceName -Force
    $existingSvc.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(15))
}

# 4. Copy binaries, icon, driver backup, ICC profiles, and uninstaller script
New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
foreach ($bin in $binaries) {
    Copy-Item -LiteralPath (Join-Path $SourceDir $bin) -Destination (Join-Path $InstallDir $bin) -Force
}
Copy-Item -LiteralPath $PSCommandPath -Destination (Join-Path $InstallDir 'install.ps1') -Force
Write-UninstallWrapper -InstallDir $InstallDir

$iconCandidate1 = Join-Path (Join-Path $SourceDir 'gui') 'controlcenter_MR.ico'
$iconCandidate2 = Join-Path (Join-Path (Join-Path $PSScriptRoot '..\..') 'gui') 'controlcenter_MR.ico'
$iconSrc = if (Test-Path -LiteralPath $iconCandidate1) { $iconCandidate1 } elseif (Test-Path -LiteralPath $iconCandidate2) { $iconCandidate2 } else { $null }
if ($iconSrc) {
    Copy-Item -LiteralPath $iconSrc -Destination (Join-Path $InstallDir 'controlcenter_MR.ico') -Force
}

if (Test-Path -LiteralPath $DriverDir) {
    $destDrv = Join-Path $InstallDir 'driver'
    New-Item -ItemType Directory -Path $destDrv -Force | Out-Null
    Copy-Item -Path (Join-Path $DriverDir 'UWACPIDriver.*') -Destination $destDrv -Force
}
Deploy-BundledIccProfiles -IccSourceDir $IccDir -InstallDir $InstallDir
Write-Host "[+] Deployed application files to $InstallDir"

# 5. Register/update Windows Service with auto-restart failure policy
$ctldPath = Join-Path $InstallDir 'mechrevo-ctld.exe'
$escapedBinPath = '\"' + $ctldPath + '\" --service'
$scVerb = if ($existingSvc) { 'config' } else { 'create' }
$scRegArgs = "$scVerb $serviceName binPath= `"$escapedBinPath`" start= auto DisplayName= `"MECHREVO Control Center Daemon`""
Invoke-Sc -ArgumentString $scRegArgs

try {
    Invoke-Sc -ArgumentString "description $serviceName `"MECHREVO native Rust hardware power, cooling and battery service`""
    Invoke-Sc -ArgumentString "failure $serviceName reset= 86400 actions= restart/5000/restart/5000/restart/10000"
} catch {
    Write-Warning "Failed to configure service description or failure recovery policy: $($_.Exception.Message)"
}

Start-Service -Name $serviceName
$startedSvc = Get-Service -Name $serviceName
$startedSvc.WaitForStatus('Running', [TimeSpan]::FromSeconds(15))
Write-Host "[+] Windows service $serviceName is Running"

# 6. Create Start Menu shortcut
if (-not $SkipShortcut) {
    New-Item -ItemType Directory -Path $shortcutDir -Force | Out-Null
    $shell = New-Object -ComObject WScript.Shell
    $sc = $shell.CreateShortcut($shortcutPath)
    $sc.TargetPath = $targetGuiExe
    $sc.WorkingDirectory = $InstallDir
    $installedIcon = Join-Path $InstallDir 'controlcenter_MR.ico'
    if (Test-Path -LiteralPath $installedIcon) {
        $sc.IconLocation = $installedIcon
    }
    $sc.Description = 'MECHREVO Control Center'
    $sc.Save()
    Remove-GuiShortcuts -ShortcutDir $shortcutDir -TargetExe $targetGuiExe -KeepPath $shortcutPath
    Write-Host "[+] Created Start Menu shortcut: $shortcutPath"
}

# 7. Verify CLI -> Daemon -> UWACPIDriver end-to-end
$ctlPath = Join-Path $InstallDir 'mechrevo-ctl.exe'
$global:LASTEXITCODE = $null
& $ctlPath status
if ($LASTEXITCODE -ne 0) {
    throw "Post-install hardware verification failed (mechrevo-ctl status exit=$LASTEXITCODE)"
}
Write-Host '[+] Install and end-to-end hardware verification succeeded! Launch "MECHREVO Control Center" from Start Menu.'
