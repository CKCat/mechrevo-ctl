# Linux 架构与内核工程设计文档（`mechrevo-ctl`）

专为 **机械革命 极光X（MECHREVO JiguangX Series，内部代号 GM6IQ0C，i7-14650HX + RTX 4060）** 及同方/Uniwill GM6 系列模具定制的原生 Rust 工业级控制台设计说明。

本项目基于 Linux 内核设备驱动架构（ACPI, Powercap RAPL, Netlink UEvent, NVML/SMI, LEDS）设计，遵循 Linux 内核低功耗与并发时序安全规范，采用纯 Rust 编写，具备内存安全、零运行时开销、瞬时启动与事件驱动低功耗唤醒特性。

```plantuml
@startuml
skinparam backgroundColor transparent
skinparam componentStyle rectangle

package "用户态 (Userspace)" {
  [桌面用户终端] as UserCLI
  component "mechrevo-ctl (CLI)" as CTL
  component "mechrevo-gui (Native GUI)" as GUI
  component "mechrevo-ctld (Root Daemon)" as Daemon
  database "/var/lib/mechrevo/state.json" as StateFile
  file "/run/mechrevo-ctl.sock" as Socket
}

package "Linux 内核子系统 (Kernel Subsystems)" {
  [Netlink KObject UEvent] as Netlink
  [Powercap RAPL (MSR & MMIO)] as RAPL
  [NVIDIA Driver & nvidia-powerd] as NV
  [ACPI platform_profile] as ACPI
  [LEDS Class (/sys/class/leds)] as LEDS
  [Power Supply Class] as Battery
}

package "硬件平台 (Hardware Layer)" {
  [Intel 14th Gen HX CPU] as CPU
  [NVIDIA RTX 4060 Laptop GPU] as GPU
  [Uniwill EC 芯片 (IT5570)] as EC
  [单区 4 档背光键盘] as KBD
}

UserCLI -down-> CTL : 命令行配置 (无需 sudo)
UserCLI -down-> GUI : 图形化界面交互 (无需 sudo)
CTL -right-> Socket : 发送 JSON IPC 请求
GUI -right-> Socket : 发送 JSON IPC 请求
Socket -down-> Daemon : 1.0s 超时双向通信
Daemon -down-> StateFile : 冷启动自动重放状态

Daemon <-right- Netlink : 零轮询电源/硬件事件唤醒
Daemon -down-> RAPL : $PL2_{new} \ge PL2_{old}$ 双域同步
Daemon -down-> NV : D3cold 零惊醒 + Dynamic Boost
Daemon -down-> ACPI : 切换 EC 温控模式表
Daemon -down-> LEDS : 档位保底映射
Daemon -down-> Battery : 双阈值回滞控制

RAPL -down-> CPU
NV -down-> GPU
ACPI -down-> EC
LEDS -down-> KBD
Battery -down-> EC
@enduml
```

---

## 一、 工业级内核特性

1. **时序安全防倒挂与 RAPL 双域同步 (Anti-Inversion & Dual-Domain MSR/MMIO)**：
   - 升档严格执行 **“先抬 PL2、再提 PL1”**，降档严格执行 **“先压 PL1、再降 PL2”**，杜绝违背物理时序导致内核拒写或 CPU P-Unit 降频锁死。
   - 针对 Intel 14 代 HX 架构同时同步写入 MSR (`intel-rapl`) 与 MMIO (`intel-rapl-mmio`)，击穿 P-Unit $\min(\text{MSR}, \text{MMIO})$ 的 45W 默认限制，释放 105W 狂暴性能。
2. **零轮询能耗友好型守护进程 (Zero-Polling Event-Driven Daemon)**：
   - 利用 Linux 内核 **Netlink KObject UEvent (`NETLINK_KOBJECT_UEVENT`)** 监听硬件中断事件。不插拔电源时进程挂起在 `poll()`，允许 CPU 顺畅进入 Package C8/C10 深层睡眠。
3. **PCIe RTD3 D3cold 零惊醒保护与 Persistence Mode 能耗调度 (Zero-Wakeup Guard & Optimized RTD3 PM)**：
   - 严格校验 PCI 设备 Class Code (`0x03*`)，隔离 NVIDIA HDAudio 伴随功能，仅当 3D 显示核心进入挂起时判定 D3cold。在节能模式下短路返回，严禁执行 `nvidia-smi` 触发 `pm_runtime_get_sync()` 引起 15W~30W 功率震荡。
   - 仅在 **Turbo 满血狂暴模式** 激活 NVIDIA Persistence Mode (`-pm 1`)；在 **Balanced 日常平衡模式** 与 **Office 办公模式** 下保持禁用，允许独显在无 3D/CUDA 负载时自然进入 PCIe RTD3 D3cold 深度断电休眠（0W 空载功耗）。
4. **Intel CPU EPP 调频策略协同 (HWP Energy Performance Preference Sync)**：
   - 切换模式时自动同步 `/sys/devices/system/cpu/cpufreq/policy*/energy_performance_preference`。Turbo 模式激活 `performance`；Office 模式锁定 `power` 引导核心沉入深睡。
