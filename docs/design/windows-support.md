# Windows 跨平台支持与硬件协议架构设计（`mechrevo-ctl`）

## 1. 决策摘要

- **推荐方案** `[决策]`：保持模块化单体架构，在现有仓库内抽象 `HardwareBackend` 与 `IpcTransport` trait，隔离 `linux` 与 `windows` 后端，复用 `PowerProfile` 策略引擎与 `egui` 原生界面（被否方案：新建独立 Windows 仓库，会导致策略状态机与 UI 双份维护）。
- **驱动策略** `[决策]`：零自研内核驱动，零官方用户态 DLL，直接复用系统自带 `wmiacpi.sys`（`root\WMI`）与本机已通过 WHQL 签名的 `UWACPIDriver.sys`（55.76 KB，`\\.\ACPIDriver`），其余能力直调 Win32/UEFI/NVML 原生 API。
- **量化目标**：Release 产物 `< 8 MB`（较官方 ~330 MB 缩减 >97%），常驻内存 `< 30 MB`（空闲托盘 `< 20 MB`，较官方 ~350 MB 缩减 >90%），Named Pipe 本地 IPC P95 `< 50 ms`，空闲 CPU 占用 `< 0.5%`，Linux 现有功能与单测 100% 零回归。
- **主要风险**：官方 `GCUBridge` 与自研服务同时写 EC 会引发竞争；UEFI `NVRAM_STRUCT` 字段偏移与部分键盘背光寄存器需实机只读校验。
- **待用户拍板**：(1) 确认协议与零 DLL 复用架构；(2) Windows 二进制形态（沿用三二进制或合并为单 exe 多子命令）；(3) 批准新增 Windows 条件依赖并先执行 Phase 0 只读探针。

---

## 2. 背景与本机取证

### 2.1 目标机型与硬件特性

- `[事实]` 本机硬件标识：`MECHREVO JiguangX Series GM6IQ0C`（主板 `MECHREVO GM6IQ0C`，Intel Core i7-14650HX + NVIDIA GeForce RTX 4060 Laptop GPU），来源：本机 WMI `Win32_ComputerSystemProduct` 与 `Win32_BaseBoard` 实测。
- `[事实]` 注册表 `HKLM\SOFTWARE\OEM\GamingCenter2` 特征位实测：
  - `ProjectID = 16`，`BIOS_PROJECT_ID = IDC`，`CustomizeTarget = 17`，`BridgeType = 0`。
  - `ItemSupport`：`RamFan1p5Support = 1`、`DGpuDirectConnectionSupport = 1`、`AcRecoverySwitchBiosSupport = 0`、`AcRecoverySwitchSupport = 1`、`FanSettingsSupport = 1`、`OcSettingsSupport = 1`、`TurboModeSupport = 1`、`NumPadSupport = 1`、`KeyboardSupport = 1`、`KeyboardType = 1`、`ColorCalibrationSupport = 1`、`IsAMDPlatform = 0`、`IsNvGpu = 1`、`APVersionCheck = 23`。
  - `Support`：`SingleColorKeyboardDetection = 0`、`SingleColorKeyboard = 0`、`LightBar = 0`、`RGBLB = 255`。
  - `MySetting`：`ECWebCamSwitch = 1`。

### 2.2 官方控制台体量与可复用驱动基线

- `[事实]` 官方控制台（`ControlCenter3_5.17.51.14_x64__h329z55cwnj8g` + `GCUService.exe v1.0.2.70` + `GCUBridge.exe v1.0.1.10`）实测占用：
  - 磁盘空间：OEM 目录 `263.92 MB` + UWP 目录 `65.55 MB` = `329.47 MB`。
  - 内存占用：4 个常驻进程合计约 `350 MB`（`GamingCenter3_Cross.exe` ~148 MB、`GCUService.exe` ~103 MB、`GCUBridge.exe` ~60 MB、`OSDTpDetect.exe` ~39 MB），且实测 `BIOS_OTA.exe` 易卡死未响应。
- `[事实]` 可直接复用的内核驱动：
  - `C:\WINDOWS\system32\drivers\wmiacpi.sys`（Windows 内置，0 KB）：向 `root\WMI` 暴露 `AcpiTest_MULong` 与 `AcpiTest_EventULong`。
  - `C:\WINDOWS\system32\drivers\UWACPIDriver.sys`（`oem42.inf`，v11.2.18.347，WHQL `IsSigned = True`，绑定 `ACPI\INOU0000\0`，设备符号链接 `\DosDevices\ACPIDriver`）：OEM 目录驱动包仅 `55.76 KB`，支持 Secure Boot 与 Windows 内核隔离（HVCI）。官方 `UniwillService\uninstall.bat` 仅停止并删除 `GCUBridge` 服务，不会卸载该驱动。
