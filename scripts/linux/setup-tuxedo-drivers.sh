#!/usr/bin/env bash
# ==============================================================================
# MECHREVO GM6 (极光X) DKMS 驱动安装脚本 (tuxedo-drivers)
# 作用: 为 Linux Mint 22/27 (Ubuntu 24.04 noble / 26.04 resolute) 安装同方/Uniwill
#       模具专用 DKMS 驱动，激活电池养护上限 (battery 80)、键盘背光 (keyboard)、
#       极限强冷 (fan-boost) 以及 ac_auto_boot / usb_powershare EC 开关
# ==============================================================================

set -e

if [ "$EUID" -ne 0 ]; then
  echo "[!] 请使用 root 权限运行此脚本: sudo ./scripts/linux/setup-tuxedo-drivers.sh"
  exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
if [ -f "$SCRIPT_DIR/mechrevo-ctl" ] && [ -d "$SCRIPT_DIR/systemd" ]; then
  ASSET_ROOT="$SCRIPT_DIR"
  BIN_SRC_DIR="$SCRIPT_DIR"
else
  ASSET_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
  BIN_SRC_DIR="$ASSET_ROOT/target/release"
fi

echo "=================================================================="
echo "    正在为机械革命 极光X 配置 Uniwill / Tuxedo DKMS 原厂生态驱动"
echo "=================================================================="

# 1. 导入 TUXEDO 官方 GPG 证书并解密为二进制密钥环 (规避 ASCII armored NO_PUBKEY 错误)
echo "[*] 1/6 正在导入 TUXEDO 官方 APT 签名密钥..."
mkdir -p /etc/apt/keyrings
rm -f /etc/apt/trusted.gpg.d/tuxedo-computers.gpg
wget -qO- https://deb.tuxedocomputers.com/0x54840598.pub.asc | gpg --dearmor > /etc/apt/keyrings/tuxedo-computers.gpg
chmod 644 /etc/apt/keyrings/tuxedo-computers.gpg

# 2. 自动探测 Ubuntu 基础代号 (Linux Mint 27 -> resolute, Mint 22 -> noble) 并写入 APT 源
UBUNTU_SUITE="noble"
if [ -f /etc/os-release ]; then
  # shellcheck disable=SC1091
  . /etc/os-release
  if [ -n "${UBUNTU_CODENAME:-}" ]; then
    UBUNTU_SUITE="$UBUNTU_CODENAME"
  elif [ -n "${VERSION_CODENAME:-}" ]; then
    UBUNTU_SUITE="$VERSION_CODENAME"
  fi
fi
echo "[*] 2/6 正在配置 APT 软件源 (suite: $UBUNTU_SUITE -> /etc/apt/sources.list.d/tuxedo-computers.list)..."
echo "deb [signed-by=/etc/apt/keyrings/tuxedo-computers.gpg] https://deb.tuxedocomputers.com/ubuntu $UBUNTU_SUITE main" > /etc/apt/sources.list.d/tuxedo-computers.list

# 3. 解除旧版本锁定、更新包缓存并安装 tuxedo-drivers
echo "[*] 3/6 正在更新软件源并安装 tuxedo-drivers DKMS 模块..."
apt-mark unhold tuxedo-drivers 2>/dev/null || true
apt-get update
apt-get install -y tuxedo-drivers

# 3.5 解除 TUXEDO 驱动对非 TUXEDO 品牌 DMI (MECHREVO 极光X) 的白名单拦截并补齐 fan_boost / GM6IQ0C 开关接口
echo "[*] 正在解除 TUXEDO DKMS 驱动白名单拦截并激活 fan_boost 与 GM6IQ0C EC 开关..."
SRC_DIR=$(for d in /usr/src/tuxedo-drivers-*; do [ -f "$d/dkms.conf" ] && echo "$d"; done | sort -V | tail -n 1)
if [ -n "$SRC_DIR" ] && [ -d "$SRC_DIR" ]; then
  TUXEDO_VER=$(basename "$SRC_DIR" | sed 's/tuxedo-drivers-//')
  COMPAT_FILE="$SRC_DIR/tuxedo_compatibility_check/tuxedo_compatibility_check.c"
  TK_FILE="$SRC_DIR/tuxedo_keyboard.c"
  UWK_FILE="$SRC_DIR/uniwill_keyboard.h"

  if [ -f "$COMPAT_FILE" ]; then
    if [ -f "${COMPAT_FILE}.bak" ]; then
      cp "${COMPAT_FILE}.bak" "$COMPAT_FILE"
    else
      cp "$COMPAT_FILE" "${COMPAT_FILE}.bak"
    fi
    python3 -c "
