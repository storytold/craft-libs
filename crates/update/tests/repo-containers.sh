#!/usr/bin/env bash
# Checks craft_update::repo's root scripts against the live getartcraft.com repositories, in clean
# distribution containers (needs podman and the network; the "Repository containers" job of
# .github/workflows/update.yml runs it):
#
#   crates/update/tests/repo-containers.sh [debian|ubuntu|fedora|opensuse|arch|flatpak-old|flatpak ...]
#
# Each package container installs TextureCraft's release package through the script exactly as
# Craft runs it (`sh -c "$SETUP_SCRIPT" sh <format> <move|stay> <hold|free|remove> <command...>`),
# then checks that:
# - the repository was added with the website's files and the release key, and the package
#   manager refreshes it with signature checks on;
# - the installed package counts as current: no same-version "upgrade" (craft-launcher#1597);
# - a second run changes nothing, and pacman.conf gets one Include line;
# - a repository someone added under another name is left alone, and one taken out stays out;
# - a failed install adds nothing;
# - a key file that holds another key is neither trusted nor replaced (apt, dnf and zypper);
# - an install stopped by SIGTERM leaves the hold and the trusted keys as they were, and after
#   SIGKILL the next run puts them right (pacman's hold is never released during an install);
# - the system upgrade replaces an older version, and leaves one that is held alone;
# - an app pinned before the repository was there is held when another install adds it
#   (`move:<package>...`), and an update releases it once the pin is gone.
# The install commands skip dependency resolution: the check is about the repository, and rootless
# containers can't unpack some dependencies (their files belong to unmapped users).
#
# The Flatpak containers install TextureCraft's previous bundle system-wide and update it through
# the Flatpak script. `flatpak` has a Flatpak that checks an OCI remote's signatures: with a
# repository description that names another key the bundle goes in, and with the built-in one the
# app moves. `flatpak-old` has the oldest supported Flatpak, which checks none: the bundle goes in
# for both. Its image is Ubuntu 22.04, the oldest distribution release the apps' packages install on.
# shellcheck disable=SC2016 # the checks are expanded in the containers, not here
set -euo pipefail
cd "$(dirname "$0")/../../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# A folder where the example has already written its scripts; without one it is built here.
if [[ -n "${ARTCRAFT_TEST_SCRIPTS+set}" ]]; then
  cp "$ARTCRAFT_TEST_SCRIPTS"/setup.sh "$ARTCRAFT_TEST_SCRIPTS"/flatpak-system.sh "$work"/
else
  cargo run -q --locked -p craft-update --example repo_scripts -- "$work"
fi
# The files the script writes are compared with the built-in copies.
cp crates/update/src/repo/artcraft.sources crates/update/src/repo/artcraft.repo crates/update/src/repo/artcraft.conf "$work"/
releases=https://github.com/storytold/texturecraft/releases
# The repositories serve the newest stable release. GitHub redirects `latest` to its tag.
version=${ARTCRAFT_TEST_VERSION:-$(curl -fsSLo /dev/null -w '%{url_effective}' "$releases/latest" | sed 's|.*/v||')}
release="$releases/download/v$version/texturecraft-$version-linux-x86_64"
# An older release, for the hold checks: picked in ArtCraft, it must stay; back on stable, it updates.
older=${ARTCRAFT_TEST_OLDER:-0.7.3}
old_release="$releases/download/v$older/texturecraft-$older-linux-x86_64"