- `[事实]` 当前 Rust 仓库基线问题：在 Windows MSVC 工具链执行 `cargo check --locked --all-targets` 失败（退出码 `101`），原因是 `src/gui/worker.rs:158` 无条件引用 `std::os::unix::net::UnixStream`。

---

## 3. 逆向验证的底层硬件协议规范

> 以下协议均通过对 `GCUService.exe`（v1.0.2.70，`dnSpy.Console.exe` 只读反编译）以及 `UWACPIDriver.sys`、`UEFI_Firmware.dll`（IDA Pro 9.5 Hex-Rays 只读反编译）交叉核验获得。

### 3.1 通道 1：`UWACPIDriver.sys`（`\\.\ACPIDriver`）DeviceIoControl

- `[事实]` 来源：`MyECIO.AcpiCtrl` 与 `UWACPIDriver.sys` 分发函数（`0x140002870`、`0x140002130`、`0x1400025B8`、`0x140002370`）。
- `[事实]` 设备句柄打开方式：`CreateFileW(r"\\.\ACPIDriver", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, OPEN_EXISTING)`（需管理员 / `LocalSystem` 权限）。

| 功能 | IOCTL 编码 | 输入缓冲区（小端） | 输出缓冲区 | 内核 ACPI 动作 |
| :--- | :--- | :--- | :--- | :--- |
| **读 EC RAM** | `0x9C40A488` (`IOCTL_GPD_ACPI_ECREAD`) | `[addr: u32]`（4 字节） | `u32`（4 字节），取 `out & 0xFF` | 调用 ACPI 方法 `ECRR` |
| **写 EC RAM** | `0x9C40A48C` (`IOCTL_GPD_ACPI_ECWRITE`) | `[addr: u32, val: u32]`（8 字节） | `u32`（4 字节） | 调用 ACPI 方法 `ECRW` |
| **读 SMAPCTable** | `0x9C40A500` (`IOCTL_GPD_ACPI_SMAPCTABLE`) | `[0xBB_u8, offset_u8]`（2 字节，`offset` `0..12`） | `[u8; 4]`，取 `out[0]` | 调用 ACPI 方法 `SMRW` |
| **写 SMAPCTable** | `0x9C40A500` (`IOCTL_GPD_ACPI_SMAPCTABLE`) | `[0xAA_u8, payload...]` | `[u8; 4]` | 调用 ACPI 方法 `SMRW` |

- `[事实]` `Utility.SMAPCTABLE_STRUCT` 字节布局（共 9 个有效字节字段，总读长 12 字节）：
  `[0]=PL1, [1]=PL2, [2]=PL4, [3]=TccOffset, [4]=ConfigurableTGP, [5]=DynamicBoost, [6]=TargetTemperature, [7]=DefaultTGP, [8]=DynamicBoostCpuTdp`。
  本机注册表实测默认表：`PL1=140, PL2=165, PL4=250, TccOffset=5, ConfigurableTGP=0, DynamicBoost=25, DefaultTGP=115`。
- `[事实]` 并发与时序保护：`AcpiCtrl` 使用全局互斥锁串行化所有 EC IOCTL，每次读写后固定 `Thread.Sleep(10)`（10ms 间隔），避免嵌入式控制器总线拥塞。

### 3.2 通道 2：`wmiacpi.sys`（`root\WMI` → `AcpiTest_MULong` & `AcpiTest_EventULong`）

- `[事实]` 来源：`MyControlCenter.WMIEC` 与本机 `root\WMI` 类定义。WMI 对象路径：`AcpiTest_MULong.InstanceName='ACPI\PNP0C14\1_1'`（需 `LocalSystem`/管理员权限）。
- `[事实]` 方法 `GetSetULong(Data: u64) -> Return: u32` 参数打包规则：
  - **读 EC RAM**：`Data = (1u64 << 40) | (addr as u64)`（即 `0x0000_0100_0000_0000 + addr`），返回值低 8 位为字节值。
  - **写 EC RAM**：`Data = ((value as u64) << 16) | (addr as u64)`。
  - **iGPU-only 硬件开关**：
    - 开启：`0x0000_0300_0000_0001`（前需确认 NVIDIA HD Audio 设备状态就绪）
    - 关闭：`0x0000_0300_0000_0000`
    - 查询状态：`0x0000_0300_0000_0002`（返回 `0x55` 表示就绪/支持）
    - 查询支持：`0x0000_0300_0000_0003`
  - **读取 EC TjMax**：`0x0000_0400_0000_0000`。
