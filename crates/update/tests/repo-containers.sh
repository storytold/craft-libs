#!/usr/bin/env bash
# Opt-in check of craft_update::repo's root setup script against the live getartcraft.com
# repositories, in clean distribution containers (needs podman and the network):
#
#   crates/update/tests/repo-containers.sh [debian|ubuntu|fedora|opensuse|arch ...]
#
# Each container installs TextureCraft's release package through the script exactly as Craft
# runs it (`sh -c "$SETUP_SCRIPT" sh <format> <install command>`), then checks that:
# - the repository was added with the website's files and the release key, and the package
#   manager refreshes it with signature checks on;
# - the installed package counts as current: no same-version "upgrade" (craft-launcher#1597);
# - a second run changes nothing, and pacman.conf gets one Include line;
# - a repository someone added under another name is left alone;
# - a failed install adds nothing and keeps its exit status.
# The install commands skip dependency resolution: the check is about the repository, and rootless
# containers can't unpack some dependencies (their files belong to unmapped users).
# shellcheck disable=SC2016 # the checks are expanded in the containers, not here
set -euo pipefail
cd "$(dirname "$0")/../../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cargo run -q -p craft-update --example repo_scripts -- "$work"
version=${ARTCRAFT_TEST_VERSION:-0.7.4}
release="https://github.com/storytold/texturecraft/releases/download/v$version/texturecraft-$version-linux-x86_64"

common='
set -eu
setup() { sh -c "$(cat /work/setup.sh)" sh "$@"; }
identical() { [ "$(sha256sum < "$1")" = "$(sha256sum < "$2")" ]; }
same() { [ "$(sha256sum "$1")" = "$2" ] || { echo "FAIL: $1 changed on the second run" >&2; exit 1; }; }
pass() { echo "PASS: $*"; }
'

apt_check='
export DEBIAN_FRONTEND=noninteractive
apt-get -qq update && apt-get -qq install -y curl ca-certificates >/dev/null
rm -rf /etc/apt/keyrings
curl -fsSLo /tmp/t.deb "$RELEASE.deb"
setup deb false && { echo "FAIL: a failed install succeeded"; exit 1; } || true
[ ! -e /etc/apt/sources.list.d/artcraft.sources ] && pass "a failed install adds no repository"
setup deb dpkg --force-depends -i /tmp/t.deb >/dev/null 2>&1 || true
dpkg-query -W texturecraft
identical /etc/apt/sources.list.d/artcraft.sources /work/artcraft.sources && pass "apt source is the website file"
[ "$(stat -c %a /etc/apt/keyrings/artcraft.gpg)" = 644 ] && pass "keyring readable by _apt"
before=$(sha256sum /etc/apt/sources.list.d/artcraft.sources); key=$(sha256sum /etc/apt/keyrings/artcraft.gpg)
apt-get update 2>&1 | grep -E "getartcraft|^E:|^W: .*(GPG|signature|NO_PUBKEY)" ; ! apt-get update 2>&1 | grep -qE "^E:|NO_PUBKEY|not signed"
pass "apt verifies the repository"
apt list --upgradable 2>/dev/null | grep -i craft && { echo "FAIL: phantom upgrade"; exit 1; } || pass "no same-version upgrade"
apt-cache policy texturecraft | grep -q "getartcraft.com/apt" && pass "installed package matches the repository entry"
setup deb true; same /etc/apt/sources.list.d/artcraft.sources "$before"; same /etc/apt/keyrings/artcraft.gpg "$key"
[ "$(ls /etc/apt/sources.list.d | grep -c artcraft)" = 1 ] && pass "second run changes nothing"
rm /etc/apt/sources.list.d/artcraft.sources
echo "deb [signed-by=/etc/apt/keyrings/artcraft.gpg] https://getartcraft.com/apt stable main" > /etc/apt/sources.list.d/mine.list
setup deb true; [ ! -e /etc/apt/sources.list.d/artcraft.sources ] && pass "a repository added under another name is left alone"
'