import re, sys
p = sys.argv[1]
c = open(p).read()
c = re.sub(r'bool\s+tuxedo_is_compatible\s*\(\s*void\s*\)\s*\{[\s\S]*?\n\}\s*\nEXPORT_SYMBOL', 'bool tuxedo_is_compatible(void) {\n\treturn true;\n}\nEXPORT_SYMBOL', c)
open(p, 'w').write(c)
" "$COMPAT_FILE"
  fi

  if [ -f "$TK_FILE" ]; then
    if [ -f "${TK_FILE}.bak" ]; then
      cp "${TK_FILE}.bak" "$TK_FILE"
    else
      cp "$TK_FILE" "${TK_FILE}.bak"
    fi
    python3 -c "
import re, sys
p = sys.argv[1]
c = open(p).read()
c = re.sub(r'if\s*\(!tuxedo_is_compatible\(\)\)\s*return\s+-ENODEV;', '// bypass compatibility check', c)
open(p, 'w').write(c)
" "$TK_FILE"
  fi

  if [ -f "$UWK_FILE" ]; then
    if [ -f "${UWK_FILE}.bak" ]; then
      cp "${UWK_FILE}.bak" "$UWK_FILE"
    else
      cp "$UWK_FILE" "${UWK_FILE}.bak"
    fi
    python3 -c "
import sys
p = sys.argv[1]
c = open(p).read()
fan_boost_code = '''
static ssize_t fan_boost_show(struct device *dev, struct device_attribute *attr, char *buf)
{
\tu8 mode_data = 0;
\tuniwill_read_ec_ram(0x0751, &mode_data);
\treturn sprintf(buf, \"%d\\\\n\", (mode_data & 0x40) ? 1 : 0);
}

static ssize_t fan_boost_store(struct device *dev, struct device_attribute *attr, const char *buf, size_t count)
{
\tif (count > 0) {
\t\tbool enable = (buf[0] == '1' || buf[0] == 'y' || buf[0] == 'Y');
\t\tu8 mode_data = 0;
\t\tuniwill_read_ec_ram(0x0751, &mode_data);
\t\tif (enable) {
\t\t\tif (!(mode_data & 0x40)) {
\t\t\t\tuniwill_write_ec_ram(0x0751, mode_data | 0x40);
\t\t\t}
\t\t} else {
\t\t\tif (mode_data & 0x40) {
\t\t\t\tuniwill_write_ec_ram(0x0751, mode_data & ~0x40);
\t\t\t}
\t\t}
\t}
\treturn count;
}
static DEVICE_ATTR_RW(fan_boost);
'''
c = c.replace('static int uniwill_keyboard_probe(struct platform_device *dev)', fan_boost_code + '\\nstatic int uniwill_keyboard_probe(struct platform_device *dev)')
c = c.replace('uw_battery_init();', 'uw_battery_init();\\n\\tif (device_create_file(&dev->dev, &dev_attr_fan_boost))\\n\\t\\tpr_warn(\"Failed to create fan_boost sysfs file\\\\n\");')
c = c.replace('uw_battery_uninit();', 'device_remove_file(&dev->dev, &dev_attr_fan_boost);\\n\\tuw_battery_uninit();')
# 为 GM6IQ0C 解锁 ac_auto_boot 与 usb_powershare sysfs 开关节点
if 'dmi_match(DMI_BOARD_NAME, \"GM6IQ0C\")' not in c:
    c = c.replace(
        'dmi_match(DMI_BOARD_NAME, \"GM6IXxB_MB1\") ||',
        'dmi_match(DMI_BOARD_NAME, \"GM6IQ0C\") ||\\n\\t\\t  dmi_match(DMI_BOARD_NAME, \"GM6IXxB_MB1\") ||'
    )
