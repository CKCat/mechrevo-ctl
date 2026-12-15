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
        Write-Error '请以管理员身份运行此安装脚本 (Administrator PowerShell)。'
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
            throw "sc.exe 执行失败 (exit=$code): $detail"
        }
    } finally {
        Remove-Item -LiteralPath $outTmp, $errTmp -Force -ErrorAction SilentlyContinue
    }
}

function Backup-OemIccProfiles {
    param([string]$BackupRoot)
    $oemIccDir = 'C:\Program Files\OEM\机械革命电竞控制台\UniwillService\MyControlCenter\ICCProfile'
    if (Test-Path -LiteralPath $oemIccDir) {
        $icmFiles = @(Get-ChildItem -LiteralPath $oemIccDir -File -ErrorAction SilentlyContinue | Where-Object {
            ($_.Extension -in '.icm', '.icc') -and ($_.Length -gt 0)
        })
        if ($icmFiles.Count -gt 0) {
            $iccBackup = Join-Path $BackupRoot 'ICCProfile'
            New-Item -ItemType Directory -Path $iccBackup -Force | Out-Null
            foreach ($f in $icmFiles) {
                Copy-Item -LiteralPath $f.FullName -Destination (Join-Path $iccBackup $f.Name) -Force
            }
            Write-Host "[+] 已备份 $($icmFiles.Count) 个出厂 ICC 校色文件到 $iccBackup"
        }
    }
}

function Restore-BundledIccProfiles {
    param(
        [string]$IccSourceDir,
        [string]$BackupRoot,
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
    $iccBackup = Join-Path $BackupRoot 'ICCProfile'
    New-Item -ItemType Directory -Path $destIcc -Force | Out-Null
    New-Item -ItemType Directory -Path $iccBackup -Force | Out-Null

    foreach ($f in $icmFiles) {
        Copy-Item -LiteralPath $f.FullName -Destination (Join-Path $destIcc $f.Name) -Force
        $backupFile = Join-Path $iccBackup $f.Name
        if (-not (Test-Path -LiteralPath $backupFile) -or ((Get-Item -LiteralPath $backupFile).Length -eq 0)) {
            Copy-Item -LiteralPath $f.FullName -Destination $backupFile -Force
        }
    }
    Write-Host "[+] 已部署 $($icmFiles.Count) 个内置 ICC 校色文件到 $destIcc 及 $iccBackup"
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
$shortcutPath = Join-Path $shortcutDir '机械革命控制中心.lnk'

if ($Action -eq 'Uninstall') {
    Write-Host '[*] 正在卸载 机械革命控制中心 (MECHREVO Control Center)...'

    $guiRunning = Get-Process -Name 'mechrevo-gui' -ErrorAction SilentlyContinue
    if ($guiRunning) {
        throw '检测到 mechrevo-gui.exe 正在运行，请先退出托盘中的控制中心界面后再执行卸载。'
    }

    $svc = Get-Service -Name $serviceName -ErrorAction SilentlyContinue
    if ($svc) {
        if ($svc.Status -ne 'Stopped') {
            Stop-Service -Name $serviceName -Force
            $svc.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(15))
        }
        Invoke-Sc -ArgumentString "delete $serviceName"
        Write-Host "[+] 已停止并删除 Windows 服务: $serviceName"
    }

    if (Test-Path -LiteralPath $shortcutPath) {
        Remove-Item -LiteralPath $shortcutPath -Force
        Write-Host "[+] 已移除开始菜单快捷方式: $shortcutPath"
    }

    $runReg = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
    if (Test-Path -LiteralPath $runReg) {
        $prop = Get-ItemProperty -LiteralPath $runReg -Name 'MechrevoControlCenter' -ErrorAction SilentlyContinue
        if ($prop) {
            Remove-ItemProperty -LiteralPath $runReg -Name 'MechrevoControlCenter' -Force
            Write-Host '[+] 已清理开机自启注册表项'
        }
    }

    if (Test-Path -LiteralPath $InstallDir) {
        if ($InstallDir -match 'MechrevoCtl') {
            Remove-Item -LiteralPath $InstallDir -Recurse -Force
            Write-Host "[+] 已删除安装目录: $InstallDir"
        } else {
            Write-Warning "安全保护：跳过删除非默认目录 $InstallDir"
        }
    }

    Write-Host '[*] 注意：已保留 UWACPIDriver 驱动及 NVRAM 出厂备份 (C:\ProgramData\mechrevo\nvram_backup.bin)。'
    Write-Host '[+] 卸载完成。'
    exit 0
}

Resolve-DefaultPaths

$binaries = @('mechrevo-ctl.exe', 'mechrevo-ctld.exe', 'mechrevo-gui.exe')
foreach ($bin in $binaries) {
    $src = Join-Path $SourceDir $bin
    if (-not (Test-Path -LiteralPath $src)) {
        throw "缺少必要程序文件: $src"
    }
}

# 1. Install or verify UWACPIDriver
if (-not $SkipDriver) {
    $drvSvc = Get-Service -Name $driverServiceName -ErrorAction SilentlyContinue
    if (-not $drvSvc) {
        $infPath = Join-Path $DriverDir 'UWACPIDriver.inf'
        if (-not (Test-Path -LiteralPath $infPath)) {
            throw "未找到 UWACPIDriver 驱动包: $infPath"
        }
        Write-Host "[*] 正在安装 UWACPIDriver 驱动 ($infPath)..."
        $global:LASTEXITCODE = $null
        & pnputil.exe /add-driver $infPath /install
        if (($LASTEXITCODE -ne 0) -and ($LASTEXITCODE -ne 3010)) {
            throw "pnputil 安装驱动失败 (exit=$LASTEXITCODE)"
        }
        $drvSvc = Get-Service -Name $driverServiceName -ErrorAction SilentlyContinue
    }

    if ($drvSvc -and ($drvSvc.Status -ne 'Running')) {
        try {
            Start-Service -Name $driverServiceName
        } catch {
            Write-Warning "启动 $driverServiceName 服务失败（可能已在 ACPI 根枚举中按需加载）: $($_.Exception.Message)"
        }
    }
    Write-Host "[+] 内核驱动 $driverServiceName 已就绪"
}

# 2. Backup OEM ICC profiles and disable conflicting GCUBridge if present
Backup-OemIccProfiles -BackupRoot (Join-Path $programData 'mechrevo\oem_backup')
$oemSvc = Get-Service -Name $oemServiceName -ErrorAction SilentlyContinue
if ($oemSvc) {
    if ($oemSvc.Status -ne 'Stopped') {
        Write-Host "[*] 正在停止冲突的官方服务 $oemServiceName..."
        Stop-Service -Name $oemServiceName -Force
        $oemSvc.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(15))
    }
    Set-Service -Name $oemServiceName -StartupType Disabled
    Write-Host "[+] 已停用官方服务 $oemServiceName"
}

