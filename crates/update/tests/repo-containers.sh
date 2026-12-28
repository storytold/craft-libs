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
# An older release, for the hold checks: picked in ArtCraft, it must stay; back on stable, it updates.
older=${ARTCRAFT_TEST_OLDER:-0.7.3}
old_release="https://github.com/storytold/texturecraft/releases/download/v$older/texturecraft-$older-linux-x86_64"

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
setup deb free texturecraft false && { echo "FAIL: a failed install succeeded"; exit 1; } || true
[ ! -e /etc/apt/sources.list.d/artcraft.sources ] || exit 1; pass "a failed install adds no repository"
setup deb free texturecraft dpkg --force-depends -i /tmp/t.deb >/dev/null 2>&1 || true
dpkg-query -W texturecraft
identical /etc/apt/sources.list.d/artcraft.sources /work/artcraft.sources || exit 1; pass "apt source is the website file"
[ "$(stat -c %a /etc/apt/keyrings/artcraft.gpg)" = 644 ] || exit 1; pass "keyring readable by _apt"
before=$(sha256sum /etc/apt/sources.list.d/artcraft.sources); key=$(sha256sum /etc/apt/keyrings/artcraft.gpg)
apt-get update 2>&1 | grep -E "getartcraft|^E:|^W: .*(GPG|signature|NO_PUBKEY)" ; ! apt-get update 2>&1 | grep -qE "^E:|NO_PUBKEY|not signed"
pass "apt verifies the repository"
apt list --upgradable 2>/dev/null | grep -i craft && { echo "FAIL: phantom upgrade"; exit 1; } || pass "no same-version upgrade"
apt-cache policy texturecraft | grep -q "getartcraft.com/apt" || exit 1; pass "installed package matches the repository entry"
setup deb free texturecraft true; same /etc/apt/sources.list.d/artcraft.sources "$before"; same /etc/apt/keyrings/artcraft.gpg "$key"
[ "$(ls /etc/apt/sources.list.d | grep -c artcraft)" = 1 ] || exit 1; pass "second run changes nothing"
rm /etc/apt/sources.list.d/artcraft.sources
echo "deb [signed-by=/etc/apt/keyrings/artcraft.gpg] https://getartcraft.com/apt stable main" > /etc/apt/sources.list.d/mine.list
setup deb free texturecraft true; [ ! -e /etc/apt/sources.list.d/artcraft.sources ] || exit 1; pass "a repository added under another name is left alone"
apt-get -qq update 2>/dev/null
curl -fsSLo /tmp/old.deb "$OLD_RELEASE.deb"
setup deb hold texturecraft dpkg --force-depends -i /tmp/old.deb >/dev/null 2>&1 || true
apt-mark showhold | grep -qx texturecraft || exit 1; pass "a picked older version is held"
apt-get -qq -o APT::Get::Fix-Broken=false upgrade -y >/dev/null 2>&1 || true
[ "$(dpkg-query -W -f "\${Version}" texturecraft)" = "${OLDER}-1" ] || exit 1; pass "the system upgrade kept the picked version"
setup deb free texturecraft dpkg --force-depends -i /tmp/t.deb >/dev/null 2>&1 || true
! apt-mark showhold | grep -qx texturecraft && [ "$(dpkg-query -W -f "\${Version}" texturecraft)" = "${VERSION}-1" ] || exit 1; pass "back on stable, the hold is released"
apt-mark hold texturecraft >/dev/null; setup deb free texturecraft true
apt-mark showhold | grep -qx texturecraft || exit 1; pass "a hold made by hand stays"
'