- `[事实]` 辅助 WMI 方法：`SMRW(Data: u64)`（`cmd | (value << 8)`）与 `GetSetULong2(Data: u64)`（`cmd=12` 读 / `cmd=13` 写 `SMAPCTable`）。
- `[事实]` 硬件快捷键事件监听（WMI 事件查询 `SELECT * FROM AcpiTest_EventULong`，事件字段 `ULong`）：
  - `0xA7` (167)：强冷状态变更（`OSD_FANBOOST_UPDATE`）
  - `0xB0` (176)：机身性能模式切换键（`OSD_FanModeSwitch`）
  - `0xC7` (199)：AC 适配器插拔 / PD 告警（`TimAP_AC_Chg`）
  - `0xB3` / `0xB4` (179/180)：键盘背光亮度/电源切换
  - `0x40` / `0x41` (64/65)：Win 键锁定/解锁
  - `0xB8` (184)：Fn 锁定切换
  - `0xC3` / `0xC4` (195/196)：合盖/开盖事件（`TimAP_LidClose` / `TimAP_LidOpen`）
  - `0xCF` (207)：摄像头物理开关事件（`TimAP_NotifyEShutter`）

### 3.3 通道 3：UEFI NVRAM（双显三模 MUX 等固件变量）

- `[事实]` 来源：IDA Pro 9.5 反编译 `UEFI_Firmware.dll`（`ReadUefi` @ `0x180001070`，`WriteUefi` @ `0x1800010C0`）与 `MyControlCenter.RWBiosVariable`、`MyControlCenter.NVRAM_STRUCT`、`MyControlCenter.MySettingManager`。
- `[事实]` Win32 API 与变量标识：
  - 权限提升：通过 `OpenProcessToken` + `LookupPrivilegeValueW` + `AdjustTokenPrivileges` 启用 `SeSystemEnvironmentPrivilege`（读写 UEFI 变量仅需该特权）。
  - 读取：`GetFirmwareEnvironmentVariableW("UniWillVariable", "{9f33f85c-13ca-4fd1-9c4a-96217722c593}", buf, 512)`
  - 写入：`SetFirmwareEnvironmentVariableW("UniWillVariable", "{9f33f85c-13ca-4fd1-9c4a-96217722c593}", buf, len)`
- `[事实]` 必须执行 **Read-Modify-Write** 整块缓冲区写回，严禁从零构造覆写。
- `[事实]` 双显三模 `OemDisplayMode` 取值（`MySettingManager.UserSetDGgpuDirectConnectionSwitch`）：
  - **Intel 平台（本机 `GM6IQ0C`）**：`1` = 核显模式（`Intel_iGPU_only`），`2` = 独显直连（`Intel_dGPU_only`），`4` = 混合输出（`Intel_Dynamic`）。修改后需重启系统生效。
  - **AMD 平台**：`0` = 混合输出（`AMD_MSHybrid`），`1` = 独显直连（`AMD_dGPU_only`），`2` = 核显模式（`AMD_iGPU_only`）。
- `[事实]` **Phase 0 实机定案（`GM6IQ0C` 管理员探针）**：`UniWillVariable` 实测总长度为 **180 字节**（写回时必须严格保留读取长度 `raw.len()`）。.NET `Sequential` 对齐偏移完全吻合：`OemBoardSsid=0x139A1D05`（`0x0000..0x0003`）、`ProjectID=16`（`0x0006`）、`PowerMode=2`（`0x002F`）、`APVersionCheck=23`（`0x0043`）、`ApExistFlag=1`（`0x005D`）、`ApUseFlag=1`（`0x0061`）、`OemDisplayMode=4` 混合输出（`0x0062`）、`FnKeyStatus=0`（`0x0067`）、`AudioCodecID=0x14F11F87`（`0x0068..0x006B`，Conexant/Senary SN6140）。

### 3.4 完整 EC RAM 寄存器映射表（`GM6IQ0C` / `RamFan1p5`）