common='
set -eu
setup() { sh -c "$(cat /work/setup.sh)" sh "$@"; }
identical() { [ "$(sha256sum < "$1")" = "$(sha256sum < "$2")" ]; }
same() { [ "$(sha256sum "$1")" = "$2" ] || { echo "FAIL: $1 changed on the second run" >&2; exit 1; }; }
pass() { echo "PASS: $*"; }
fail() { echo "FAIL: $*" >&2; exit 1; }
stopped() { # signal status format file: the script gets the signal during an install that fails
    rc=0
    setup "$3" move free sh -c "kill -$1 \$PPID; exit 7" sh "$4" || rc=$?
    [ "$rc" = "$2" ] || fail "after SIG$1 the script ended with $rc"
}
# The release key in the rpm database.
trusted() { rpm -q gpg-pubkey --qf "%{packager}\n" | grep -q "ArtCraft Linux Release Signing Key"; }
no_key() { ! trusted && [ ! -e /etc/pki/rpm-gpg/RPM-GPG-KEY-artcraft ]; }
forget_key() {
    for key in $(rpm -q gpg-pubkey --qf "%{NAME}-%{VERSION}-%{RELEASE} %{packager}\n" | sed -n "s/ .*ArtCraft Linux Release Signing Key.*//p"); do rpm -e "$key"; done
    rm -f /etc/pki/rpm-gpg/RPM-GPG-KEY-artcraft
    no_key || fail "the key is still there"
}
rpm_key_check() { # before anything is installed
    stopped TERM 7 rpm /tmp/t.rpm; no_key || fail "a stopped install left the key"
    stopped KILL 137 rpm /tmp/t.rpm; trusted || fail "the key was not trusted for the install"
    setup rpm stay remove true; no_key && [ ! -e /var/lib/artcraft ] || fail "the key of a killed install is still trusted"
    pass "a stopped or killed install does not leave the key trusted"
}
lacks() { # pattern command...: the command succeeds, and no line it prints matches the pattern
    pattern=$1
    shift
    listed=$("$@" 2>/tmp/lacks-errors) || fail "$* ended with $?: $listed $(cat /tmp/lacks-errors)"
    ! printf "%s\n" "$listed" | grep -q -- "$pattern"
}
'