5. **安全跨电源域休眠唤醒重放与双轨电源感知 (Dual-Rail Supply & Resume Hook)**：
   - 适配 DC 圆口适配器 (`Mains`) 与 100W/140W USB Type-C PD 充电器 (`USB_PD`) 双轨供电接入探测。
   - 配套 `systemd-sleep` 唤醒钩子（`/usr/lib/systemd/system-sleep/mechrevo-ctl-resume.sh`）。合盖休眠唤醒时重验真实物理供电状态，拔电唤醒强制回落至 Office 节能模式，并重放电池养护阈值、键盘背光、EC 开关等持久化配置（电池模式下自动抑制 `fan_boost = true`）。
6. **双轨驱动生态电池养护与防损坏 (Mainline & Tuxedo DKMS Dual-Track Battery Conservation)**：
   - 同时支持 Linux 6.19+ 主线 `uniwill-laptop` 驱动标准接口（严格维护 `start_threshold < end_threshold` 回滞时序防 `-EINVAL`）与 `tuxedo-drivers` DKMS 接口（双向映射 `stationary` 80% / `balanced` 90% / `high_capacity` 100%）。
7. **NVIDIA Dynamic Boost 140W 算力解锁与服务协同**：
   - 联动激活系统级 `nvidia-powerd.service` 守护进程，跨 CPU 与 GPU 动态调度 25W 热功耗预算，释放 RTX 4060 满血 140W 算力。
8. **发行版桌面服务互斥治理 (`power-profiles-daemon` Conflict Mitigation)**：
   - systemd 显式声明 `Conflicts=power-profiles-daemon.service`，安装脚本自动停用并屏蔽 PPD，杜绝 ACPI `platform_profile` 状态撕裂。
9. **无特权安全 IPC 架构与 PLATYPUS 安全穿透 (`CVE-2020-8694`)**：
   - 守护进程以 root 运行并通过 `/run/mechrevo-ctl.sock` 通信，普通桌面用户**无需输入 sudo 密码**即可调节硬件；`mechrevo-ctl status` 优先走 IPC 透传，规避内核收紧 RAPL `0600` 权限导致的非 root 状态查询被拒问题。

---

## 二、 硬件兼容性与模具自检

本架构面向清华同方 / 智微 (Uniwill) GM6 模具：

- **主适配机型**：机械革命 极光X (GM6IQ0C，i7-14650HX + RTX 4060)
- **同模具兼容机型**：机械革命 极光/耀世系列（GM6 系列模具，如 GM6PX0X、GM6PX7X 等）及其他搭载 `ACPI\INOU0000` 平台总线的 Uniwill 模具机型。

```bash
# 1. 确认主板机型标识 (预期输出 GM6IQ0C 或 GM6 系列)
cat /sys/class/dmi/id/product_name

# 2. 确认 Uniwill ACPI 模具总线设备 (预期包含 INOU0000:00)
ls /sys/bus/platform/devices/ | grep -i INOU
```

---

## 三、 驱动生态与内核参数实践

### 1. 推荐驱动生态 (`tuxedo-drivers`)

同方/Uniwill 模具在 Linux 下依赖专有驱动激活高级 EC 节点：
- **核心价值**：激活**电池充电阈值 (`battery`)**、**键盘背光 (`keyboard`)** 与 **双风扇 100% 强冷 (`fan-boost`)**。
- **主线驱动对比**：Linux 6.19+ 主线内置 `uniwill-laptop`，但在未入白名单机型上受安全策略（CVE-2026-64143）限制锁死电池阈值写权限。

```bash
# Ubuntu 24.04/26.04 LTS / Linux Mint 22/27+（自动探测 noble/resolute 源、解除 DMI 白名单并注入 fan_boost 与 GM6IQ0C EC 开关）
sudo ./scripts/linux/setup-tuxedo-drivers.sh

# Arch Linux (AUR)
yay -S tuxedo-drivers-dkms

# Fedora (Copr)
sudo dnf copr enable kylegospo/tuxedo-drivers
sudo dnf install -y tuxedo-drivers
```

> 专属驱动配置脚本 [scripts/linux/setup-tuxedo-drivers.sh](../../scripts/linux/setup-tuxedo-drivers.sh) 自动完成：
> 1. 导入 TUXEDO 官方 APT 签名公钥并自动识别发行版代号（如 Linux Mint 27 -> `resolute`）；
> 2. 解除源码中的 `tuxedo_is_compatible()` DMI 品牌白名单拦截；
> 3. 向 `uniwill_keyboard.h` 注入 `fan_boost` 硬件节点（EC RAM `0x0751`），并为 `GM6IQ0C` 解锁 `ac_auto_boot` 与 `usb_powershare`；
> 4. 为当前系统所有内核构建 DKMS 模块，锁定软件包（`apt-mark hold tuxedo-drivers`）并写入 `/etc/kernel/postinst.d/zz-mechrevo-dkms` 自动同步钩子。

### 1.1 跨平台功能 Linux 原生适配（Mint 27 / Kernel 7.0+）

