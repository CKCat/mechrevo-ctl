#Requires -Version 7.0
[CmdletBinding()]
param(
    [ValidateSet('Switch', 'Rollback')]
    [string]$Action = 'Switch',

    [string]$InstallDir = 'C:\Program Files\MechrevoCtl',

    [string]$BinDir = (Join-Path (Join-Path $PSScriptRoot '..\..') 'target\release'),

    [switch]$Force
)

$ErrorActionPreference = 'Stop'
$OutputEncoding = [Console]::InputEncoding = [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)

function Assert-Admin {
    $principal = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
    if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        Write-Error 'This script requires an Administrator PowerShell 7+ session.'
        exit 1
    }
}

function Backup-OemAssets {
    param([string]$BackupRoot)

    $iccBackup = Join-Path $BackupRoot 'ICCProfile'
    $drvBackup = Join-Path $BackupRoot 'UWACPIDriver'
    New-Item -ItemType Directory -Path $iccBackup -Force | Out-Null
    New-Item -ItemType Directory -Path $drvBackup -Force | Out-Null

    $oemIccDir = 'C:\Program Files\OEM\机械革命电竞控制台\UniwillService\MyControlCenter\ICCProfile'
    if (Test-Path -LiteralPath $oemIccDir) {
        $icmFiles = Get-ChildItem -LiteralPath $oemIccDir -Filter '*.icm' -File -ErrorAction SilentlyContinue
        foreach ($f in $icmFiles) {
            Copy-Item -LiteralPath $f.FullName -Destination (Join-Path $iccBackup $f.Name) -Force
        }
        Write-Host "[+] Backed up $($icmFiles.Count) ICC profile(s) to $iccBackup"
    } else {
        Write-Warning "OEM ICC directory not found: $oemIccDir"
    }

    $driverStoreDirs = Get-ChildItem -Path 'C:\Windows\System32\DriverStore\FileRepository' -Directory -Filter 'uwacpidriver.inf_*' -ErrorAction SilentlyContinue
    if ($driverStoreDirs) {
        foreach ($dir in $driverStoreDirs) {
            $target = Join-Path $drvBackup $dir.Name
            New-Item -ItemType Directory -Path $target -Force | Out-Null
            Copy-Item -Path (Join-Path $dir.FullName '*') -Destination $target -Recurse -Force
        }
        Write-Host "[+] Backed up UWACPIDriver package(s) to $drvBackup"
    } else {
        Write-Warning 'UWACPIDriver package not found in Windows DriverStore.'
    }
}

Assert-Admin

$serviceName = 'MechrevoCtld'
$oemServiceName = 'GCUBridge'
$programData = if ($env:ProgramData) { $env:ProgramData } else { 'C:\ProgramData' }
$backupRoot = Join-Path $programData 'mechrevo\oem_backup'

if ($Action -eq 'Rollback') {
    Write-Host '[*] Rolling back to official GCUBridge service...'
    $svc = Get-Service -Name $serviceName -ErrorAction SilentlyContinue
    if ($svc) {
        if ($svc.Status -ne 'Stopped') {
            Stop-Service -Name $serviceName -Force
        }
        $global:LASTEXITCODE = $null
        & sc.exe delete $serviceName | Out-Null
        if ($LASTEXITCODE -ne 0) {
            throw "Failed to delete service $serviceName (sc.exe exit $LASTEXITCODE)"
        }
        Write-Host "[+] Removed Windows Service $serviceName"
    }

    $oemSvc = Get-Service -Name $oemServiceName -ErrorAction SilentlyContinue
    if ($oemSvc) {
        Set-Service -Name $oemServiceName -StartupType Automatic
        if ($oemSvc.Status -ne 'Running') {
            Start-Service -Name $oemServiceName
        }
        Write-Host "[+] Restored and started $oemServiceName"
    } else {
        Write-Warning "$oemServiceName service not found on this machine."
    }
    exit 0
}

$binaries = @('mechrevo-ctl.exe', 'mechrevo-ctld.exe', 'mechrevo-gui.exe')
foreach ($bin in $binaries) {
    $src = Join-Path $BinDir $bin
    if (-not (Test-Path -LiteralPath $src)) {
        throw "Release binary missing: $src (run 'cargo build --locked --release --bins' first)"
    }
}

if (-not $Force) {
    $existing = Get-Service -Name $serviceName -ErrorAction SilentlyContinue
    if ($existing -and $existing.Status -eq 'Running') {
        Write-Host "[*] Existing $serviceName is running and will be updated."
    }
}

Backup-OemAssets -BackupRoot $backupRoot

$oemSvc = Get-Service -Name $oemServiceName -ErrorAction SilentlyContinue
if ($oemSvc) {
    if ($oemSvc.Status -ne 'Stopped') {
        Write-Host "[*] Stopping $oemServiceName..."
        Stop-Service -Name $oemServiceName -Force
        $oemSvc.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(15))
    }
    Set-Service -Name $oemServiceName -StartupType Disabled
    Write-Host "[+] Stopped and disabled $oemServiceName"
}

$existingSvc = Get-Service -Name $serviceName -ErrorAction SilentlyContinue
if ($existingSvc -and $existingSvc.Status -ne 'Stopped') {
    Write-Host "[*] Stopping existing $serviceName..."
    Stop-Service -Name $serviceName -Force
    $existingSvc.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(15))
}

New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
foreach ($bin in $binaries) {
    Copy-Item -LiteralPath (Join-Path $BinDir $bin) -Destination (Join-Path $InstallDir $bin) -Force
}
Write-Host "[+] Deployed binaries to $InstallDir"

$ctldPath = Join-Path $InstallDir 'mechrevo-ctld.exe'
$binPathArg = "`"$ctldPath`" --service"

$global:LASTEXITCODE = $null
if ($existingSvc) {
    & sc.exe config $serviceName binPath= $binPathArg start= auto DisplayName= 'MECHREVO Control Center Daemon' | Out-Null
} else {
    & sc.exe create $serviceName binPath= $binPathArg start= auto DisplayName= 'MECHREVO Control Center Daemon' | Out-Null
}
if ($LASTEXITCODE -ne 0) {
    throw "sc.exe service registration failed with exit code $LASTEXITCODE"
}

$global:LASTEXITCODE = $null
& sc.exe description $serviceName 'MECHREVO native Rust hardware power, cooling and battery service' | Out-Null

Start-Service -Name $serviceName
$startedSvc = Get-Service -Name $serviceName
$startedSvc.WaitForStatus('Running', [TimeSpan]::FromSeconds(15))
Write-Host "[+] Windows Service $serviceName is Running"

$ctlPath = Join-Path $InstallDir 'mechrevo-ctl.exe'
$global:LASTEXITCODE = $null
& $ctlPath status
if ($LASTEXITCODE -ne 0) {
    throw "mechrevo-ctl status verification failed with exit code $LASTEXITCODE"
}
Write-Host '[+] Switch complete. Official OEM Control Center service replaced safely.'