- `[事实]` 来源：`Define.ECSpec`、`MyFanManager_RamFan1p5`、`BatteryProtection2`、`MySettingManager`、`FanInfo`、`GpuFeatures`。

| 功能域 | EC 地址 | 位域 / 编码规则 | 来源与说明 |
| :--- | :--- | :--- | :--- |
| **性能模式与强冷** | `0x0751` (1873) | 性能模式：`0x00`=Balanced、`0xA0`=Office、`0x10`=Turbo；Custom 模式为 `0x00`（普通）或 `0x10`（超频）配合 `0x0726` bit7=`1`。**强冷 FanBoost**：bit6 (`0x40`) 置 1 开启、清 0 关闭 | `SetFanMode` / `SetFanBoost`（与 Linux 现注 `0x0751 & 0x40` 一致） |
| **自定义模式标志** | `0x0726` (1830) | bit7 (`0x80`)：`1`=启用 Custom 模式，其它模式清 0 | `SetFanMode` |
| **模式灯/保护/静音** | `0x07A5` (1957) | bits `[1:0]` 电源灯（Office=`0`, Balanced=`1`, Turbo=`2`）；bit2=`0x04` FanQuietMode；bit3=`0x08` 只读风扇安全保护标志；bit4=`0x10` OverBoost；bit7=`0x80` PowerStatus | `SetPowerLedStatus` / `SetFanQuietModeEnable` / `GetFanSafetyProtectStatus` |
| **CPU 自定义功耗限额** | `0x0783`..`0x0785` (1923..1925) | `0x0783`=PL1(W)、`0x0784`=PL2(W)、`0x0785`=PL4(W)（`u8`）。仅 Custom 模式写设定值，非 Custom 模式写 `0` 由 EC 默认表接管 | `SetPL1Value` / `SetPL2Value` / `SetPL4Value` |
| **CPU TCC & 风扇起转** | `0x0786` (1926)<br>`0x0787` (1927) | `0x0786`：`val \| 0x80`（关闭写 `0`）<br>`0x0787`：`(rpm / 100) \| 0x80`（关闭写 `0`） | `SetCpuTccOffset` / `SetFanSwitchSpeed` |
| **GPU TGP & Dynamic Boost** | `0x0743`..`0x0746` (1859..1862) | `0x0743`：bit0 (`0x01`) DB FunCtrl、bit1 (`0x02`) DB Enable、bit2 (`0x04`) cTGP FunCtrl；`0x0744`=cTGP 增量（`target - DefaultTGP`）；`0x0745`=TPP Target；`0x0746`=DB Max | `GpuFeatures` |
| **GPU D-State** | `0x078B` (1931) | bits `[2:0]` 写入 D-state | `SetGPUdstate` |
| **自定义风扇曲线** | `0x0F00`..`0x0FE0` | `RamFan2_ECSpec` 5 段温控升/降阈值与 PWM 占空比 | `Define.RamFan2_ECSpec` |
| **双风扇转速与占空比** | `0x0464`/`0x0465` (1124/1125)<br>`0x046C`/`0x046B` (1132/1131)<br>`0x075B`/`0x075C` (1883/1884) | CPU RPM = `(R[0x0464] << 8) \| R[0x0465]`<br>GPU RPM = `(R[0x046C] << 8) \| R[0x046B]`（注意高低字节地址顺序）<br>Duty % = `R[0x075B] / 2`、`R[0x075C] / 2` | `MyControlCenter.FanInfo` |
| **电池健康三档** | `0x07A6` (1958) | bits `[5:4]`：`00` (`0x00`)=长效/满电、`01` (`0x10`)=平衡 (~90%)、`10` (`0x20`)=工作站 (~80%) | `BatteryProtection2.SetHealthProtection*` |
| **电池自定义充停阈值** | `0x07B9` (1977)<br>`0x07D0` (2000) | `0x07B9` bits `[6:0]`=充电上限（`0`=100%，保留 bit7）<br>`0x07D0` bits `[6:0]`=充电下限（`1..=95`，保留 bit7） | `BatteryProtection2.SetBatteryChargingLimit_*` |
| **Win 键锁定** | `0x0768` (1896) 读<br>`0x0767` (1895) 写 | 读 `0x0768` bit0（`1`=已锁，`0`=解锁）；状态与目标不符时向 `0x0767` bit0 写 `1` 触发翻转（pulse trigger） | `MySettingManager.SetWinKey` / `WinKeyLock_Trigger` |
| **关机 USB 供电** | `0x0767` (1895) | bit4 (`0x10`)：`1`=开启，`0`=关闭 | `USB_Charger_ON` / `USB_Charger_OFF` |
| **Fn 键锁定** | `0x074E` (1870) | bit4 (`0x10`)：`1`=锁定，`0`=解锁（同时写 `UniWillVariable.FnKeyStatus`） | `MySettingManager.SetFnKey` |
| **来电自动开机** | `0x0726` (1830) | bit3 (`0x08`)：`1`=开启，`0`=关闭（本机 `AcRecoverySwitchBiosSupport=0` 时走此 EC 位；若 BIOS 支持则写 `UniWillVariable.ACRecoveryStatus`） | `MySettingManager` Line 1976 |
| **触摸板开关** | `0x07A6` (1958) | bit6 (`0x40`)：`0`=开启触摸板，`1`=禁用触摸板（可辅以 HID/PnP 开关） | `TouchpadToggle_ON` / `TouchpadToggle_OFF` |
| **摄像头 E-Shutter** | `0x0727` (1831) | 保持高/低其余位（`& 0xE7`），写 `0x18` (24) 触发切换；辅以 `cfgmgr32.dll` PnP 设备启停 | `MySettingManager` Line 3418 |