dnf_check='
curl -fsSLo /tmp/t.rpm "$RELEASE.rpm"
setup rpm free texturecraft false && { echo "FAIL: a failed install succeeded"; exit 1; } || true
[ ! -e /etc/yum.repos.d/artcraft.repo ] || exit 1; pass "a failed install adds no repository"
setup rpm free texturecraft rpm -i --nodeps --nosignature /tmp/t.rpm
rpm -q texturecraft
identical /etc/yum.repos.d/artcraft.repo /work/artcraft.repo || exit 1; pass ".repo matches the embedded descriptor"
rpm -q gpg-pubkey --qf "%{packager}\n" | grep -q "ArtCraft Linux Release Signing Key" || exit 1; pass "release key trusted by rpm"
before=$(sha256sum /etc/yum.repos.d/artcraft.repo)
# No -y: with the key trusted ahead of time, nothing may need confirming.
out=$(dnf makecache --repo artcraft --refresh </dev/null 2>&1); echo "$out"
echo "$out" | grep -qiE "is this ok|key not found|verification error" && { echo "FAIL: dnf asks about the key"; exit 1; }
pass "dnf verifies the repository without asking"
dnf -q check-update texturecraft </dev/null || exit 1; pass "no same-version upgrade"
setup rpm free texturecraft true; same /etc/yum.repos.d/artcraft.repo "$before"; pass "second run changes nothing"
mv /etc/yum.repos.d/artcraft.repo /etc/yum.repos.d/mine.repo; sed -i "s/^\[artcraft\]/[mine]/" /etc/yum.repos.d/mine.repo
setup rpm free texturecraft true; [ ! -e /etc/yum.repos.d/artcraft.repo ] || exit 1; pass "a repository added under another name is left alone"
mv /etc/yum.repos.d/mine.repo /etc/yum.repos.d/artcraft.repo
curl -fsSLo /tmp/old.rpm "$OLD_RELEASE.rpm"
setup rpm hold texturecraft rpm -U --oldpackage --nodeps --nosignature /tmp/old.rpm
dnf -q versionlock list 2>/dev/null | grep -q texturecraft || exit 1; pass "a picked older version is held"
dnf -y -q upgrade texturecraft >/dev/null 2>&1 || true
rpm -q --qf "%{VERSION}" texturecraft | grep -qx "$OLDER" || exit 1; pass "the system upgrade kept the picked version"
setup rpm free texturecraft rpm -U --nodeps --nosignature /tmp/t.rpm
! dnf -q versionlock list 2>/dev/null | grep -q texturecraft && rpm -q --qf "%{VERSION}" texturecraft | grep -qx "$VERSION" || exit 1; pass "back on stable, the hold is released"
'

zypper_check='
zypper -qn in curl >/dev/null
curl -fsSLo /tmp/t.rpm "$RELEASE.rpm"
# As Craft installs on openSUSE (install::linux::install_command), with no key trusted
# beforehand: the script imports it first (craft-launcher#1834).
setup rpm free texturecraft zypper --non-interactive install --allow-unsigned-rpm --force /tmp/t.rpm >/dev/null
rpm -q texturecraft
identical /etc/zypp/repos.d/artcraft.repo /work/artcraft.repo || exit 1; pass "repo file matches the embedded descriptor"
before=$(sha256sum /etc/zypp/repos.d/artcraft.repo)
# No --gpg-auto-import-keys: the key must already be trusted.
out=$(zypper -n refresh artcraft 2>&1); echo "$out"
echo "$out" | grep -qiE "trust|import|signature verification failed" && { echo "FAIL: zypper asks about the key"; exit 1; }
pass "zypper verifies the repository without asking"
zypper -n list-updates -r artcraft | grep -q texturecraft && { echo "FAIL: phantom upgrade"; exit 1; } || pass "no same-version upgrade"
setup rpm free texturecraft true; same /etc/zypp/repos.d/artcraft.repo "$before"; pass "second run changes nothing"
curl -fsSLo /tmp/old.rpm "$OLD_RELEASE.rpm"
setup rpm hold texturecraft zypper --non-interactive install --allow-unsigned-rpm --force --oldpackage /tmp/old.rpm >/dev/null
zypper -n locks 2>/dev/null | grep -q texturecraft || exit 1; pass "a picked older version is held"
zypper -n up --allow-vendor-change texturecraft >/dev/null 2>&1 || true
rpm -q --qf "%{VERSION}" texturecraft | grep -qx "$OLDER" || exit 1; pass "the system upgrade kept the picked version"
setup rpm free texturecraft zypper --non-interactive install --allow-unsigned-rpm --force /tmp/t.rpm >/dev/null
! zypper -n locks 2>/dev/null | grep -q texturecraft && rpm -q --qf "%{VERSION}" texturecraft | grep -qx "$VERSION" || exit 1; pass "back on stable, the hold is released"
'