# 3. Ensure target binaries are not locked before copying
$targetGuiExe = Join-Path $InstallDir 'mechrevo-gui.exe'
$runningGui = Get-Process -Name 'mechrevo-gui' -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $targetGuiExe }
if ($runningGui) {
    throw "检测到 $targetGuiExe 正在运行，请先右键系统托盘选择「彻底退出」后再重新安装覆盖。"
}

$existingSvc = Get-Service -Name $serviceName -ErrorAction SilentlyContinue
if ($existingSvc -and ($existingSvc.Status -ne 'Stopped')) {
    Write-Host "[*] 正在停止旧版 $serviceName 服务..."
    Stop-Service -Name $serviceName -Force
    $existingSvc.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(15))
}

# 4. Copy binaries, icon, driver backup, and uninstaller script
New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
foreach ($bin in $binaries) {
    Copy-Item -LiteralPath (Join-Path $SourceDir $bin) -Destination (Join-Path $InstallDir $bin) -Force
}
Copy-Item -LiteralPath $PSCommandPath -Destination (Join-Path $InstallDir 'install.ps1') -Force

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
Restore-BundledIccProfiles -IccSourceDir $IccDir -BackupRoot (Join-Path $programData 'mechrevo\oem_backup') -InstallDir $InstallDir
Write-Host "[+] 已部署程序文件至 $InstallDir"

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
    Write-Warning "设置服务描述或故障恢复策略失败: $($_.Exception.Message)"
}

Start-Service -Name $serviceName
$startedSvc = Get-Service -Name $serviceName
$startedSvc.WaitForStatus('Running', [TimeSpan]::FromSeconds(15))
Write-Host "[+] Windows 服务 $serviceName 已启动 (Running)"

# 6. Create Start Menu shortcut
if (-not $SkipShortcut) {
    New-Item -ItemType Directory -Path $shortcutDir -Force | Out-Null
    $shell = New-Object -ComObject WScript.Shell
    $sc = $shell.CreateShortcut($shortcutPath)
    $sc.TargetPath = Join-Path $InstallDir 'mechrevo-gui.exe'
    $sc.WorkingDirectory = $InstallDir
    $installedIcon = Join-Path $InstallDir 'controlcenter_MR.ico'
    if (Test-Path -LiteralPath $installedIcon) {
        $sc.IconLocation = $installedIcon
    }
    $sc.Description = '机械革命控制中心 (MECHREVO Control Center)'
    $sc.Save()
    Write-Host "[+] 已创建开始菜单快捷方式: $shortcutPath"
}

# 7. Verify CLI -> Daemon -> UWACPIDriver end-to-end
$ctlPath = Join-Path $InstallDir 'mechrevo-ctl.exe'
$global:LASTEXITCODE = $null
& $ctlPath status
if ($LASTEXITCODE -ne 0) {
    throw "安装后硬件连通性验证失败 (mechrevo-ctl status exit=$LASTEXITCODE)"
}
Write-Host '[+] 安装与端到端硬件验证全部成功！可从开始菜单启动「机械革命控制中心」。'
