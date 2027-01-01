#!/usr/bin/env bash
# Builds all Linux packages one after another. A failed package does not stop the next ones, and the summary is printed at the end.
set -uo pipefail

[ $# -eq 0 ] || { echo "error: this script takes no arguments" >&2; exit 1; }

SCRIPTS=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd) || exit 1
PACKAGES=(appimage deb rpm arch flatpak)
# Ctrl+C stops everything, not only the package being built.
trap 'exit 130' INT

built=()
failed=()
for package in "${PACKAGES[@]}"; do
    echo
    echo "=== $package ==="
    if "$SCRIPTS/build-$package.sh"; then
        built+=("$package")
    else
        failed+=("$package")
    fi
done

echo
echo "Built: ${built[*]:-none}"
if [ ${#failed[@]} -gt 0 ]; then
    echo "Failed: ${failed[*]}" >&2
    exit 1
fi