apt_check='
# What a system upgrade would do. apt plans none while a package lacks its dependencies, as here (see
# the header), so the installed package first forgets that it has any.
upgrades() {
    sed -i "/^Package: texturecraft\$/,/^\$/{/^Depends: /d}" /var/lib/dpkg/status
    apt-get -s dist-upgrade
}
export DEBIAN_FRONTEND=noninteractive
apt-get -qq update && apt-get -qq install -y curl ca-certificates >/dev/null
rm -rf /etc/apt/keyrings
curl -fsSLo /tmp/t.deb "$RELEASE.deb"
! setup deb move free false /tmp/t.deb || fail "a failed install succeeded"
[ ! -e /etc/apt/sources.list.d/artcraft.sources ] && [ ! -e /var/lib/artcraft ] || fail "a failed install left something"
pass "a failed install adds nothing"
mkdir -p /etc/apt/keyrings; echo another key > /etc/apt/keyrings/artcraft.gpg
setup deb move free true
[ ! -e /etc/apt/sources.list.d/artcraft.sources ] && grep -qx "another key" /etc/apt/keyrings/artcraft.gpg || fail "another key was trusted or replaced"
pass "another key is neither trusted nor replaced"
rm -r /etc/apt/keyrings
setup deb move free dpkg --force-depends -i /tmp/t.deb >/dev/null 2>&1 || true
dpkg-query -W texturecraft
identical /etc/apt/sources.list.d/artcraft.sources /work/artcraft.sources || fail "another apt source"; pass "apt source is the website file"
[ "$(stat -c %a /etc/apt/keyrings/artcraft.gpg)" = 644 ] || fail "keyring mode"; pass "keyring readable by _apt"
before=$(sha256sum /etc/apt/sources.list.d/artcraft.sources); key=$(sha256sum /etc/apt/keyrings/artcraft.gpg)
out=$(apt-get update 2>&1) || fail "$out"
echo "$out" | grep -q getartcraft || fail "apt did not read the repository"
! echo "$out" | grep -qE "^E:|NO_PUBKEY|not signed|^W: .*(GPG|signature)" || fail "$out"
pass "apt verifies the repository"
lacks craft apt list --upgradable || fail "phantom upgrade"; pass "no same-version upgrade"
apt-cache policy texturecraft | grep -q "getartcraft.com/apt" || fail "no repository entry"; pass "installed package matches the repository entry"
setup deb move free true; same /etc/apt/sources.list.d/artcraft.sources "$before"; same /etc/apt/keyrings/artcraft.gpg "$key"
[ "$(ls /etc/apt/sources.list.d | grep -c artcraft)" = 1 ] || fail "added twice"; pass "second run changes nothing"
rm /etc/apt/sources.list.d/artcraft.sources
setup deb move free true; [ ! -e /etc/apt/sources.list.d/artcraft.sources ] || fail "added again"; pass "a repository taken out stays out"
rm -r /var/lib/artcraft
echo "deb [signed-by=/etc/apt/keyrings/artcraft.gpg] https://getartcraft.com/apt stable main" > /etc/apt/sources.list.d/mine.list
setup deb move free true; [ ! -e /etc/apt/sources.list.d/artcraft.sources ] || fail "added twice"; pass "a repository added under another name is left alone"
apt-get -qq update 2>/dev/null
curl -fsSLo /tmp/old.deb "$OLD_RELEASE.deb"
setup deb move free dpkg --force-depends -i /tmp/old.deb >/dev/null 2>&1 || true
out=$(upgrades 2>&1) || fail "$out"
echo "$out" | grep -q "^Inst texturecraft \[${OLDER}-1\] (${VERSION}-1 " || fail "no upgrade for an older version: $out"
# Pinned before the repository was there, and another app is installed now.
rm -r /etc/apt/sources.list.d/mine.list /var/lib/artcraft
setup deb "move:texturecraft cadcraft" free true; [ -e /etc/apt/sources.list.d/artcraft.sources ] || fail "no repository"
apt-mark showhold | grep -qx texturecraft && lacks "^cadcraft$" apt-mark showhold || fail "other holds than for the installed package: $(apt-mark showhold)"
apt-get -qq update 2>/dev/null
apt-cache policy texturecraft | grep -q "getartcraft.com/apt" || fail "no repository entry"
lacks "^\(Inst\|Remv\) texturecraft " upgrades || fail "upgraded or removed"; pass "an app pinned earlier is held when the repository is added"
setup deb move free dpkg --force-depends -i /tmp/old.deb >/dev/null 2>&1 || true
lacks "^texturecraft$" apt-mark showhold || fail "still held"; pass "an update releases the hold of an app that is not pinned any more"
setup deb move hold dpkg --force-depends -i /tmp/old.deb >/dev/null 2>&1 || true
apt-mark showhold | grep -qx texturecraft || fail "not held"; pass "a picked older version is held"
[ "$(dpkg-query -W -f "\${Version}" texturecraft)" = "${OLDER}-1" ] || fail "another version is installed"
lacks "^\(Inst\|Remv\) texturecraft " upgrades || fail "upgraded or removed"; pass "the system upgrade keeps the picked version"
stopped TERM 7 deb /tmp/t.deb; apt-mark showhold | grep -qx texturecraft || fail "not held after SIGTERM"
stopped KILL 137 deb /tmp/t.deb; lacks "^texturecraft$" apt-mark showhold || fail "not released for the install"
setup deb stay remove true; apt-mark showhold | grep -qx texturecraft || fail "not held again"; pass "a stopped or killed install does not lose the hold"
setup deb move free dpkg --force-depends -i /tmp/t.deb >/dev/null 2>&1 || true
lacks "^texturecraft$" apt-mark showhold && [ "$(dpkg-query -W -f "\${Version}" texturecraft)" = "${VERSION}-1" ] || fail "still held"; pass "back on stable, the hold is released"
apt-mark hold texturecraft >/dev/null; setup deb move free true /tmp/t.deb
apt-mark showhold | grep -qx texturecraft || fail "released"; pass "a hold made by hand stays"
apt-mark unhold texturecraft >/dev/null; setup deb move hold true /tmp/t.deb
setup deb stay remove dpkg --force-depends -r texturecraft >/dev/null
lacks "^texturecraft$" apt-mark showhold || fail "still held"; pass "a removal releases the hold"
'