- `[事实]` **键盘背光控制通道（Phase 0 实机 + `GCUService.exe` 反编译交叉确认）**：本机无 ITE `VID_048D` USB HID 键盘，实际走 `SingleZone` EC RAM 协议：`0x0766` bit2 (`0x04`) 为 EC 单区背光能力标志（实机 `0x97`）；亮度与电源开关位于 `0x078C`（`ADDR_SINGLEKBL_ENABLE`，bit1 `0x02`=关闭位，bit4 `0x10`=应用位，bits `[7:5]`=`0..=4` 五档亮度；实机 `0x62` 表示关闭或预设 3 档）；静态 RGB 颜色位于 `0x0769..0x076B`（`0..=50` 刻度，实机 `R=0, G=50, B=50`）配合 `0x0767` bit5 (`0x20`, `RGBKeybaord_Trigger`) 锁存；`0x1800..0x180F` 实测全为 `0xFF`（未映射）。

### 3.5 Windows 原生系统 API 对接表

| 模块 | 原生系统 API / 接口 | 备注 |
| :--- | :--- | :--- |
| **Windows 电源叠加策略** | `powrprof.dll` `PowerSetActiveOverlayScheme` | `[事实]` `PowerPlanSetting.cs`：Office=`{961cc777-2547-4f9d-8174-7d86181b8a7a}`、Balanced=`{3af9b8d9-7c97-431d-ad78-34a8bfea439f}`、Turbo=`{ded574b5-45a0-4f42-8737-46345c09c238}` |
| **GPU 遥测与频率** | 动态加载系统自带 `nvml.dll`（`libloading`）或回退 `nvidia-smi.exe` | 读取名称、温度、功耗/TGP、核心频率、显存频率；仅 Turbo 按需启用状态策略 |
| **电池物理状态** | `GetSystemPowerStatus` + `root\WMI` (`BatteryStaticData`, `BatteryFullChargedCapacity`, `BatteryCycleCount`, `BatteryStatus`) | 读取电量、充电功率、设计/满充容量损耗率、循环次数 |
| **屏幕刷新率与 DC 降刷** | `user32.dll` `EnumDisplaySettingsW` / `ChangeDisplaySettingsExW` | 枚举内屏支持刷新率并在切入电池模式时自动切换低刷 |
| **数字键盘锁定** | `user32.dll` `GetKeyState(VK_NUMLOCK)` + `SendInput` | 对应截图"数字键盘锁定"开关 |
| **WiFi / 蓝牙 / 摄像头** | WinRT `Windows.Devices.Radios.Radio` + `cfgmgr32.dll` (`CM_Disable_DevNode`/`CM_Enable_DevNode`) | 替代官方调用 PowerShell 子进程的做法 |
| **系统信息（按需查询）** | `GlobalMemoryStatusEx`、CPU 拓扑、`DeviceIoControl(IOCTL_STORAGE_QUERY_PROPERTY)` | 直读 NVMe SMART 健康日志（通电次数、通电小时数），按需触发，零后台轮询 |
| **显示色彩与 ICC（Phase 3）** | `Magnification.dll` (`MagSetFullscreenColorEffect`)、`gdi32.dll` (`SetDeviceGammaRamp`)、`Mscms.dll` | 卸载官方软件前保留原厂 `.icm` 校色文件 |