open(p, 'w').write(c)
" "$UWK_FILE"
  fi

  echo "[*] 正在为系统所有内核编译并安装 DKMS 驱动 (tuxedo-drivers/$TUXEDO_VER)..."
  for kdir in /lib/modules/*; do
    [ -d "$kdir" ] || continue
    kver=$(basename "$kdir")
    if [ -d "/lib/modules/$kver/build" ] || [ -d "/usr/src/linux-headers-$kver" ]; then
      echo "    -> 正在构建内核模块: $kver ..."
      dkms unbuild "tuxedo-drivers/$TUXEDO_VER" -k "$kver" 2>/dev/null || true
      dkms build "tuxedo-drivers/$TUXEDO_VER" -k "$kver" || true
      dkms install "tuxedo-drivers/$TUXEDO_VER" -k "$kver" --force || true
    fi
  done
  echo "[+] DKMS 驱动已为所有内核构建并安装完成。"

  # 锁定软件包版本，避免 apt upgrade 自动覆盖驱动源码与补丁
  echo "[*] 正在锁定 tuxedo-drivers 软件包版本 (apt-mark hold)..."
  apt-mark hold tuxedo-drivers 2>/dev/null || true

  # 部署内核自动升级 postinst 守护钩子，确保未来系统升级新内核时自动编译适配
  echo "[*] 正在安装内核自动更新持久化钩子 (/etc/kernel/postinst.d/zz-mechrevo-dkms)..."
  mkdir -p /etc/kernel/postinst.d
  cat << 'EOF' > /etc/kernel/postinst.d/zz-mechrevo-dkms
#!/bin/sh
# MECHREVO Tuxedo DKMS Auto-sync Hook on Kernel Updates
KVER="$1"
[ -n "$KVER" ] || exit 0

if [ -x /usr/sbin/dkms ]; then
  if ! /usr/sbin/dkms status tuxedo-drivers -k "$KVER" 2>/dev/null | grep -q "installed"; then
    echo "[mechrevo-dkms] 检测到新安装内核 $KVER，正在自动构建并安装 tuxedo-drivers..."
    /usr/sbin/dkms autoinstall -k "$KVER" 2>/dev/null || true
  fi
fi
EOF
  chmod 755 /etc/kernel/postinst.d/zz-mechrevo-dkms
fi

# 4. 加载驱动模块并配置开机自启
echo "[*] 4/6 正在装载驱动内核模块..."
# 依次卸载所有依赖模块以解除 tuxedo_keyboard 占用锁定
for mod in \
  tuxedo_nb02_nvidia_power_ctrl \
  tuxedo_nb04_sensors \
  tuxedo_nb04_power_profiles \
  tuxedo_nb04_kbd_backlight \
  tuxedo_nb04_keyboard \
  tuxedo_nb04_wmi_bs \
  tuxedo_nb04_wmi_ab \
  uniwill_wmi \
  tuxedo_io \
  tuxedo_keyboard \
  tuxedo_compatibility_check
do
  modprobe -r "$mod" 2>/dev/null || true
done

# 如果仍有残留占用，通过 rmmod 针对性解除
for mod in tuxedo_nb02_nvidia_power_ctrl uniwill_wmi tuxedo_io tuxedo_keyboard tuxedo_compatibility_check; do
  if lsmod | grep -q "^$mod "; then
    rmmod "$mod" 2>/dev/null || true
  fi
done

modprobe tuxedo_compatibility_check
modprobe tuxedo_keyboard
modprobe tuxedo_io
modprobe uniwill_wmi
modprobe tuxedo_nb04_wmi_ab 2>/dev/null || true
modprobe tuxedo_nb04_keyboard 2>/dev/null || true
modprobe tuxedo_nb04_kbd_backlight 2>/dev/null || true
modprobe tuxedo_nb04_power_profiles 2>/dev/null || true

MODULES_CONF="/etc/modules-load.d/mechrevo.conf"
echo "[*] 正在写入规范的开机内核模块加载配置 ($MODULES_CONF)..."
cat << 'EOF' > "$MODULES_CONF"
# MECHREVO Power & Thermal Control Modules
msr
intel_rapl_msr
tuxedo_compatibility_check
tuxedo_keyboard
tuxedo_io
uniwill_wmi
EOF

# 5. 更新 systemd 服务单元并配置自愈 ExecStartPre
echo "[*] 5/6 正在更新 systemd 服务定义以确立开机自愈机制..."
SERVICE_SRC="$ASSET_ROOT/systemd/mechrevo-ctl.service"
if [ -f "$SERVICE_SRC" ]; then
  cp "$SERVICE_SRC" /etc/systemd/system/mechrevo-ctl.service
  systemctl daemon-reload
fi

# 暂时停止正在运行的旧守护进程，杜绝覆写时报 Text file busy
systemctl stop mechrevo-ctl.service 2>/dev/null || true

# 同步最新编译二进制文件至 /usr/local/bin 并清理用户目录影子文件
if [ -d "$BIN_SRC_DIR" ]; then
  for bin in mechrevo-ctl mechrevo-ctld mechrevo-gui; do
    if [ -f "$BIN_SRC_DIR/$bin" ]; then
      install -m 755 "$BIN_SRC_DIR/$bin" "/usr/local/bin/$bin"
    fi
  done
  if [ -n "$SUDO_USER" ] && id "$SUDO_USER" >/dev/null 2>&1; then
    USER_HOME="$(eval echo ~"$SUDO_USER")"
    rm -f "$USER_HOME/.local/bin/mechrevo-ctl" "$USER_HOME/.local/bin/mechrevo-ctld" "$USER_HOME/.local/bin/mechrevo-gui" 2>/dev/null || true
  fi
fi

# 6. 重启 mechrevo-ctl 守护进程以立即重新探测并绑定新节点
echo "[*] 6/6 正在重启 mechrevo-ctl.service 守护进程..."
systemctl restart mechrevo-ctl.service

echo ""
echo "=================================================================="
echo "    [+] 驱动与硬件接口已成功就绪！"
echo "=================================================================="
echo "正在检查最新硬件状态与功能可用性:"
mechrevo-ctl status
echo ""