dnf_check='
curl -fsSLo /tmp/t.rpm "$RELEASE.rpm"
! setup rpm move free false /tmp/t.rpm || fail "a failed install succeeded"
[ ! -e /etc/yum.repos.d/artcraft.repo ] && no_key || fail "a failed install left something"
pass "a failed install adds nothing"
rpm_key_check
setup rpm move free rpm -i --nodeps /tmp/t.rpm
rpm -q texturecraft
identical /etc/yum.repos.d/artcraft.repo /work/artcraft.repo || fail "another .repo"; pass ".repo matches the embedded descriptor"
trusted || fail "no key"; pass "release key trusted by rpm"
before=$(sha256sum /etc/yum.repos.d/artcraft.repo)
# No -y: with the key trusted ahead of time, nothing may need confirming.
out=$(dnf makecache --repo artcraft --refresh </dev/null 2>&1) || fail "$out"; echo "$out"
! echo "$out" | grep -qiE "is this ok|key not found|verification error" || fail "dnf asks about the key"
pass "dnf verifies the repository without asking"
dnf -q check-update texturecraft </dev/null || fail "phantom upgrade"; pass "no same-version upgrade"
setup rpm move free true; same /etc/yum.repos.d/artcraft.repo "$before"; pass "second run changes nothing"
mv /etc/yum.repos.d/artcraft.repo /tmp/
setup rpm move free true; [ ! -e /etc/yum.repos.d/artcraft.repo ] || fail "added again"; pass "a repository taken out stays out"
rm -r /var/lib/artcraft
sed "s/^\[artcraft\]/[mine]/" /tmp/artcraft.repo > /etc/yum.repos.d/mine.repo
setup rpm move free true; [ ! -e /etc/yum.repos.d/artcraft.repo ] || fail "added twice"; pass "a repository added under another name is left alone"
rm /etc/yum.repos.d/mine.repo; mv /tmp/artcraft.repo /etc/yum.repos.d/
curl -fsSLo /tmp/old.rpm "$OLD_RELEASE.rpm"
setup rpm move free rpm -U --oldpackage --nodeps /tmp/old.rpm
rc=0; dnf -q check-update texturecraft </dev/null >/dev/null || rc=$?
[ "$rc" = 100 ] || fail "no upgrade for an older version (dnf ended with $rc)"
# Pinned before the repository was there, and another app is installed now.
rm -r /etc/yum.repos.d/artcraft.repo /var/lib/artcraft
setup rpm "move:texturecraft cadcraft" free true; [ -e /etc/yum.repos.d/artcraft.repo ] || fail "no repository"
dnf -q versionlock list 2>/dev/null | grep -q texturecraft && lacks cadcraft dnf -q versionlock list || fail "other holds than for the installed package"
dnf -q check-update texturecraft </dev/null || fail "an upgrade for the pinned version"; pass "an app pinned earlier is held when the repository is added"
setup rpm move free rpm -U --oldpackage --replacepkgs --nodeps /tmp/old.rpm
lacks texturecraft dnf -q versionlock list || fail "still held"; pass "an update releases the hold of an app that is not pinned any more"
setup rpm move hold rpm -U --oldpackage --replacepkgs --nodeps /tmp/old.rpm
dnf -q versionlock list 2>/dev/null | grep -q texturecraft || fail "not held"; pass "a picked older version is held"
dnf -q check-update texturecraft </dev/null || fail "an upgrade for the picked version"; pass "the system upgrade leaves the picked version out"
# The two check-update calls are the proof: 100 without the hold, 0 with it. This upgrade may fail
# on a dependency (see the header), but it must not replace the package either.
dnf -y -q upgrade texturecraft >/dev/null 2>&1 || true
rpm -q --qf "%{VERSION}" texturecraft | grep -qx "$OLDER" || fail "upgraded"
stopped TERM 7 rpm /tmp/t.rpm; dnf -q versionlock list | grep -q texturecraft || fail "not held after SIGTERM"
stopped KILL 137 rpm /tmp/t.rpm; lacks texturecraft dnf -q versionlock list || fail "not released for the install"
setup rpm stay remove true; dnf -q versionlock list | grep -q texturecraft || fail "not held again"
dnf -q check-update texturecraft </dev/null || fail "an upgrade for the version held again"; pass "a stopped or killed install does not lose the hold"
setup rpm move free rpm -U --nodeps /tmp/t.rpm
lacks texturecraft dnf -q versionlock list && rpm -q --qf "%{VERSION}" texturecraft | grep -qx "$VERSION" || fail "still held"; pass "back on stable, the hold is released"
# Picking a version finds the lock that is there, so going back to stable does not release it.
dnf -q versionlock add texturecraft >/dev/null 2>&1; setup rpm move hold true /tmp/t.rpm; setup rpm move free true /tmp/t.rpm
dnf -q versionlock list | grep -q texturecraft || fail "released"; pass "a hold made by hand stays"
rm -r /var/lib/artcraft /etc/yum.repos.d/artcraft.repo; forget_key
echo another key > /etc/pki/rpm-gpg/RPM-GPG-KEY-artcraft
setup rpm move free true; trusted || fail "the built-in key is not trusted"
[ ! -e /etc/yum.repos.d/artcraft.repo ] && grep -qx "another key" /etc/pki/rpm-gpg/RPM-GPG-KEY-artcraft || fail "another key was trusted or replaced"
pass "another key is neither trusted nor replaced"
'

