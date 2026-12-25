#!/bin/bash
# Makes a Proxmox VE container with Mailmux in it. Run it as root in the
# shell of the Proxmox node:
#
#   bash -c "$(curl -fsSL https://raw.githubusercontent.com/LucaCraft89/mailmux/main/deploy/proxmox.sh)"
#
# Every question can be answered beforehand: URL, CTID, NAME, STORAGE, DISK
# (GB), CORES, MEMORY (MB), BRIDGE, IP (dhcp or 192.168.1.50/24), GATEWAY.
set -euo pipefail

die() { echo "$*" >&2; exit 1; }
[ "$(id -u)" = 0 ] || die "Run this as root."
command -v pct > /dev/null || die "This is for the shell of a Proxmox VE node."

ask() { # ask VARIABLE "Question" "default"
  [ -z "${!1:-}" ] || return 0
  local answer
  read -rp "$2${3:+ [$3]}: " answer < /dev/tty
  printf -v "$1" %s "${answer:-$3}"
}

echo "Mailmux in a new container. Enter accepts what is in [brackets]."
echo
ask URL "The address people will open, for example mail.example.org" ""
URL=https://$(sed 's#^https*://##; s#/*$##' <<< "$URL" | tr 'A-Z' 'a-z')
[[ $URL =~ ^https://.+\..+ ]] || die "That is not an address."
ask CTID "Container ID" "$(pvesh get /cluster/nextid)"
ask NAME "Name" mailmux
ask STORAGE "Storage for its disk ($(pvesm status -content rootdir | awk 'NR > 1 { printf "%s%s", s, $1; s = ", " }'))" \
  "$(pvesm status -content rootdir | awk 'NR == 2 { print $1 }')"
ask DISK "Disk in GB (about 2 GB, plus your mail)" 20
ask CORES "CPU cores" 2
ask MEMORY "Memory in MB" 2048
ask BRIDGE "Network bridge" vmbr0
ask IP "Address: dhcp, or for example 192.168.1.50/24" dhcp
net=name=eth0,bridge=$BRIDGE,ip=$IP
if [ "$IP" != dhcp ]; then
  ask GATEWAY "Gateway" "$(sed 's#\.[0-9]*/.*#.1#' <<< "$IP")"
  net=$net,gw=$GATEWAY
fi

echo "== Debian 13 template"
store=$(pvesm status -content vztmpl | awk 'NR == 2 { print $1 }')
[ -n "$store" ] || die "No storage takes container templates (Datacenter, Storage)."
pveam update > /dev/null
template=$(pveam available -section system | awk '$2 ~ /^debian-13-standard.*amd64/ { print $2 }' | sort -V | tail -1)
[ -n "$template" ] || die "Proxmox offers no Debian 13 template. Update the node first."
pveam list "$store" | grep "$template" > /dev/null || pveam download "$store" "$template"

echo "== Container $CTID"
# Nesting lets systemd in the container protect its services.
pct create "$CTID" "$store:vztmpl/$template" --hostname "$NAME" --unprivileged 1 --features nesting=1 \
  --rootfs "$STORAGE:$DISK" --cores "$CORES" --memory "$MEMORY" --swap 512 --net0 "$net" --onboot 1 \
  --description "Mailmux: $URL" --timezone host
pct start "$CTID"
for _ in $(seq 30); do
  if pct exec "$CTID" -- getent hosts github.com > /dev/null 2>&1; then break; fi
  sleep 2
done
pct exec "$CTID" -- getent hosts github.com > /dev/null || die "The container has no internet. Check bridge and address, then run: pct exec $CTID -- bash"

pct exec "$CTID" -- bash -c "export LC_ALL=C.UTF-8; apt-get update -q > /dev/null && apt-get install -qy curl > /dev/null
  curl -fsSL -o /tmp/install.sh https://raw.githubusercontent.com/${MAILMUX_REPO:-LucaCraft89/mailmux}/${MAILMUX_BRANCH:-main}/deploy/install.sh
  bash /tmp/install.sh '$URL'"
echo
echo "The container is $CTID ($NAME). A shell in it: pct enter $CTID"