---

## 4. 跨平台模块化单体架构设计

### 4.1 模块划分与目录结构

`[决策]` 保持单仓库模块化单体，不破坏现有 Linux 目录与公开库接口的语义，将硬件与通信抽象为平台无关边界：

```text
src/
├── lib.rs                      # 导出公共模块与跨平台类型
├── config.rs                   # 复用：PowerProfile 预设与扩展字段
├── error.rs                    # 复用：扩展 Windows/WMI/UEFI 错误语义
├── hal.rs                      # Linux 保留 SysfsContext（#[cfg(unix)] 或跨平台 Mock 测试保留）
├── backend/
│   ├── mod.rs                  # 新增：HardwareBackend trait 与跨平台 DTO（SystemInfoReport 等）
│   ├── linux/                  # 将现有 src/core/{cpu,gpu,battery,keyboard,platform} 适配实现 HardwareBackend
│   └── windows/
│       ├── mod.rs              # WindowsBackend 实现 HardwareBackend
│       ├── ec_transport.rs     # UwAcpiDriver IOCTL 主通道 + WmiEc 回退 + 全局锁/10ms 节流
│       ├── uefi.rs             # UniWillVariable Read-Modify-Write（SeSystemEnvironmentPrivilege）
│       ├── power.rs            # powrprof 叠加方案与电源状态
│       ├── gpu.rs              # nvml.dll 动态加载 + nvidia-smi 回退
│       ├── display.rs          # 刷新率枚举/切换、MUX 模式查询与设置
│       ├── devices.rs          # WiFi/蓝牙/摄像头/触摸板开关
│       ├── sysinfo.rs          # 内存、CPU、NVMe SMART 按需查询
│       └── wmi_events.rs       # AcpiTest_EventULong 快捷键与电源事件订阅
├── ipc/
│   ├── mod.rs                  # 抽象 IpcClient / IpcServer（JSON 协议不变，增量扩充 Windows 动作）
│   ├── unix.rs                 # /run/mechrevo-ctl.sock（现有逻辑迁移）
│   └── windows.rs              # Named Pipe \\.\pipe\mechrevo-ctl（带 DACL：SYSTEM 完全控制 + Users 读写）
├── daemon.rs                   # 平台无关状态机（Ac 状态响应、模式锁定、状态持久化）
├── bin/
│   ├── ctl.rs                  # CLI（含 Phase 0 probe 只读探针子命令）
│   ├── ctld.rs                 # Linux: Netlink+poll；Windows: windows-service SCM + PowerEvent + WMI Event
│   └── gui.rs                  # 原生桌面端入口
└── gui/
    ├── app.rs / worker.rs      # 通过 ipc::send_request 通信，消除 UnixStream 硬编码
    ├── tray.rs                 # #[cfg(target_os = "linux")] ksni；#[cfg(windows)] tray-icon + muda
    ├── fonts.rs                # Windows 增加 %WINDIR%\Fonts\msyh.ttc / simhei.ttf 探测
    └── autostart.rs            # Windows 写入 HKCU\Software\Microsoft\Windows\CurrentVersion\Run
```

### 4.2 关键机制设计

1. **EC 双通道与互斥安全** `[决策]`：
   - 写操作与读操作均经由 `EcTransport` 统一加 `Mutex` 串行化，每次操作强制 ≥10ms 节流。
   - 主通道使用 `\\.\ACPIDriver`（`DeviceIoControl` 纳秒级无 COM 开销）；若未安装 `UWACPIDriver.sys`，自动回退至 `root\WMI` `AcpiTest_MULong::GetSetULong`。
   - **冲突门禁**：`mechrevo-ctld`（Windows Service）启动时检测官方服务 `GCUBridge` 是否处于 `Running` 状态；若仍在运行则拒绝启动并记录错误日志，严禁双后台同时写 EC。
2. **IPC 安全与无 UAC 体验** `[决策]`：
   - 后台服务以 `LocalSystem` 运行，创建 Named Pipe `\\.\pipe\mechrevo-ctl` 时显式设置安全描述符（SDDL：`D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;AU)`，允许已认证本地用户读写该管道，但不开放远程网络访问 `PIPE_REJECT_REMOTE_CLIENTS`）。
   - 普通桌面用户的 `mechrevo-gui.exe` 与 `mechrevo-ctl.exe` **无需弹出 UAC** 即可实时切换性能模式、强冷、电池养护与查看遥测。