dnf_check='
curl -fsSLo /tmp/t.rpm "$RELEASE.rpm"
setup rpm false && { echo "FAIL: a failed install succeeded"; exit 1; } || true
[ ! -e /etc/yum.repos.d/artcraft.repo ] && pass "a failed install adds no repository"
setup rpm rpm -i --nodeps --nosignature /tmp/t.rpm
rpm -q texturecraft
identical /etc/yum.repos.d/artcraft.repo /work/artcraft.repo && pass ".repo is the website file"
rpm -q gpg-pubkey --qf "%{packager}\n" | grep -q "ArtCraft Linux Release Signing Key" && pass "release key trusted by rpm"
before=$(sha256sum /etc/yum.repos.d/artcraft.repo)
# No -y: with the key trusted ahead of time, nothing may need confirming.
out=$(dnf makecache --repo artcraft --refresh </dev/null 2>&1); echo "$out"
echo "$out" | grep -qiE "is this ok|key not found|verification error" && { echo "FAIL: dnf asks about the key"; exit 1; }
pass "dnf verifies the repository without asking"
dnf -q check-update texturecraft </dev/null && pass "no same-version upgrade"
setup rpm true; same /etc/yum.repos.d/artcraft.repo "$before"; pass "second run changes nothing"
mv /etc/yum.repos.d/artcraft.repo /etc/yum.repos.d/mine.repo; sed -i "s/^\[artcraft\]/[mine]/" /etc/yum.repos.d/mine.repo
setup rpm true; [ ! -e /etc/yum.repos.d/artcraft.repo ] && pass "a repository added under another name is left alone"
'

zypper_check='
zypper -qn in curl >/dev/null
curl -fsSLo /tmp/t.rpm "$RELEASE.rpm"
# As Craft installs on openSUSE (install::linux::install_command), with no key trusted
# beforehand: the script imports it first (craft-launcher#1834).
setup rpm zypper --non-interactive install --allow-unsigned-rpm --force /tmp/t.rpm >/dev/null
rpm -q texturecraft
identical /etc/zypp/repos.d/artcraft.repo /work/artcraft.repo && pass "repo file is the website file"
before=$(sha256sum /etc/zypp/repos.d/artcraft.repo)
# No --gpg-auto-import-keys: the key must already be trusted.
out=$(zypper -n refresh artcraft 2>&1); echo "$out"
echo "$out" | grep -qiE "trust|import|signature verification failed" && { echo "FAIL: zypper asks about the key"; exit 1; }
pass "zypper verifies the repository without asking"
zypper -n list-updates -r artcraft | grep -q texturecraft && { echo "FAIL: phantom upgrade"; exit 1; } || pass "no same-version upgrade"
setup rpm true; same /etc/zypp/repos.d/artcraft.repo "$before"; pass "second run changes nothing"
'

arch_check='
sed -i "s/^DownloadUser/#DownloadUser/" /etc/pacman.conf # rootless containers: see the header
pacman-key --init >/dev/null 2>&1; pacman-key --populate archlinux >/dev/null 2>&1
curl -fsSLo /tmp/t.pkg.tar.zst "$RELEASE.pkg.tar.zst"
orig=$(sha256sum < /etc/pacman.conf)
setup arch false && { echo "FAIL: a failed install succeeded"; exit 1; } || true
[ "$(sha256sum < /etc/pacman.conf)" = "$orig" ] && pass "a failed install leaves pacman.conf alone"
setup arch pacman -U -dd --noconfirm /tmp/t.pkg.tar.zst >/dev/null
pacman -Q ai.storyteller.texturecraft
identical /etc/pacman.d/artcraft.conf /work/artcraft.conf && pass "artcraft.conf is the website file"
[ "$(sha256sum < /etc/pacman.conf.artcraft-backup)" = "$orig" ] && pass "pacman.conf backed up as it was"
pacman-conf --repo-list | grep -qx artcraft && pass "pacman reads the repository"
pacman -Sy && pass "pacman verifies the repository"
pacman -Qu | grep -i craft && { echo "FAIL: phantom upgrade"; exit 1; } || pass "no same-version upgrade"
before=$(sha256sum /etc/pacman.conf)
setup arch true; same /etc/pacman.conf "$before"
[ "$(grep -c "^Include = /etc/pacman.d/artcraft.conf" /etc/pacman.conf)" = 1 ] && pass "second run changes nothing"
'

files() { # what the check compares the written files with: the built-in copies
    cp crates/update/src/repo/artcraft.sources crates/update/src/repo/artcraft.repo crates/update/src/repo/artcraft.conf "$work"/
}
files

run() { # name image check
    echo "=== $1 ($2)"
    podman run --rm --pull=newer -v "$work:/work:ro,Z" -e RELEASE="$release" "$2" bash -c "$common$3"
}

status=0
for target in "${@:-debian ubuntu fedora opensuse arch}"; do
    for t in $target; do
        case $t in
        debian) run debian docker.io/library/debian:trixie "$apt_check" || status=1 ;;
        ubuntu) run ubuntu docker.io/library/ubuntu:26.04 "$apt_check" || status=1 ;;
        fedora) run fedora docker.io/library/fedora:latest "$dnf_check" || status=1 ;;
        opensuse) run opensuse docker.io/opensuse/tumbleweed:latest "$zypper_check" || status=1 ;;
        arch) run arch docker.io/library/archlinux:latest "$arch_check" || status=1 ;;
        *) echo "unknown target $t" >&2; status=2 ;;
        esac
    done
done
exit "$status"