zypper_check='
zypper -qn in curl >/dev/null
curl -fsSLo /tmp/t.rpm "$RELEASE.rpm"
rpm_key_check
# As Craft installs on openSUSE (install::linux::install_command), with no key trusted
# beforehand: the script imports it first (craft-launcher#1834).
setup rpm move free zypper --non-interactive install --allow-unsigned-rpm --oldpackage /tmp/t.rpm >/dev/null
rpm -q texturecraft
identical /etc/zypp/repos.d/artcraft.repo /work/artcraft.repo || fail "another repo file"; pass "repo file matches the embedded descriptor"
before=$(sha256sum /etc/zypp/repos.d/artcraft.repo)
# No --gpg-auto-import-keys: the key must already be trusted.
out=$(zypper -n refresh artcraft 2>&1) || fail "$out"; echo "$out"
! echo "$out" | grep -qiE "trust|import|signature verification failed" || fail "zypper asks about the key"
pass "zypper verifies the repository without asking"
# --all: the repository index names no vendor, so zypper leaves its updates out of the plain list.
lacks texturecraft zypper -n list-updates --all -r artcraft || fail "phantom upgrade"; pass "no same-version upgrade"
setup rpm move free true; same /etc/zypp/repos.d/artcraft.repo "$before"; pass "second run changes nothing"
curl -fsSLo /tmp/old.rpm "$OLD_RELEASE.rpm"
setup rpm move free zypper --non-interactive install --allow-unsigned-rpm --oldpackage /tmp/old.rpm >/dev/null
zypper -n list-updates --all -r artcraft | grep -q texturecraft || fail "no upgrade for an older version"
# The same upgrade twice: without a hold it replaces the package, with one it does not. It names no
# package, as an update of the whole system: asked for a locked package by name, zypper reports a
# conflict and ends with 4. -r leaves out the packages of the image (see the header), and the vendor
# change is allowed because of the index (see above).
upgrade() { out=$(zypper -n up --allow-vendor-change -r artcraft 2>&1) || fail "zypper ended with $?: $out"; }
# Pinned before the repository was there, and another app is installed now.
rm -r /etc/zypp/repos.d/artcraft.repo /var/lib/artcraft
setup rpm "move:texturecraft cadcraft" free true; [ -e /etc/zypp/repos.d/artcraft.repo ] || fail "no repository"
zypper -n locks | grep -q texturecraft && lacks cadcraft zypper -n locks || fail "other holds than for the installed package"
upgrade; rpm -q --qf "%{VERSION}" texturecraft | grep -qx "$OLDER" || fail "upgraded: $out"; pass "an app pinned earlier is held when the repository is added"
# --force, as zypper itself runs rpm: the package and the image both own /usr/share/mime.
setup rpm move free rpm -U --force --nodeps /tmp/old.rpm
lacks texturecraft zypper -n locks || fail "still held"; pass "an update releases the hold of an app that is not pinned any more"
upgrade; rpm -q --qf "%{VERSION}" texturecraft | grep -qx "$VERSION" || fail "not upgraded without a hold: $out"
setup rpm move hold zypper --non-interactive install --allow-unsigned-rpm --oldpackage /tmp/old.rpm >/dev/null
zypper -n locks 2>/dev/null | grep -q texturecraft || fail "not held"; pass "a picked older version is held"
upgrade; rpm -q --qf "%{VERSION}" texturecraft | grep -qx "$OLDER" || fail "upgraded"; pass "the system upgrade kept the picked version"
out=$(zypper -n up --dry-run 2>&1) || fail "zypper ended with $?: $out"; pass "the hold does not stop an update of the whole system"
stopped TERM 7 rpm /tmp/t.rpm; zypper -n locks | grep -q texturecraft || fail "not held after SIGTERM"
stopped KILL 137 rpm /tmp/t.rpm; lacks texturecraft zypper -n locks || fail "not released for the install"
setup rpm stay remove true; zypper -n locks | grep -q texturecraft || fail "not held again"; pass "a stopped or killed install does not lose the hold"
setup rpm move free zypper --non-interactive install --allow-unsigned-rpm --oldpackage /tmp/t.rpm >/dev/null
lacks texturecraft zypper -n locks && rpm -q --qf "%{VERSION}" texturecraft | grep -qx "$VERSION" || fail "still held"; pass "back on stable, the hold is released"
# Picking a version finds the lock that is there, so going back to stable does not release it.
zypper -n addlock texturecraft >/dev/null; setup rpm move hold true /tmp/t.rpm; setup rpm move free true /tmp/t.rpm
zypper -n locks | grep -q texturecraft || fail "released"; pass "a hold made by hand stays"
zypper -n removelock texturecraft >/dev/null; rpm -e --nodeps texturecraft
rm -r /var/lib/artcraft /etc/zypp/repos.d/artcraft.repo; forget_key
echo another key > /etc/pki/rpm-gpg/RPM-GPG-KEY-artcraft
setup rpm move free zypper --non-interactive install --allow-unsigned-rpm --oldpackage /tmp/t.rpm >/dev/null
rpm -q texturecraft && trusted || fail "the package did not go in with the built-in key"
[ ! -e /etc/zypp/repos.d/artcraft.repo ] && grep -qx "another key" /etc/pki/rpm-gpg/RPM-GPG-KEY-artcraft || fail "another key was trusted or replaced"
pass "another key is neither trusted nor replaced"
'