3. **Zero-CPU Idle 事件驱动** `[决策]`：
   - 后台服务不轮询电池或电源状态：通过 `windows-service` 注册 `SERVICE_CONTROL_POWEREVENT`（监听 AC/DC 切换、现代待机/休眠唤醒 `PBT_APMRESUMEAUTOMATIC`）以及 `WMI` `AcpiTest_EventULong` 事件订阅（监听物理模式键、强冷键、Fn/Win 锁键）。
   - 休眠唤醒后执行与 Linux 版一致的自愈重放：重新探测 AC/DC 状态、应用锁定模式或降级 Office、重放电池养护阈值。
   - 持久化状态文件位于 `%ProgramData%\mechrevo\state.json`（匹配 Linux `/var/lib/mechrevo/state.json`）。
4. **Release 体积优化与二进制形态（待用户二选一）** `[决策]`：
   - **方案 A（推荐，沿用现有 3 个二进制）**：`mechrevo-ctld.exe`（服务）、`mechrevo-ctl.exe`（CLI）、`mechrevo-gui.exe`（GUI + 托盘），与 Linux 端构建脚本与文档心智 100% 一致，互不干扰。
   - **方案 B（单 exe 合并）**：单一 `mechrevo.exe` 通过子命令区分 `--service` / `gui` / CLI，磁盘占用再省 ~1–2 MB。
   - `Cargo.toml` 增加 `[profile.release]`：`lto = true`、`codegen-units = 1`、`opt-level = "z"`、`strip = true`、`panic = "abort"`。

### 4.3 切换与保留资产方案（脱离官方控制台）

1. 开发与 Phase 0 期间：**不停止** `GCUBridge`，仅运行只读探针核对数据。
2. 正式切换时提供 PowerShell 切换脚本（`scripts/windows/switch-from-oem.ps1`）：
   - 备份原厂校色文件（`C:\Program Files\OEM\机械革命电竞控制台\UniwillService\MyControlCenter\ICCProfile\*.icm`）及驱动包（`UWACPIDriver\*`）；
   - `Stop-Service GCUBridge` 并设为 `Disabled`（或用户自行通过系统应用列表卸载“机械革命电竞控制台”与 UWP 前端，**保留 `UWACPIDriver.sys` (`oem42.inf`)**）；
   - 注册并启动 `mechrevo-ctld` Windows Service，配置 GUI 开机自启。

---

## 5. 拟新增与调整的依赖清单（需用户确认）

按依赖治理规则，以下跨平台与 Windows 专属依赖将在进入 L3 实施前请用户逐项确认：

| Crate | 目标平台 | 用途 |
| :--- | :--- | :--- |
| `eframe` / `egui_extras`（重构 feature） | 全平台 | 移除默认的 `x11` / `wayland`（仅在 `[target.'cfg(target_os = "linux")'.dependencies]` 开启） |
| `ksni`（仅限 Linux） | `cfg(target_os = "linux")` | 移入 Linux 条件依赖，修复 Windows 编译与冗余 Tokio/zbus 拉取 |
| `windows-sys` | `cfg(target_os = "windows")` | Win32 IOCTL、Named Pipe 安全描述符、`powrprof`、`ChangeDisplaySettingsExW`、UEFI Firmware API、电源状态、NVMe SMART |
| `windows-service` | `cfg(target_os = "windows")` | Windows Service SCM 注册、生命周期与 `PowerEvent` 接收 |
| `tray-icon` + `muda` | `cfg(target_os = "windows")` | Windows 原生系统托盘图标与右键菜单（替代 `ksni`） |
| `libloading` | `cfg(target_os = "windows")` | 动态加载驱动目录 `nvml.dll`，无 NVIDIA 驱动时优雅降级 |

> `[事实]`：目前计划完全**不引入** `wmi` crate 的重型泛型反序列化或 Tokio 异步运行时，WMI `AcpiTest_MULong` / `AcpiTest_EventULong` 与电池类可通过轻量 COM (`IWbemLocator` / `IWbemServices`) 或直接用 `UWACPIDriver` IOCTL + 轻量事件线程实现，以将最终二进制体积压至 `< 8 MB`。

---

## 6. 分阶段实施路线与验证门禁

