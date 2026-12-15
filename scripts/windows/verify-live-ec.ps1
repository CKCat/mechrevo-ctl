#Requires -Version 7.0
[CmdletBinding()]
param(
    [string]$CtlExe = (Join-Path (Join-Path $PSScriptRoot '..\..') 'target\release\mechrevo-ctl.exe')
)

$ErrorActionPreference = 'Stop'
$OutputEncoding = [Console]::InputEncoding = [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)

$principal = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Write-Error 'This verification script requires an Administrator PowerShell 7+ session.'
    exit 1
}

if (-not (Test-Path -LiteralPath $CtlExe)) {
    throw "Executable not found: $CtlExe (run 'cargo build --locked --release --bins' first)"
}

function Invoke-Ctl {
    param([string[]]$Arguments)
    $global:LASTEXITCODE = $null
    $out = & $CtlExe @Arguments 2>&1
    $code = $LASTEXITCODE
    if ($code -ne 0) {
        throw "mechrevo-ctl $($Arguments -join ' ') failed (exit $code):`n$($out -join "`n")"
    }
    return ($out -join "`n")
}

Write-Host '[*] Reading baseline status...'
$baseline = Invoke-Ctl -Arguments @('status')
Write-Host $baseline

$initProfile = if ($baseline -match '\[\*\] ACPI Platform Profile:\s*(office|balanced|turbo)') { $Matches[1] } else { 'balanced' }
$initBoost = if ($baseline -match 'Boost:\s*(ON|OFF)') { $Matches[1] } else { 'OFF' }
$initKbd = if ($baseline -match 'Keyboard Backlight:\s*(\d+)%') { [int]$Matches[1] } else { 0 }
$initBat = if ($baseline -match 'Threshold Limit:\s*(\d+)%') { [int]$Matches[1] } else { 80 }

$oemSvc = Get-Service -Name 'GCUBridge' -ErrorAction SilentlyContinue
$wasOemRunning = $oemSvc -and ($oemSvc.Status -eq 'Running')

try {
    if ($wasOemRunning) {
        Write-Host '[*] Temporarily stopping GCUBridge for exclusive EC write verification...'
        Stop-Service -Name 'GCUBridge' -Force
        $oemSvc.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(15))
    }

    Write-Host '[*] 1. Verifying Fan Boost EC write (on -> off)...'
    $null = Invoke-Ctl -Arguments @('fan-boost', 'on')
    $sBoostOn = Invoke-Ctl -Arguments @('status')
    if ($sBoostOn -notmatch 'Boost:\s*ON') {
        throw "Expected Boost: ON after fan-boost on, got:`n$sBoostOn"
    }
    $null = Invoke-Ctl -Arguments @('fan-boost', 'off')
    $sBoostOff = Invoke-Ctl -Arguments @('status')
    if ($sBoostOff -notmatch 'Boost:\s*OFF') {
        throw "Expected Boost: OFF after fan-boost off, got:`n$sBoostOff"
    }
    Write-Host '[+] Fan Boost EC write verified.'

    Write-Host '[*] 2. Verifying Performance Profile EC write (balanced -> restore)...'
    $testProfile = if ($initProfile -eq 'balanced') { 'office' } else { 'balanced' }
    $null = Invoke-Ctl -Arguments @('profile', $testProfile)
    $sProf = Invoke-Ctl -Arguments @('status')
    if ($sProf -notmatch "\[\*\] ACPI Platform Profile:\s*$testProfile") {
        throw "Expected profile '$testProfile', got:`n$sProf"
    }
    Write-Host "[+] Performance Profile switch to '$testProfile' verified."

    Write-Host '[*] 3. Verifying Keyboard Backlight EC write (50% -> restore)...'
    $testKbd = if ($initKbd -eq 50) { 25 } else { 50 }
    $null = Invoke-Ctl -Arguments @('keyboard', '--brightness', "$testKbd")
    $sKbd = Invoke-Ctl -Arguments @('status')
    if ($sKbd -notmatch "Keyboard Backlight:\s*$testKbd%") {
        throw "Expected Keyboard Backlight: $testKbd%, got:`n$sKbd"
    }
    Write-Host "[+] Keyboard Backlight write ($testKbd%) verified."

    Write-Host "[*] 4. Verifying Battery Threshold EC write ($initBat%)..."
    $null = Invoke-Ctl -Arguments @('battery', "$initBat")
    $sBat = Invoke-Ctl -Arguments @('status')
    if ($sBat -notmatch "Threshold Limit:\s*$initBat%") {
        throw "Expected Threshold Limit: $initBat%, got:`n$sBat"
    }
    Write-Host "[+] Battery Threshold write ($initBat%) verified."
} finally {
    Write-Host '[*] Restoring baseline hardware state...'
    try {
        $null = Invoke-Ctl -Arguments @('profile', $initProfile)
        $restoreBoost = if ($initBoost -eq 'ON') { 'on' } else { 'off' }
        $null = Invoke-Ctl -Arguments @('fan-boost', $restoreBoost)
        $null = Invoke-Ctl -Arguments @('keyboard', '--brightness', "$initKbd")
        $null = Invoke-Ctl -Arguments @('battery', "$initBat")
    } catch {
        Write-Warning "Hardware state restore warning: $_"
    }

    if ($wasOemRunning) {
        Write-Host '[*] Restarting GCUBridge service...'
        Start-Service -Name 'GCUBridge'
        $oemSvc.WaitForStatus('Running', [TimeSpan]::FromSeconds(15))
        Write-Host '[+] GCUBridge restored to Running.'
    }
}

Write-Host '[+] All live Windows EC write checks passed!'