arch_check='
sed -i "s/^DownloadUser/#DownloadUser/" /etc/pacman.conf # rootless containers: see the header
pacman-key --init >/dev/null 2>&1; pacman-key --populate archlinux >/dev/null 2>&1
curl -fsSLo /tmp/t.pkg.tar.zst "$RELEASE.pkg.tar.zst"
orig=$(sha256sum < /etc/pacman.conf)
setup arch free ai.storyteller.texturecraft false && { echo "FAIL: a failed install succeeded"; exit 1; } || true
[ "$(sha256sum < /etc/pacman.conf)" = "$orig" ] || exit 1; pass "a failed install leaves pacman.conf alone"
setup arch free ai.storyteller.texturecraft pacman -U -dd --noconfirm /tmp/t.pkg.tar.zst >/dev/null
pacman -Q ai.storyteller.texturecraft
identical /etc/pacman.d/artcraft.conf /work/artcraft.conf || exit 1; pass "artcraft.conf is the website file"
[ "$(sha256sum < /etc/pacman.conf.artcraft-backup)" = "$orig" ] || exit 1; pass "pacman.conf backed up as it was"
pacman-conf --repo-list | grep -qx artcraft || exit 1; pass "pacman reads the repository"
pacman -Sy || exit 1; pass "pacman verifies the repository"
pacman -Qu | grep -i craft && { echo "FAIL: phantom upgrade"; exit 1; } || pass "no same-version upgrade"
before=$(sha256sum /etc/pacman.conf)
setup arch free ai.storyteller.texturecraft true; same /etc/pacman.conf "$before"
[ "$(grep -c "^Include = /etc/pacman.d/artcraft.conf" /etc/pacman.conf)" = 1 ] || exit 1; pass "second run changes nothing"
curl -fsSLo /tmp/old.pkg.tar.zst "$OLD_RELEASE.pkg.tar.zst"
setup arch hold ai.storyteller.texturecraft pacman -U -dd --noconfirm /tmp/old.pkg.tar.zst >/dev/null
pacman-conf IgnorePkg | grep -qx ai.storyteller.texturecraft || exit 1; pass "a picked older version is held"
pacman -Syu --noconfirm >/dev/null 2>&1 || true
pacman -Q ai.storyteller.texturecraft | grep -q " ${OLDER}-" || exit 1; pass "the system upgrade kept the picked version"
setup arch free ai.storyteller.texturecraft pacman -U -dd --noconfirm /tmp/t.pkg.tar.zst >/dev/null
! pacman-conf IgnorePkg | grep -qx ai.storyteller.texturecraft && pacman -Q ai.storyteller.texturecraft | grep -q " ${VERSION}-" || exit 1; pass "back on stable, the hold is released"
pacman-conf --repo-list | grep -qx artcraft || exit 1; pass "pacman.conf still reads after the hold came and went"
'

files() { # what the check compares the written files with: the built-in copies
    cp crates/update/src/repo/artcraft.sources crates/update/src/repo/artcraft.repo crates/update/src/repo/artcraft.conf "$work"/
}
files

run() { # name image check
    echo "=== $1 ($2)"
    podman run --rm --pull=newer -v "$work:/work:ro,Z" -e RELEASE="$release" -e OLD_RELEASE="$old_release" -e OLDER="$older" -e VERSION="$version" "$2" bash -c "$common$3"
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
