# shellcheck shell=sh disable=SC2015,SC2329
# SC2329: the setup functions are called by name ("artcraft_add_$format"). SC2015: in every
# `a && b || cleanup` here, cleanup is meant to run when either a or b fails.
# No awk here: a minimal openSUSE has none, and a lock someone made by hand would go unnoticed.
# Runs as root through pkexec, after the variables `repo::SETUP_SCRIPT` puts in front of it:
#   sh -c "$script" sh <deb|rpm|arch> <move|stay> <hold|free|remove> <command...>
# It runs the command, and when that succeeds and `move` is given it points the package manager at
# the ArtCraft repository, so the system's own updates (apt, dnf, zypper, pacman, a software
# centre) keep the app current from then on. A repository someone already added, under any
# name and enabled or not, is left exactly as it is, and one someone took out again stays out.
# Setting the repository up never fails the command: the command's exit status is the script's.
#
# `hold` keeps the installed packages at their version, so the system's updates don't replace a
# version picked in ArtCraft; `free` lets them update again; `remove` is for a command that
# removes packages. The packages are read from the package files the command ends with, or for
# `remove` from the names. Only a hold this script made (a marker in $artcraft_held) is ever
# released: one someone made by hand stays. A hold stops the package tool changing the package,
# so ours is released for the command and made again afterwards when the command fails.
umask 022
artcraft_state=/var/lib/artcraft
artcraft_format=$1 artcraft_move=$2 artcraft_want=$3
artcraft_held=$artcraft_state/held/$artcraft_format
shift 3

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

# For each format, `artcraft_has_` says whether the repository is there in any form, and
# `artcraft_add_` adds it: 2 when a file of someone's own (a mirror) is in its place, 3 when this
# system has no place for it.
artcraft_has_deb() {
    artcraft_mentions 'getartcraft\.com/apt' /etc/apt/sources.list /etc/apt/sources.list.d/*.list /etc/apt/sources.list.d/*.sources
}
artcraft_add_deb() {
    [ -d /etc/apt ] || return 3
    [ ! -e /etc/apt/sources.list.d/artcraft.sources ] || return 2
    mkdir -p /etc/apt/keyrings /etc/apt/sources.list.d && chmod 755 /etc/apt/keyrings || return 1
    [ -e /etc/apt/keyrings/artcraft.gpg ] || artcraft_put /etc/apt/keyrings/artcraft.gpg "$ARTCRAFT_KEYRING_B64" b64 || return 1
    artcraft_put /etc/apt/sources.list.d/artcraft.sources "$ARTCRAFT_APT_SOURCES"
}

artcraft_zypper() { # whether zypper, not dnf, updates this system
    command -v zypper >/dev/null 2>&1 && [ -d /etc/zypp/repos.d ] || return 1
    command -v dnf >/dev/null 2>&1 || return 0
    grep -Eq '^ID(_LIKE)?=.*suse' /etc/os-release 2>/dev/null
}
artcraft_rpm_dir() { if artcraft_zypper; then echo /etc/zypp/repos.d; else echo /etc/yum.repos.d; fi; }
artcraft_has_rpm() {
    dir=$(artcraft_rpm_dir)
    artcraft_mentions 'getartcraft\.com/rpm' "$dir"/*.repo || artcraft_mentions '^[[:space:]]*\[artcraft\][[:space:]]*$' "$dir"/*.repo
}
artcraft_add_rpm() {
    dir=$(artcraft_rpm_dir)
    [ -d "$dir" ] || return 3
    [ ! -e "$dir/artcraft.repo" ] || return 2
    artcraft_put "$dir/artcraft.repo" "$ARTCRAFT_RPM_REPO"
}

artcraft_rpm_key=/etc/pki/rpm-gpg/RPM-GPG-KEY-artcraft
artcraft_trusted_keys() { # the release key's entries in rpm's database
    rpm -q gpg-pubkey --qf '%{NAME}-%{VERSION}-%{RELEASE}\n' 2>/dev/null | grep -i "$(printf '%s' "$ARTCRAFT_FINGERPRINT" | tail -c 8)"
}
artcraft_trust_rpm_key() {
    # Before the install: zypper refuses a signed package whose key rpm doesn't know, even
    # with --allow-unsigned-rpm (craft-launcher#1834). rpm-ostree's read-only rpm database
    # refuses the import; it takes the key from the .repo file instead.
    mkdir -p /etc/pki/rpm-gpg || return 1
    if [ ! -e "$artcraft_rpm_key" ]; then
        artcraft_put "$artcraft_rpm_key" "$ARTCRAFT_KEY_ASC" || return 1
        key_written=yes
    fi
    if ! artcraft_trusted_keys >/dev/null; then
        rpm --import "$artcraft_rpm_key" >/dev/null 2>&1 && key_trusted=yes
    fi
}
artcraft_forget_rpm_key() { # what artcraft_trust_rpm_key did, for a failed install
    if [ -n "$key_trusted" ]; then
        for key in $(artcraft_trusted_keys); do rpm -e "$key" >/dev/null 2>&1; done
    fi
    [ -z "$key_written" ] || rm -f "$artcraft_rpm_key"
}
artcraft_trust_dnf() {
    # dnf checks repository metadata against a keyring of its own, not rpm's: until one refresh
    # has trusted the key, every refresh asks about it, and without an answer it skips the
    # repository silently. That refresh needs the network, so each update tries it again until
    # it has worked, and gives up after 30 seconds so a blocked network can't hold the update.
    for keyring in /var/cache/libdnf5/artcraft-*/pubring /var/cache/dnf/artcraft-*/pubring; do
        [ -e "$keyring" ] && return 0
    done
    ! artcraft_zypper && grep -qx 'enabled=1' /etc/yum.repos.d/artcraft.repo 2>/dev/null && command -v dnf >/dev/null 2>&1 || return 0
    timeout 30 dnf -y -q makecache --repo artcraft >/dev/null 2>&1 || true
}

