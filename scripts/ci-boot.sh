#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Boots a NixOS image of omaflake's image flake headless and waits for its SSH greeting (plan B204: CI builds an
# image and boots it). An overlay keeps the image as it is; QEMU's own EDK2 firmware; KVM on Linux, HVF on macOS.
# Usage: scripts/ci-boot.sh <image.qcow2> [seconds to wait, default 600]
# Env: PORT (default 2222) – the host port forwarded to the guest's 22.
set -euo pipefail
IMG="$1"; WAIT="${2:-600}"; PORT="${PORT:-2222}"
WORK="$(mktemp -d)"
cleanup() {
  if [ -f "$WORK/qemu.pid" ]; then kill "$(cat "$WORK/qemu.pid")" 2>/dev/null || true; fi
}
trap cleanup EXIT

case "$(uname -m)" in
  x86_64) QEMU=qemu-system-x86_64; FW=edk2-x86_64-code.fd; VARS=edk2-i386-vars.fd; MACHINE=(-machine q35) ;;
  arm64|aarch64) QEMU=qemu-system-aarch64; FW=edk2-aarch64-code.fd; VARS=edk2-arm-vars.fd; MACHINE=(-machine virt,highmem=on) ;;
  *) echo "ci-boot: no QEMU for $(uname -m)" >&2; exit 2 ;;
esac
case "$(uname -s)" in
  Linux)
    [ -w /dev/kvm ] || { echo "ci-boot: /dev/kvm is not writable – KVM is needed" >&2; exit 2; }
    ACCEL=(-accel kvm -cpu host) ;;
  Darwin) ACCEL=(-accel hvf -cpu host) ;;
esac
SHARE="$(dirname "$(dirname "$(readlink -f "$(command -v "$QEMU")")")")/share/qemu"
cp "$SHARE/$VARS" "$WORK/vars.fd"
chmod u+w "$WORK/vars.fd"
# The aarch64 firmware's flash is 64 MiB; QEMU's vars file must be as large as the code file
if [ "$QEMU" = qemu-system-aarch64 ]; then truncate -s "$(stat -c %s "$SHARE/$FW" 2>/dev/null || stat -f %z "$SHARE/$FW")" "$WORK/vars.fd"; fi
qemu-img create -q -f qcow2 -b "$(cd "$(dirname "$IMG")" && pwd)/$(basename "$IMG")" -F qcow2 "$WORK/disk.qcow2" 20G

"$QEMU" "${MACHINE[@]}" "${ACCEL[@]}" -smp 2 -m 3G \
  -drive if=pflash,format=raw,readonly=on,file="$SHARE/$FW" \
  -drive if=pflash,format=raw,file="$WORK/vars.fd" \
  -drive if=virtio,format=qcow2,file="$WORK/disk.qcow2" \
  -display none -serial file:"$WORK/serial.log" \
  -netdev user,id=n0,hostfwd=tcp:127.0.0.1:"$PORT"-:22 -device virtio-net-pci,netdev=n0 \
  -pidfile "$WORK/qemu.pid" -daemonize
echo "ci-boot: started $QEMU (pid $(cat "$WORK/qemu.pid")), waiting up to ${WAIT}s for SSH on port $PORT"

start=$SECONDS
while [ $((SECONDS - start)) -lt "$WAIT" ]; do
  greeting="$( (exec 3<>"/dev/tcp/127.0.0.1/$PORT" && IFS= read -r -t 5 line <&3 && printf '%s' "$line") 2>/dev/null || true)"
  case "$greeting" in
    SSH-2.0-*)
      echo "ci-boot: SSH answered after $((SECONDS - start))s: ${greeting%$'\r'}"
      exit 0 ;;
  esac
  sleep 5
done
echo "ci-boot: no SSH after ${WAIT}s – the serial console's end:" >&2
tail -n 60 "$WORK/serial.log" >&2 || true
exit 1
