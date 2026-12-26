#!/usr/bin/env bash
# ==============================================================================
# MECHREVO Linux Control Center (mechrevo-ctl) Offline Release Packager
# ==============================================================================

set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

OUT_DIR="$REPO_ROOT/dist"
SKIP_BUILD=0

while [ $# -gt 0 ]; do
  case "$1" in
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    --out-dir)
      if [ -z "${2:-}" ]; then
        echo "[!] --out-dir requires a path argument" >&2
        exit 2
      fi
      OUT_DIR="$2"
      shift 2
      ;;
    -h|--help)
      echo "Usage: $0 [--skip-build] [--out-dir <DIR>]"
      exit 0
      ;;
    *)
      echo "[!] Unknown option: $1" >&2
      exit 2
      ;;
  esac
done

ARCH="$(uname -m)"
case "$ARCH" in
  x86_64|amd64) ARCH_SLUG="x64" ;;
  aarch64|arm64) ARCH_SLUG="arm64" ;;
  *) ARCH_SLUG="$ARCH" ;;
esac

STAGE_NAME="mechrevo-ctl-linux-$ARCH_SLUG"
STAGE_DIR="$OUT_DIR/$STAGE_NAME"
TAR_PATH="$OUT_DIR/$STAGE_NAME.tar.gz"
RELEASE_DIR="$REPO_ROOT/target/release"

if [ "$SKIP_BUILD" -eq 0 ]; then
  echo "[*] Building Linux Release binaries (cargo build --locked --release --bins)..."
  (
    cd "$REPO_ROOT"
    cargo build --locked --release --bins
  )
fi

for bin in mechrevo-ctl mechrevo-ctld mechrevo-gui; do
  if [ ! -f "$RELEASE_DIR/$bin" ]; then
    echo "[!] Missing Release binary: $RELEASE_DIR/$bin" >&2
    exit 1
  fi
done

rm -rf "$STAGE_DIR"
rm -f "$TAR_PATH"
mkdir -p "$STAGE_DIR/gui" "$STAGE_DIR/systemd"

for bin in mechrevo-ctl mechrevo-ctld mechrevo-gui; do
  install -m 755 "$RELEASE_DIR/$bin" "$STAGE_DIR/$bin"
done

install -m 755 "$SCRIPT_DIR/install.sh" "$STAGE_DIR/install.sh"
install -m 755 "$SCRIPT_DIR/uninstall.sh" "$STAGE_DIR/uninstall.sh"
install -m 755 "$SCRIPT_DIR/setup-tuxedo-drivers.sh" "$STAGE_DIR/setup-tuxedo-drivers.sh"

install -m 644 "$REPO_ROOT/gui/mechrevo-control-center.desktop" "$STAGE_DIR/gui/mechrevo-control-center.desktop"
if [ -f "$REPO_ROOT/gui/mechrevo-control-center.png" ]; then
  install -m 644 "$REPO_ROOT/gui/mechrevo-control-center.png" "$STAGE_DIR/gui/mechrevo-control-center.png"
fi

install -m 644 "$REPO_ROOT/systemd/mechrevo-ctl.service" "$STAGE_DIR/systemd/mechrevo-ctl.service"
install -m 755 "$REPO_ROOT/systemd/mechrevo-ctl-resume.sh" "$STAGE_DIR/systemd/mechrevo-ctl-resume.sh"

if [ -d "$REPO_ROOT/drivers/windows/ICCProfile" ]; then
  mkdir -p "$STAGE_DIR/icc"
  for icc_file in "$REPO_ROOT/drivers/windows/ICCProfile"/*.icm "$REPO_ROOT/drivers/windows/ICCProfile"/*.icc; do
    if [ -f "$icc_file" ]; then
      install -m 644 "$icc_file" "$STAGE_DIR/icc/$(basename "$icc_file")"
    fi
  done
fi

cat << 'EOF' > "$STAGE_DIR/README.txt"
MECHREVO Control Center (Rust Native) Linux Offline Package
===========================================================

1. Install
   sudo ./install.sh

   This installs:
   * mechrevo-ctl / mechrevo-ctld / mechrevo-gui -> /usr/local/bin
   * Official desktop launcher & 256x256 icon -> /usr/share/applications & /usr/share/icons/hicolor/256x256/apps
   * systemd daemon service (mechrevo-ctl.service) & suspend/resume hook
   * /usr/local/share/mechrevo-ctl/uninstall.sh

2. Optional (GM6/JiguangX Tuxedo/Uniwill EC driver setup for battery threshold, fan-boost & keyboard backlight)
   sudo ./setup-tuxedo-drivers.sh

3. Uninstall
   sudo ./uninstall.sh
   (or: sudo /usr/local/share/mechrevo-ctl/uninstall.sh)

4. Common Commands (no sudo required)
   mechrevo-gui
   mechrevo-ctl status
   mechrevo-ctl profile turbo|balanced|office
   mechrevo-ctl battery 80
   mechrevo-ctl fan-boost on|off
   mechrevo-ctl keyboard --brightness 80
EOF

mkdir -p "$OUT_DIR"
tar -C "$OUT_DIR" -czf "$TAR_PATH" "$STAGE_NAME"
echo "[+] Linux offline package created: $TAR_PATH"
ls -lh "$TAR_PATH"