arch_check='
# What a system upgrade would install, without its dependencies (see the header). `pacman -Qu` can not
# tell: it also ends with 1 when there is nothing to upgrade.
upgrades() { pacman -Su -dd --noconfirm --print --print-format "%n %v"; }
sed -i "s/^DownloadUser/#DownloadUser/" /etc/pacman.conf # rootless containers: see the header
pacman-key --init >/dev/null 2>&1; pacman-key --populate archlinux >/dev/null 2>&1
curl -fsSLo /tmp/t.pkg.tar.zst "$RELEASE.pkg.tar.zst"
orig=$(sha256sum < /etc/pacman.conf)
! setup arch move free false /tmp/t.pkg.tar.zst || fail "a failed install succeeded"
[ "$(sha256sum < /etc/pacman.conf)" = "$orig" ] && [ ! -e /var/lib/artcraft ] || fail "a failed install left something"; pass "a failed install adds nothing"
setup arch move free pacman -U -dd --noconfirm /tmp/t.pkg.tar.zst >/dev/null
pacman -Q ai.storyteller.texturecraft
identical /etc/pacman.d/artcraft.conf /work/artcraft.conf || fail "another artcraft.conf"; pass "artcraft.conf is the website file"
[ "$(sha256sum < /etc/pacman.conf.artcraft-backup)" = "$orig" ] || fail "no backup"; pass "pacman.conf backed up as it was"
pacman-conf --repo-list | grep -qx artcraft || fail "no repository"; pass "pacman reads the repository"
pacman -Sy || fail "not verified"; pass "pacman verifies the repository"
lacks craft upgrades || fail "phantom upgrade"; pass "no same-version upgrade"
before=$(sha256sum /etc/pacman.conf)
setup arch move free true; same /etc/pacman.conf "$before"
[ "$(grep -c "^Include = /etc/pacman.d/artcraft.conf" /etc/pacman.conf)" = 1 ] || fail "included twice"; pass "second run changes nothing"
curl -fsSLo /tmp/old.pkg.tar.zst "$OLD_RELEASE.pkg.tar.zst"
setup arch move free pacman -U -dd --noconfirm /tmp/old.pkg.tar.zst >/dev/null
out=$(upgrades) || fail "pacman ended with $?: $out"
echo "$out" | grep -q "^ai.storyteller.texturecraft ${VERSION}-" || fail "no upgrade for an older version: $out"
# Pinned before the repository was there, and another app is installed now.
sed -i "/artcraft.conf/d" /etc/pacman.conf; rm -r /etc/pacman.d/artcraft.conf /var/lib/artcraft
setup arch "move:ai.storyteller.texturecraft ai.storyteller.cadcraft" free true; pacman-conf --repo-list | grep -qx artcraft || fail "no repository"
[ "$(pacman-conf IgnorePkg)" = ai.storyteller.texturecraft ] || fail "other holds than for the installed package: $(pacman-conf IgnorePkg)"
pacman -Sy >/dev/null; lacks "^ai.storyteller.texturecraft " upgrades || fail "upgraded"; pass "an app pinned earlier is held when the repository is added"
setup arch move free pacman -U -dd --noconfirm /tmp/old.pkg.tar.zst >/dev/null
lacks "^ai.storyteller.texturecraft$" pacman-conf IgnorePkg || fail "still held"; pass "an update releases the hold of an app that is not pinned any more"
setup arch move hold pacman -U -dd --noconfirm /tmp/old.pkg.tar.zst >/dev/null
pacman-conf IgnorePkg | grep -qx ai.storyteller.texturecraft || fail "not held"; pass "a picked older version is held"
pacman -Q ai.storyteller.texturecraft | grep -q " ${OLDER}-" || fail "another version is installed"
lacks "^ai.storyteller.texturecraft " upgrades || fail "upgraded"; pass "the system upgrade keeps the picked version"
stopped TERM 7 arch /tmp/t.pkg.tar.zst; stopped KILL 137 arch /tmp/t.pkg.tar.zst
pacman-conf IgnorePkg | grep -qx ai.storyteller.texturecraft || fail "not held"; pass "a stopped or killed install does not lose the hold"
setup arch move free pacman -U -dd --noconfirm /tmp/t.pkg.tar.zst >/dev/null
lacks "^ai.storyteller.texturecraft$" pacman-conf IgnorePkg && pacman -Q ai.storyteller.texturecraft | grep -q " ${VERSION}-" || fail "still held"; pass "back on stable, the hold is released"
pacman-conf --repo-list | grep -qx artcraft || fail "no repository"; pass "pacman.conf still reads after the hold came and went"
sed -i "/artcraft.conf/d" /etc/pacman.conf; rm /etc/pacman.d/artcraft.conf
setup arch move free true; lacks "^artcraft$" pacman-conf --repo-list || fail "added again"; pass "a repository taken out stays out"
'