### Phase 0：Windows 编译修复与只读硬件探针（前置安全门禁）
- **改动范围**：修复 `src/gui/worker.rs` 条件编译；新增最小只读诊断命令 `mechrevo-ctl probe`（可仅依赖 `windows-sys` 基础 Win32）。
- **门禁验收**：
  1. Windows 下 `cargo test --locked --all-targets` 退出码 `0` 全绿通过；
  2. 以管理员权限运行 `mechrevo-ctl probe`（**零写操作**，不与官方 `GCUBridge` 冲突），打印并与官方控制台当前界面交叉核对：
     - EC `0x0751`、`0x07A5`、`0x07A6`、`0x07B9`、`0x07D0`、`0x0464/65`、`0x046C/6B`、`0x075B/5C`；
     - `SMAPCTable` 12 字节；
     - `UniWillVariable` 原始字节长度与 `OemDisplayMode` / `ProjectID` / `APVersionCheck` 偏移；
     - 键盘背光实时状态变化对应的 EC 寄存器（切换官方背光亮度后对比差异，确认无误）。

### Phase 1：核心接管 MVP（对齐 Linux 版，可停用官方 `GCUBridge`）
- **改动范围**：`HardwareBackend` + `IpcTransport` 抽象、`WindowsBackend` 核心模块、`mechrevo-ctld` Windows Service + Named Pipe、`mechrevo-gui` Windows 托盘/字体/开机自启。
- **功能覆盖**：性能模式（办公 / 均衡 / 狂暴 / 自定义 PL1/PL2/PL4/GPU TGP）、100% 强冷、电池健康三档与自定义充停阈值、键盘背光、实时遥测、AC/DC 与休眠唤醒自愈。
- **门禁验收**：
  1. Linux 与 Windows `cargo test --locked --all-targets` 全绿；
  2. 停用 `GCUBridge` 后启动 `mechrevo-ctld`，实测模式切换后 CPU PL/GPU TGP、风扇强冷、电池阈值均真实生效且内存/体积达标（二进制 `< 8 MB`，常驻 `< 30 MB`）。

### Phase 2：Windows 高频实用扩展（对齐截图全部核心模块）
- **功能覆盖**：
  - 双显三模（MUX：独显直连 / 混合输出 / 核显模式）；
  - 屏幕刷新率切换与直流（DC）自动降刷；
  - 快速切换（Win 键锁、Fn 锁、数字键锁、关机 USB 供电、来电自动开机）；
  - Windows 设备开关（触摸板、摄像头、WiFi、蓝牙）；
  - 系统信息面板（CPU、GPU 核心/显存频率、内存、NVMe SMART 通电次数与时间，按需查询）。

### Phase 3：可选增强（显示色彩与出厂 ICC 管理）
- **功能覆盖**：色彩增强开关、色温 / 饱和度 / 伽马 / RGB 滑块、出厂 `.icm` 校色文件关联切换。

---

## 7. 风险矩阵与安全防护

| 风险项 | 等级 | 触发原因 | 防护措施 |
| :--- | :--- | :--- | :--- |
| **双服务 EC 写竞争** | 高 | 官方 `GCUBridge` 与 `mechrevo-ctld` 同时运行写入 EC | `mechrevo-ctld` 启动强制检测 `GCUBridge` 服务状态，运行中则拒绝接管并报错提示；Phase 0 仅只读 |
| **UEFI NVRAM 偏移偏差** | 高 | 不同机型/对齐导致写错 `UniWillVariable` 字段破坏 BIOS 配置 | Phase 0 必须先读取整块并校验 `ProjectID=0x10`、`APVersionCheck=23`、`OemDisplayMode` 与当前一致；写入前自动备份原始 blob 至 `%ProgramData%\mechrevo\nvram_backup.bin` |
| **EC 总线并发读写异常** | 中 | 多线程无锁高并发调用 `\\.\ACPIDriver` | 全局单一 `Mutex` 串行化所有 EC IOCTL + 强制 10ms 操作间隔 |
| **键盘背光通道差异** | 中 | 本机注册表显示 `KeyboardType=1` 但无 ITE USB HID 设备 | Phase 0 通过“调亮/关闭背光前后 EC 只读 diff”实机确认唯一真实通道后再编写写入代码 |
| **系统缺少 `UWACPIDriver`** | 低 | 纯净重装系统未装官方驱动包 | 优先/回退走系统内置 `wmiacpi.sys`（`AcpiTest_MULong`），同时提供 55.76 KB 独立驱动备份安装脚本 |
