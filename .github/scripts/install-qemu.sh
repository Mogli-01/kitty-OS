#!/usr/bin/env bash
set -euo pipefail

install_qemu() (
    # Keep the runner's suites, components and archive signing key. Its Azure
    # mirror list can stall individual index downloads even after InRelease
    # fell back successfully, so use the canonical Ubuntu HTTPS endpoints.
    local ubuntu_sources="${1:-/etc/apt/sources.list.d/ubuntu.sources}"
    if [[ ! -r "$ubuntu_sources" ]]; then
        printf 'Missing Ubuntu APT source list: %s\n' "$ubuntu_sources" >&2
        exit 1
    fi
    local prepared_sources
    prepared_sources=$(mktemp --suffix=.sources)
    trap 'rm -f "$prepared_sources"' EXIT
    sed \
        -e 's|mirror+file:/etc/apt/apt-mirrors\.txt|https://archive.ubuntu.com/ubuntu|g' \
        -e 's|mirror+file:/etc/apt/apt-mirrors-security\.txt|https://security.ubuntu.com/ubuntu|g' \
        -e 's|http://azure\.archive\.ubuntu\.com/ubuntu|https://archive.ubuntu.com/ubuntu|g' \
        "$ubuntu_sources" > "$prepared_sources"
    chmod 644 "$prepared_sources"
    local options=(
        -o "Dir::Etc::sourcelist=$prepared_sources"
        -o 'Dir::Etc::sourceparts=-'
        -o 'Acquire::Retries=3'
        -o 'Acquire::http::Timeout=15'
        -o 'Acquire::https::Timeout=15'
    )
    # APT's per-connection timeout alone cannot bound many stalled objects.
    # Run timeout as root so it can terminate APT and its acquire workers.
    sudo timeout --kill-after=5s 300s apt-get "${options[@]}" \
        -o 'APT::Update::Error-Mode=any' update
    sudo timeout --kill-after=5s 300s apt-get "${options[@]}" \
        install -y --no-install-recommends qemu-system-x86 ovmf xorriso
)

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
    install_qemu
fi
