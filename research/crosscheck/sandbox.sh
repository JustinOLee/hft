#!/bin/bash
# sandbox.sh BOX SCRIPT ARGS...
# Run BOX/ours/SCRIPT with no network, no home folders, no privileges and a throwaway user.
# BOX is a folder outside /home with ours/ (our scripts), engine/ (the outside code) and
# in/ (its input), all read-only inside, and out/ (mode 1777), the only place it can write.
# Run probe.py first. Go no further unless it ends with ALL BLOCKED.
set -euo pipefail
box=$1 script=$2
shift 2
if [[ "$script" != probe.py ]]; then
    bash "$0" "$box" probe.py "$HOME"
fi
exec sudo -n systemd-run --quiet --pipe --wait \
    -p PrivateNetwork=yes -p ProtectHome=tmpfs -p DynamicUser=yes -p NoNewPrivileges=yes \
    -p MemoryMax=1500M -p MemorySwapMax=0 -p CPUQuota=100% -p TasksMax=32 -p RuntimeMaxSec=1800 \
    -p ProtectSystem=strict -p PrivateTmp=yes -p PrivateDevices=yes -p CapabilityBoundingSet= \
    -p ProtectProc=invisible -p ProtectKernelTunables=yes \
    -p "InaccessiblePaths=-/run/dbus -/run/systemd/private -/run/snapd.socket -/run/amazon -/var/tmp" \
    -p "TemporaryFileSystem=/engine /in /ours /out" \
    -p "BindReadOnlyPaths=$box/engine:/engine $box/in:/in $box/ours:/ours" \
    -p "BindPaths=$box/out:/out" -p WorkingDirectory=/out \
    /usr/bin/python3 -I -B "/ours/$script" "$@"
