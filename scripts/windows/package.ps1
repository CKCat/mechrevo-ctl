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
            throw '检测到 target\release\mechrevo-gui.exe 正在运行并锁定文件，请先从系统托盘彻底退出后再运行打包脚本。'
        }
    }

    Write-Host '[*] 正在编译 Release 二进制 (cargo build --locked --release --bins)...'
    Push-Location $repoRoot
    try {
        $global:LASTEXITCODE = $null
        & cargo build --locked --release --bins
        if ($LASTEXITCODE -ne 0) {
            throw "Release 编译失败 (exit=$LASTEXITCODE)"
        }
    } finally {
        Pop-Location
    }
}

$binaries = @('mechrevo-ctl.exe', 'mechrevo-ctld.exe', 'mechrevo-gui.exe')
foreach ($bin in $binaries) {
    $src = Join-Path $releaseDir $bin
    if (-not (Test-Path -LiteralPath $src)) {
        throw "缺少 Release 文件: $src"
    }
}

if ((Split-Path -Leaf $stageDir) -ne 'mechrevo-ctl-windows-x64') {
    throw "异常打包目录: $stageDir"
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
Copy-Item -LiteralPath $installScript -Destination (Join-Path $stageDir 'install.ps1') -Force

# Batch wrappers invoke PowerShell 5.1/7 with UAC elevation for one-click install/uninstall.
$installCmd = @'
@echo off
cd /d "%~dp0"
net session >nul 2>&1
if %errorlevel% neq 0 (
    powershell -NoProfile -ExecutionPolicy Bypass -Command "Start-Process -FilePath '%~f0' -Verb RunAs"
    exit /b
)
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0install.ps1" -Action Install
pause
'@
[System.IO.File]::WriteAllText((Join-Path $stageDir '一键安装.cmd'), $installCmd, [System.Text.UTF8Encoding]::new($false))

$uninstallCmd = @'
@echo off
cd /d "%~dp0"
net session >nul 2>&1
if %errorlevel% neq 0 (
    powershell -NoProfile -ExecutionPolicy Bypass -Command "Start-Process -FilePath '%~f0' -Verb RunAs"
    exit /b
)
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0install.ps1" -Action Uninstall
pause
'@
[System.IO.File]::WriteAllText((Join-Path $stageDir '一键卸载.cmd'), $uninstallCmd, [System.Text.UTF8Encoding]::new($false))

$readmeTxt = @'
MECHREVO Control Center (Rust Native) 离线安装包
================================================

1. 安装步骤
   - 右键或双击运行「一键安装.cmd」（如弹出 UAC 提权提示请点击「是」）。
   - 或在管理员 PowerShell 中运行: .\install.ps1 -Action Install
   - 安装脚本会自动：
     * 安装仓库内置的 WHQL 签名内核驱动 UWACPIDriver（如系统尚未安装）
     * 备份/恢复出厂 ICC 校色文件并停用冲突的官方 GCUBridge 服务
     * 部署程序至 C:\Program Files\MechrevoCtl 并注册开机自启服务 MechrevoCtld
     * 在开始菜单创建「机械革命控制中心」快捷方式

2. 卸载步骤
   - 先右键托盘图标选择「彻底退出」关闭界面。
   - 运行「一键卸载.cmd」或管理员 PowerShell 执行: .\install.ps1 -Action Uninstall

3. 常用 CLI 命令 (安装后可将 C:\Program Files\MechrevoCtl 加入 PATH)
   - mechrevo-ctl status              # 查看硬件遥测状态
   - mechrevo-ctl profile turbo       # 切换性能模式 (office / balanced / turbo)
   - mechrevo-ctl battery 80          # 设置电池充电上限 (20..100)
   - mechrevo-ctl fan-boost on|off    # 开关极限强冷
   - mechrevo-ctl mux hybrid|dgpu|igpu # 切换双显三模 (重启生效)
   - mechrevo-ctl refresh [60|165]    # 查询或切换屏幕刷新率
   - mechrevo-ctl switch              # 查看/切换快速开关与设备开关
   - mechrevo-ctl sysinfo             # 按需查看 CPU/GPU/RAM/SSD SMART
   - mechrevo-ctl color [status|preset|reset|icc] # 显示色彩增强与 ICC 校色管理
'@
[System.IO.File]::WriteAllText((Join-Path $stageDir 'README.txt'), $readmeTxt, [System.Text.UTF8Encoding]::new($false))

Compress-Archive -Path (Join-Path $stageDir '*') -DestinationPath $zipPath -Force

$zipSizeMb = [math]::Round((Get-Item -LiteralPath $zipPath).Length / 1MB, 2)
Write-Host "[+] 打包完成: $zipPath ($zipSizeMb MB)"
Get-ChildItem -LiteralPath $stageDir -Recurse -File | ForEach-Object {
    $rel = $_.FullName.Substring($stageDir.Length + 1)
    $kb = [math]::Round($_.Length / 1KB, 1)
    Write-Host "    $rel ($kb KB)"
}
