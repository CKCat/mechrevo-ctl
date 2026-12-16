# MECHREVO Control Center (`mechrevo-ctl` Rust Native)

面向 **机械革命 极光X（MECHREVO JiguangX Series GM6IQ0C，i7-14650HX + RTX 4060）** 及同方/Uniwill GM6 系列笔记本的跨平台原生 Rust 控制中心，支持 **Windows** 与 **Linux**。

以纯原生 Rust（`mechrevo-ctl` + `mechrevo-ctld` + `mechrevo-gui`）替代臃肿的官方控制台（Windows 安装包 ~3 MB、托盘常驻内存 ~2.4 MB / 空闲 CPU 0%，无 Python / Electron / .NET 运行时依赖）。

---

## 核心特性

- **性能释放档位**：`Turbo`（狂暴满血）/ `Balanced`（日常平衡）/ `Office`（办公静音），支持插拔电自动策略与休眠唤醒状态自愈。
- **散热与供电控制**：双风扇 100% 极限强冷 (`fan-boost`)、电池充电上限养护 (`60%` / `80%` / `100%` 及自定义阈值)、键盘背光档位调节。
- **设备与显示（Windows）**：UEFI 双显三模切换（独显直连 / 混合输出 / 核显模式）、主屏刷新率切换与电池模式自动降刷、快捷硬件开关（Win 键锁定 / Fn Lock / NumLock / 关机 USB 供电 / 来电自动开机 / WiFi / 蓝牙 / 摄像头 / 触控板）。
- **屏幕色彩与 ICC 校色（Windows）**：实时色温、亮度、饱和度、伽马与 RGB 增益调节，预设模式及安装目录内置出厂 `.icm` / `.icc` 校色文件管理。
- **硬件信息按需采集**：CPU 拓扑与基频、显示适配器、内存占用与 NVMe/SATA SSD 通电次数/通电时长。
- **现代化原生 GUI 与轻量化托盘**：
  - 支持 **跟随系统 / 深色 / 浅色** 主题切换；
  - Windows 与 Linux 统一复用官方 256×256 Logo 与 Office / Balanced / Turbo 三模式动态托盘图标；
  - Windows 采用纯 Win32 常驻托盘宿主 + 按需拉起 GUI 面板进程，关闭窗口自动释放显存；
  - 单实例互斥锁与全量配置持久化，开机/启动自动读取并恢复配置。

---

## 目录结构

```text
.
├── docs/design/
│   ├── linux-support.md        # Linux 架构、内核子系统、驱动与运维设计文档
│   └── windows-support.md      # Windows 硬件协议、EC/WMI/UEFI 架构设计文档
├── drivers/windows/            # 内置 WHQL 签名 UWACPIDriver 与出厂 ICC 校色文件
├── gui/                        # 官方图标资产 (.ico / .png / .svg) 与 Linux .desktop
├── scripts/
│   ├── windows/
│   │   ├── install.ps1         # Windows 管理员安装 / 卸载脚本
│   │   ├── package.ps1         # Windows Release 离线包构建脚本
│   │   ├── switch-from-oem.ps1 # 官方控制台切换脚本
│   │   └── verify-live-ec.ps1  # 实机 EC 只读/写入验证脚本
│   └── linux/
│       ├── install.sh          # Linux 一键安装与 systemd 部署脚本
│       ├── uninstall.sh        # Linux 一键卸载清理脚本
│       ├── setup-tuxedo-drivers.sh # Ubuntu/Mint DKMS 模具驱动适配脚本
│       └── package.sh          # Linux Release 离线包构建脚本
└── systemd/                    # Linux systemd 服务单元与睡眠恢复钩子
```

---

## 快速安装与使用

### Windows 部署

1. 打包离线安装包（生成 `dist\mechrevo-ctl-windows-x64.zip`）：
   ```powershell
   .\scripts\windows\package.ps1
   ```
2. 双击离线包内的 `install.cmd`（或在管理员 PowerShell 运行 `.\scripts\windows\install.ps1`），自动部署至 `C:\Program Files\MechrevoCtl\`、注册 `MechrevoCtld` 服务并随应用部署 `uninstall.cmd`。
3. 卸载时直接双击运行 `C:\Program Files\MechrevoCtl\uninstall.cmd`（或在管理员 PowerShell 运行 `install.ps1 -Action Uninstall`）。

### Linux 部署

1. 一键编译并安装至系统（`/usr/local/bin` + `systemd` 服务 + 桌面入口与官方 256×256 图标）：
   ```bash
   chmod +x scripts/linux/install.sh
   sudo ./scripts/linux/install.sh
   ```
2. （可选）Ubuntu 24.04 / Linux Mint 22 安装同方模具 DKMS 驱动以解锁电池阈值、键盘背光与强冷：
   ```bash
   sudo ./scripts/linux/setup-tuxedo-drivers.sh
   ```
3. 生成 Linux 离线压缩包（`dist/mechrevo-ctl-linux-<arch>.tar.gz`）：
   ```bash
   ./scripts/linux/package.sh
   ```
4. 一键彻底卸载：
   ```bash
   sudo ./scripts/linux/uninstall.sh
   # 或使用安装时保留的卸载脚本：
   sudo /usr/local/share/mechrevo-ctl/uninstall.sh
   ```

### 常用命令（普通用户执行，无需 sudo / 管理员权限）

```bash
mechrevo-gui                       # 启动控制中心（支持 --minimized 后台驻留托盘）
mechrevo-ctl status                # 查看 CPU/GPU/电池/风扇与当前性能模式
mechrevo-ctl profile turbo         # 切换性能模式 (turbo / balanced / office)
mechrevo-ctl battery 80            # 设置电池充电上限 (50..100)
mechrevo-ctl fan-boost on|off      # 开启/关闭 100% 双风扇强冷
mechrevo-ctl keyboard --brightness 80 # 调节键盘背光亮度
mechrevo-ctl mux hybrid|dgpu|igpu  # [Windows] 切换双显三模 (需重启生效)
mechrevo-ctl refresh [60|165]      # [Windows] 查询或切换主屏刷新率
mechrevo-ctl switch                # [Windows] 查看/切换快捷与硬件设备开关
mechrevo-ctl sysinfo               # [Windows] 按需查看处理器/显卡/内存/SSD 健康信息
mechrevo-ctl color [status|preset|reset|icc] # [Windows] 色彩增强与 ICC 校色管理
```

---

## 设计文档与验证测试

- **Linux 详细架构与内核工程设计**：[docs/design/linux-support.md](docs/design/linux-support.md)
- **Windows 硬件协议与跨平台架构设计**：[docs/design/windows-support.md](docs/design/windows-support.md)

运行全套自动化测试与跨平台编译检查：

```bash
cargo test --locked --all-targets
cargo clippy --locked --all-targets
cargo check --locked --target x86_64-unknown-linux-gnu --all-targets
```