- **UEFI 双显三模 (`mux`)**：通过 `/sys/firmware/efi/efivars/UniWillVariable-9f33f85c-13ca-4fd1-9c4a-96217722c593` 安全读写（自动保留 4 字节属性头、解除/恢复 `FS_IMMUTABLE_FL` 并执行首次出厂备份）。
- **屏幕刷新率与色彩 (`refresh` / `color`)**：X11 下基于 `xrandr` 枚举/切换主屏刷新率与调节色温/伽马/亮度；基于 `colormgr` 发现、挂载与清除 `.icm`/`.icc` 校色文件（安装脚本自动部署出厂校色文件至 `/usr/local/share/mechrevo-ctl/icc/`）。
- **设备与快捷开关 (`switch`)**：基于 `/sys/class/rfkill` 控制 WiFi/蓝牙，基于 `xset`/`numlockx` 查询/切换 NumLock，并在加载 `tuxedo_keyboard` 后联动 `fn_lock`、`ac_auto_boot` 与 `usb_powershare`。
- **硬件信息与 NVMe SMART (`sysinfo`)**：按需采集 `/proc/cpuinfo`、`/proc/meminfo`、`lspci -mm`、`nvidia-smi` 频率（遵循 D3cold 零惊醒保护）以及 `/dev/nvme*` Admin Log Page 0x02 SMART 计数。
- **桌面体验**：支持 Cinnamon/XApp portal 深色主题探测（`org.x.apps.portal`）、`ksni` 托盘隐藏时直连异步工作线程以及 Unix 域套接字单实例唤醒。

### 2. 推荐内核启动引导参数 (GRUB)

编辑 `/etc/default/grub` 在 `GRUB_CMDLINE_LINUX_DEFAULT` 追加：

```bash
GRUB_CMDLINE_LINUX_DEFAULT="quiet splash acpi.ec_no_wakeup=1 i8042.nomux=1"
```

- `acpi.ec_no_wakeup=1`：防止合盖休眠后被 EC 假中断误唤醒；
- `i8042.nomux=1`：保障休眠唤醒后 PS/2 键盘与触控板正常响应。

### 3. 声卡音频与麦克风适配 (Conexant/Senary SN6140 / `0x14f11f87`)

主流现代内核（Linux 6.8+）已内置 `snd_hda_codec_conexant`；如遇哑音或麦克风无输入，确认已安装 `sof-firmware` 与 `alsa-utils` 并升级至较新稳定内核。

---

## 四、 技术细节与固件说明

### 1. 关于 `[-] ACPI Platform Profile: Not available in kernel`

- **设计事实**：`/sys/firmware/acpi/platform_profile` 并非所有 Uniwill 固件出厂均实现通用 WMI 接口。当该节点缺失时，`mechrevo-ctl` 直接通过 Intel RAPL（MSR `0x610` + MMIO）与 HWP EPP 策略完成原生功耗释放；若同时安装 `tuxedo-drivers`，可再叠加 EC 强冷与温控节点。

### 2. 关于电池养护阈值与 EC `0x087F`

- 配置会持久化到 `/var/lib/mechrevo/state.json`，冷启动及休眠唤醒时自动恢复。
- 部分出厂批次固件中 EC 上限持久锁寄存器 (`0x087F`) 初始未激活，若纯 Linux 下首次设置仍充至 100%，可在 BIOS 或 Windows 控制中心启用一次充电养护以完成 EC 初始化。

### 3. 桌面图标与托盘图标集成

- 桌面启动器（`/usr/share/applications/mechrevo-control-center.desktop`）与系统图标（`/usr/share/icons/hicolor/256x256/apps/mechrevo-control-center.png`）复用与 Windows 一致的官方 256×256 图标。
- `mechrevo-gui` 内部通过 StatusNotifierItem (`ksni`) `icon_pixmap`（ARGB32 网络字节序）动态切换官方 Office / Balanced / Turbo 三模式托盘图标，并设置桌面窗口图标与侧栏品牌 Logo。

---

## 五、 系统部署结构与运维

### 部署目录与脚本 (`scripts/linux/`)

- [scripts/linux/install.sh](../../scripts/linux/install.sh)：构建（或复用预编译产物）并部署二进制、桌面图标、XDG 开机自启、`mechrevo-ctl.service`、`systemd-sleep` 钩子、NVIDIA RTD3 配置、RAPL udev 规则与 `/usr/local/share/mechrevo-ctl/uninstall.sh`。
- [scripts/linux/package.sh](../../scripts/linux/package.sh)：生成可离线分发的 `dist/mechrevo-ctl-linux-<arch>.tar.gz`。
- [scripts/linux/setup-tuxedo-drivers.sh](../../scripts/linux/setup-tuxedo-drivers.sh)：自动配置 DKMS 模具驱动。
- [scripts/linux/uninstall.sh](../../scripts/linux/uninstall.sh)：停止服务、移除所有系统集成组件并解除对 `power-profiles-daemon.service` 的屏蔽。

### 常用运维命令

```bash
systemctl status mechrevo-ctl.service
journalctl -u mechrevo-ctl.service -f
sudo systemctl restart mechrevo-ctl.service
```