# $CHECKS is `yes` in the container whose Flatpak checks an OCI remote's signatures.
flatpak_check='
flatpak --version
id=ai.storyteller.texturecraft
curl -fsSLo /tmp/old.flatpak "$OLD_RELEASE.flatpak"
curl -fsSLo /tmp/t.flatpak "$RELEASE.flatpak"
flatpak config --system --set languages en
flatpak remote-add --system flathub https://dl.flathub.org/repo/flathub.flatpakrepo
origin() { flatpak info --system --show-origin "$id"; }
flatpak install --system -y --noninteractive --bundle /tmp/old.flatpak
case "$(origin)" in *-origin) ;; *) fail "the bundle has the origin $(origin)" ;; esac
ref=$(flatpak info --system --show-ref "$id")
update() { # script result: updates the app with the script, which reports the result
    script=$(cat "$1")
    out=$(sh -c "$script" sh "$script" "$(command -v flatpak)" --system "$ref" "$VERSION" "$id" /tmp/t.flatpak) || fail "the update failed"
    [ "$out" = "$2" ] || fail "$out instead of $2"
    flatpak info --system "$id" | grep -q "Version: $VERSION\$" || fail "another version is installed"
}
on_bundle() {
    case "$(origin)" in *-origin) ;; *) fail "the app is on $(origin)" ;; esac
    lacks "^artcraft-oci$" flatpak remotes --system --columns=name || fail "the remote is still there"
}

