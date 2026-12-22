# shellcheck shell=sh disable=SC2015,SC2329
# SC2329: the setup functions are called by name ("artcraft_$format"). SC2015: in every
# `a && b || cleanup` here, cleanup is meant to run when either a or b fails.
# Runs as root through pkexec, after the variables `repo::setup_script` puts in front of it:
#   sh -c "$script" sh <deb|rpm|arch> <install command...>
# It runs the install command, and when that succeeds it points the package manager at the
# ArtCraft repository, so the system's own updates (apt, dnf, zypper, pacman, a software
# centre) keep the app current from then on. A repository someone already added, under any
# name and enabled or not, is left exactly as it is. Setting the repository up never fails the
# install: the install's own exit status is the script's.

artcraft_put() { # path content [b64]: write a 0644 file whole or not at all
    tmp=$(mktemp "$1.XXXXXX") || return 1
    if [ "${3:-}" = b64 ]; then
        printf '%s' "$2" | base64 -d > "$tmp"
    else
        printf '%s' "$2" > "$tmp"
    fi && chmod 644 "$tmp" && mv -f "$tmp" "$1" || { rm -f "$tmp"; return 1; }
}

artcraft_mentions() { # pattern files...: whether any existing file mentions the repository
    pattern=$1
    shift
    for f do
        [ -f "$f" ] && grep -q "$pattern" "$f" && return 0
    done
    return 1
}

artcraft_deb() {
    [ -d /etc/apt ] || return 0
    artcraft_mentions 'getartcraft\.com/apt' /etc/apt/sources.list /etc/apt/sources.list.d/*.list /etc/apt/sources.list.d/*.sources && return 0
    mkdir -p /etc/apt/keyrings /etc/apt/sources.list.d && chmod 755 /etc/apt/keyrings || return 1
    [ -e /etc/apt/keyrings/artcraft.gpg ] || artcraft_put /etc/apt/keyrings/artcraft.gpg "$ARTCRAFT_KEYRING_B64" b64 || return 1
    [ -e /etc/apt/sources.list.d/artcraft.sources ] || artcraft_put /etc/apt/sources.list.d/artcraft.sources "$ARTCRAFT_APT_SOURCES"
}

artcraft_rpm_key() {
    # Before the install too: zypper refuses a signed package whose key rpm doesn't know, even
    # with --allow-unsigned-rpm (craft-launcher#1834). rpm-ostree's read-only rpm database
    # refuses the import; it takes the key from the .repo file instead.
    mkdir -p /etc/pki/rpm-gpg || return 1
    [ -e /etc/pki/rpm-gpg/RPM-GPG-KEY-artcraft ] || artcraft_put /etc/pki/rpm-gpg/RPM-GPG-KEY-artcraft "$ARTCRAFT_KEY_ASC" || return 1
    rpm --import /etc/pki/rpm-gpg/RPM-GPG-KEY-artcraft >/dev/null 2>&1
}

artcraft_rpm() {
    if [ -d /etc/zypp/repos.d ] && command -v zypper >/dev/null 2>&1; then
        dir=/etc/zypp/repos.d
    elif [ -d /etc/yum.repos.d ]; then
        dir=/etc/yum.repos.d
    else
        return 0
    fi
    if ! artcraft_mentions 'getartcraft\.com/rpm' "$dir"/*.repo; then
        [ -e "$dir/artcraft.repo" ] || artcraft_put "$dir/artcraft.repo" "$ARTCRAFT_RPM_REPO" || return 1
    fi
    # dnf checks repository metadata against a keyring of its own, not rpm's: until one refresh
    # has trusted the key, every refresh asks about it, and without an answer it skips the
    # repository silently. That refresh needs the network, so each update tries it again until
    # it has worked, and gives up after 30 seconds so a blocked network can't hold the update.
    trusted=
    for keyring in /var/cache/libdnf5/artcraft-*/pubring /var/cache/dnf/artcraft-*/pubring; do
        [ -e "$keyring" ] && trusted=yes
    done
    if [ "$dir" = /etc/yum.repos.d ] && [ -e "$dir/artcraft.repo" ] && [ -z "$trusted" ] && command -v dnf >/dev/null 2>&1; then
        timeout 30 dnf -y -q makecache --repo artcraft >/dev/null 2>&1 || true
    fi
}

artcraft_arch() {
    [ -f /etc/pacman.conf ] && command -v pacman-key >/dev/null 2>&1 || return 0
    pacman-conf --repo-list 2>/dev/null | grep -qx artcraft && return 0
    # Added under another name: leave it. Our own artcraft.conf without its Include line (a
    # setup someone stopped half-way) still gets the line.
    artcraft_mentions 'getartcraft\.com/arch' /etc/pacman.conf /etc/pacman.d/*.conf && ! [ -f /etc/pacman.d/artcraft.conf ] && return 0
    # The key goes into pacman's keyring first: an [artcraft] section pacman can't verify would
    # stop every `pacman -Syu` on this machine.
    key=$(mktemp) || return 1
    printf '%s' "$ARTCRAFT_KEY_ASC" > "$key" && pacman-key --add "$key" >/dev/null 2>&1 \
        && pacman-key --lsign-key "$ARTCRAFT_FINGERPRINT" >/dev/null 2>&1 || { rm -f "$key"; return 1; }
    rm -f "$key"
    [ -e /etc/pacman.d/artcraft.conf ] || artcraft_put /etc/pacman.d/artcraft.conf "$ARTCRAFT_PACMAN_CONF" || return 1
    [ -e /etc/pacman.conf.artcraft-backup ] || cp -p /etc/pacman.conf /etc/pacman.conf.artcraft-backup || return 1
    conf=$(mktemp /etc/pacman.conf.XXXXXX) || return 1
    { cat /etc/pacman.conf && [ -z "$(tail -c 1 /etc/pacman.conf)" ] || echo; printf 'Include = /etc/pacman.d/artcraft.conf\n'; } > "$conf" \
        && chmod 644 "$conf" || { rm -f "$conf"; return 1; }
    # Only a pacman.conf pacman still reads, with the new repository in it, replaces the old one.
    if pacman-conf --config "$conf" --repo-list 2>/dev/null | grep -qx artcraft; then
        mv -f "$conf" /etc/pacman.conf
    else
        rm -f "$conf"
        return 1
    fi
}

artcraft_format=$1
shift
if [ "$artcraft_format" = rpm ]; then
    ( umask 022; artcraft_rpm_key ) || true
fi
"$@"
status=$?
if [ "$status" -eq 0 ]; then
    ( umask 022; "artcraft_$artcraft_format" ) || echo "Couldn't add the ArtCraft package repository; the app still updates through ArtCraft." >&2
fi
exit "$status"