# Runs pacman.conf through a command. The result replaces the file only when pacman still reads it,
# with the given repository in it unless that is empty, and when nobody changed the file in the
# meantime.
artcraft_edit_pacman_conf() { # repository command...
    expected=$1
    shift
    before=$(sha256sum < /etc/pacman.conf) || return 1
    conf=$(mktemp /etc/pacman.conf.XXXXXX) || return 1
    "$@" < /etc/pacman.conf > "$conf" && chmod 644 "$conf" \
        && repositories=$(pacman-conf --config "$conf" --repo-list 2>/dev/null) \
        && { [ -z "$expected" ] || printf '%s\n' "$repositories" | grep -qx "$expected"; } \
        && [ "$(sha256sum < /etc/pacman.conf)" = "$before" ] \
        && mv -f "$conf" /etc/pacman.conf || { rm -f "$conf"; return 1; }
}

# Marks a setup that was stopped between artcraft.conf and the Include line: only that one is
# continued. An artcraft.conf that nothing includes is otherwise a repository someone turned off.
artcraft_pending=$artcraft_state/pacman-setup-pending
artcraft_has_arch() {
    pacman-conf --repo-list 2>/dev/null | grep -qx artcraft && return 0
    [ ! -e "$artcraft_pending" ] && artcraft_mentions 'getartcraft\.com/arch' /etc/pacman.conf /etc/pacman.d/*.conf
}
artcraft_with_include() { # grep ends the last line when the file doesn't, and gives 1 for an empty file
    { grep '' || [ $? -eq 1 ]; } && echo 'Include = /etc/pacman.d/artcraft.conf'
}
artcraft_add_arch() {
    [ -f /etc/pacman.conf ] && command -v pacman-key >/dev/null 2>&1 || return 3
    [ ! -e /etc/pacman.d/artcraft.conf ] || [ -e "$artcraft_pending" ] || return 2
    # The key goes into pacman's keyring first: an [artcraft] section pacman can't verify would
    # stop every `pacman -Syu` on this machine.
    key=$(mktemp) || return 1
    printf '%s' "$ARTCRAFT_KEY_ASC" > "$key" && pacman-key --add "$key" >/dev/null 2>&1 \
        && pacman-key --lsign-key "$ARTCRAFT_FINGERPRINT" >/dev/null 2>&1 || { rm -f "$key"; return 1; }
    rm -f "$key"
    mkdir -p "$artcraft_state" && : > "$artcraft_pending" || return 1
    artcraft_put /etc/pacman.d/artcraft.conf "$ARTCRAFT_PACMAN_CONF" || return 1
    [ -e /etc/pacman.conf.artcraft-backup ] || cp -p /etc/pacman.conf /etc/pacman.conf.artcraft-backup || return 1
    artcraft_edit_pacman_conf artcraft artcraft_with_include
}

artcraft_set_up() {
    seen=$artcraft_state/repository-$artcraft_format
    if ! "artcraft_has_$artcraft_format"; then
        # It was there once and is gone: someone took it out.
        [ ! -e "$seen" ] || return 0
        "artcraft_add_$artcraft_format"
        case $? in
            0) ;;
            # Someone set it up another way. If they take that out later, it stays out too.
            2) mkdir -p "$artcraft_state" && : > "$seen"; return ;;
            # This system has no such package tool.
            3) return 0 ;;
            *) return 1 ;;
        esac
    fi
    mkdir -p "$artcraft_state" && : > "$seen" || return 1
    case "$artcraft_format" in
        rpm) artcraft_trust_dnf ;;
        arch) rm -f "$artcraft_pending" ;;
    esac
}

# Holds, per package tool. `artcraft_hold_` returns 2 for a package that is held already, and
# another non-zero status when the tool can't hold (no versionlock).
artcraft_hold_deb() {
    held=$(apt-mark showhold) || return 1
    printf '%s\n' "$held" | grep -Fxq -- "$1" && return 2
    apt-mark hold "$1" >/dev/null
}
artcraft_free_deb() { apt-mark unhold "$1" >/dev/null; }
artcraft_hold_rpm() {
    name=$(printf '%s' "$1" | sed 's/[.+]/[&]/g') || return 1
    if artcraft_zypper; then
        locks=$(zypper -n -q locks) || return 1
        # A table: number | name | type | repository | comment.
        printf '%s\n' "$locks" | grep -Eq "^[^|]*[|][[:space:]]*${name}[[:space:]]*([|]|\$)" && return 2
        zypper -n -q addlock "$1" >/dev/null
    else
        locks=$(dnf -q versionlock list 2>/dev/null) || return 1
        # DNF 4 lists name-epoch:version-release.arch. DNF 5 lists a package name
        # followed by its conditions. Only that suffix may follow, never the rest of a sibling's name.
        printf '%s\n' "$locks" | grep -Eq \
            -e "^[[:space:]]*$name(-[^-[:space:]]+-[^-[:space:]]+[.][^-.[:space:]]+)?([[:space:]]|\$)" \
            -e "^[[:space:]]*Package[[:space:]]+name:[[:space:]]+$name([[:space:]]|\$)" && return 2
        dnf -q versionlock add "$1" >/dev/null 2>&1
    fi
}
artcraft_free_rpm() {
    if artcraft_zypper; then zypper -n -q removelock "$1" >/dev/null; else dnf -q versionlock delete "$1" >/dev/null 2>&1; fi
}
artcraft_hold_arch() {
    held=$(pacman-conf IgnorePkg) || return 1
    printf '%s\n' "$held" | grep -Fxq -- "$1" && return 2
    # Below the first [options] line only.
    artcraft_edit_pacman_conf '' sed -e '0,/^\[options\]/{/^\[options\]/a IgnorePkg = '"$1" -e '}' \
        && grep -Fqx "IgnorePkg = $1" /etc/pacman.conf
}
artcraft_free_arch() { artcraft_edit_pacman_conf '' grep -vxF -- "IgnorePkg = $1"; }

artcraft_packages() { # command...: the names of the packages it installs, or may remove
    for arg do
        case "$artcraft_want:$arg" in
            remove:*) name=$arg ;;
            *:/*.deb) name=$(dpkg-deb -f "$arg" Package 2>/dev/null) ;;
            *:/*.rpm) name=$(rpm -qp --qf '%{NAME}' "$arg" 2>/dev/null) ;;
            *:/*.pkg.tar.*) name=$(pacman -Qqp "$arg" 2>/dev/null) ;;
            *) continue ;;
        esac
        # Nothing a package tool could read as an option, and nothing that leaves the marker folder.
        case "$name" in '' | [.-]* | *[!A-Za-z0-9._+-]*) continue ;; esac
        printf '%s\n' "$name"
    done
}

packages=$(LC_ALL=C; artcraft_packages "$@")
released=
for package in $packages; do
    if [ -e "$artcraft_held-$package" ] && "artcraft_free_$artcraft_format" "$package"; then
        released="$released $package"
    fi
done
key_written=
key_trusted=
case "$artcraft_format:$artcraft_want:$artcraft_move" in
    rpm:remove:*) ;;
    rpm:*:move) artcraft_trust_rpm_key || true ;;
    # zypper needs the key for the package itself.
    rpm:*) if artcraft_zypper; then artcraft_trust_rpm_key || true; fi ;;
esac
"$@"
status=$?
if [ "$status" -ne 0 ]; then
    for package in $released; do
        if ! "artcraft_hold_$artcraft_format" "$package"; then
            rm -f "$artcraft_held-$package"
            echo "Couldn't restore the hold on $package." >&2
        fi
    done
    artcraft_forget_rpm_key
    exit "$status"
fi
for package in $released; do rm -f "$artcraft_held-$package"; done
if [ "$artcraft_want" = hold ]; then
    for package in $packages; do
        if "artcraft_hold_$artcraft_format" "$package"; then
            mkdir -p "$artcraft_state/held" && ( : > "$artcraft_held-$package" ) && continue
            "artcraft_free_$artcraft_format" "$package"
        elif [ "$?" -eq 2 ]; then
            continue
        fi
        artcraft_move=stay
        echo "Couldn't keep $package at this version, so the ArtCraft package repository isn't added." >&2
    done
fi
if [ "$artcraft_move" = move ]; then
    artcraft_set_up || echo "Couldn't add the ArtCraft package repository; the app still updates through ArtCraft." >&2
fi
exit 0