gpg --batch --quiet --passphrase "" --quick-generate-key other@example.com ed25519 sign never
other=$(gpg --export other@example.com | base64 | tr -d "\n")
sed "s|^GPGKey=.*|GPGKey=$other|" /work/flatpak-system.sh > /tmp/other-key.sh
[ "$(grep -c "^GPGKey=$other\$" /tmp/other-key.sh)" = 1 ] || fail "the key was not replaced"
update /tmp/other-key.sh ARTCRAFT-BUNDLE; on_bundle; pass "with another key, the bundle goes in"

if [ "$CHECKS" = yes ]; then
    update /work/flatpak-system.sh ARTCRAFT-MIGRATED
    [ "$(origin)" = artcraft-oci ] || fail "the app is on $(origin)"; pass "with the release key, the app moves"
else
    update /work/flatpak-system.sh ARTCRAFT-BUNDLE; on_bundle; pass "a Flatpak that checks no signatures keeps the bundle"
fi
'

run() { # name image check [podman options...]
    local name=$1 image=$2 check=$3
    shift 3
    echo "=== $name ($image)"
    podman run --rm --pull=newer -v "$work:/work:ro,Z" -e RELEASE="$release" -e OLD_RELEASE="$old_release" -e OLDER="$older" -e VERSION="$version" "$@" "$image" bash -c "$common$check"
}

status=0
for target in "${@:-debian ubuntu fedora opensuse arch flatpak-old flatpak}"; do
    for t in $target; do
        case $t in
        debian) run debian docker.io/library/debian:trixie "$apt_check" || status=1 ;;
        ubuntu) run ubuntu docker.io/library/ubuntu:26.04 "$apt_check" || status=1 ;;
        fedora) run fedora docker.io/library/fedora:latest "$dnf_check" || status=1 ;;
        opensuse) run opensuse docker.io/opensuse/tumbleweed:latest "$zypper_check" || status=1 ;;
        arch) run arch docker.io/library/archlinux:latest "$arch_check" || status=1 ;;
        # Flatpak needs bubblewrap's namespaces, so these two are privileged.
        flatpak-old)
            run flatpak-old docker.io/library/ubuntu:22.04 \
                "export DEBIAN_FRONTEND=noninteractive; apt-get -qq update; apt-get -qq install -y curl ca-certificates gnupg dbus flatpak >/dev/null; $flatpak_check" \
                --privileged -e CHECKS=no || status=1
            ;;
        flatpak)
            run flatpak docker.io/library/fedora:latest "dnf -y -q install curl gnupg2 dbus-daemon dbus-tools flatpak >/dev/null; $flatpak_check" \
                --privileged -e CHECKS=yes || status=1
            ;;
        *) echo "unknown target $t" >&2; status=2 ;;
        esac
    done
done
exit "$status"
