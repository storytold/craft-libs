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
# released: one someone made by hand stays. Except on Arch, a hold stops the package tool changing
# the package, so ours is released for the command and made again when the command fails.
#
# `move:<package> <package>...` names packages of apps pinned earlier. Those that are installed are
# held before the repository is added, because it would replace them. When one can't be held, none is
# and the repository stays out. These holds are like the ones above: the next install, update or
# removal of the package through ArtCraft releases them once the app isn't pinned any more.
#
# A command that fails, and HUP, INT, PIPE or TERM, undo what the script did before the command: the
# script waits for a running command, then goes by its status. Nothing can undo it after SIGKILL or a
# power loss. Records in $artcraft_state (`released-<format>-<package>` and `key-added`) say what
# was left, and the next run for the same format puts it right: until then the package is not held,
# and rpm trusts the release key. What such a run leaves without a record: a version it was picking
# for the first time isn't held yet, or on Arch the version before it is held. A hold whose marker
# wasn't written yet counts as one made by hand.
umask 022
artcraft_state=/var/lib/artcraft
artcraft_format=$1 artcraft_move=${2%%:*} artcraft_want=$3
case "$2" in *:*) artcraft_pinned=${2#*:} ;; *) artcraft_pinned= ;; esac
artcraft_held=$artcraft_state/held/$artcraft_format
artcraft_released=$artcraft_state/released-$artcraft_format
shift 3

artcraft_put() { # path content [b64]: write a 0644 file whole or not at all
    tmp=$(mktemp "$1.XXXXXX") || return 1
    if [ "${3:-}" = b64 ]; then
        printf '%s' "$2" | base64 -d > "$tmp"
    else
        printf '%s' "$2" > "$tmp"
    fi && chmod 644 "$tmp" && mv -f "$tmp" "$1" || { rm -f "$tmp"; return 1; }
}

artcraft_same() { # path content [b64]: whether the file has exactly this content
    [ -f "$1" ] && there=$(sha256sum < "$1") || return 1
    if [ "${3:-}" = b64 ]; then
        built_in=$(printf '%s' "$2" | base64 -d | sha256sum)
    else
        built_in=$(printf '%s' "$2" | sha256sum)
    fi
    [ "$there" = "$built_in" ]
}

# A subshell, because a redirection that fails after `:` ends the shell it runs in.
artcraft_mark() { mkdir -p "${1%/*}" && ( : > "$1" ); }

artcraft_record() { # path text...: writes down, on the disk, what this run is about to change
    record=$1
    shift
    mkdir -p "$artcraft_state" && artcraft_put "$record" "$$ $*" || return 1
    sync "$record" "$artcraft_state" 2>/dev/null || true
}
artcraft_running() { # pid: whether another run of this script, which will undo its own changes, has it
    [ "$1" != "$$" ] && grep -aq ARTCRAFT_FINGERPRINT "/proc/$1/cmdline" 2>/dev/null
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
    if [ ! -e /etc/apt/keyrings/artcraft.gpg ]; then
        artcraft_put /etc/apt/keyrings/artcraft.gpg "$ARTCRAFT_KEYRING_B64" b64 || return 1
    elif ! artcraft_same /etc/apt/keyrings/artcraft.gpg "$ARTCRAFT_KEYRING_B64" b64; then
        # Another source can use it, so it's neither trusted nor replaced.
        echo "/etc/apt/keyrings/artcraft.gpg isn't the ArtCraft release key." >&2
        return 1
    fi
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
    # The repository trusts the key in this file.
    if ! artcraft_same "$artcraft_rpm_key" "$ARTCRAFT_KEY_ASC"; then
        echo "$artcraft_rpm_key isn't the ArtCraft release key." >&2
        return 1
    fi
    artcraft_put "$dir/artcraft.repo" "$ARTCRAFT_RPM_REPO"
}

artcraft_rpm_key=/etc/pki/rpm-gpg/RPM-GPG-KEY-artcraft
artcraft_key_added=$artcraft_state/key-added
artcraft_trusted_keys() { # the release key's entries in rpm's database
    rpm -q gpg-pubkey --qf '%{NAME}-%{VERSION}-%{RELEASE}\n' 2>/dev/null | grep -i "$(printf '%s' "$ARTCRAFT_FINGERPRINT" | tail -c 8)"
}
artcraft_trust_rpm_key() {
    # Before the install: zypper refuses a signed package whose key rpm doesn't know, even
    # with --allow-unsigned-rpm (craft-launcher#1834). rpm-ostree's read-only rpm database
    # refuses the import; it takes the key from the .repo file instead.
    # A file that is there already can hold any key, so rpm gets a copy of the built-in one.
    add=
    [ -e "$artcraft_rpm_key" ] || add='file'
    artcraft_trusted_keys >/dev/null || add="$add trusted"
    [ -n "$add" ] || return 0
    artcraft_record "$artcraft_key_added" "$add" || return 1
    key_added=$add
    case "$add" in
        file*) mkdir -p /etc/pki/rpm-gpg && artcraft_put "$artcraft_rpm_key" "$ARTCRAFT_KEY_ASC" || return 1 ;;
    esac
    case "$add" in
        *trusted)
            key=$(mktemp) || return 1
            printf '%s' "$ARTCRAFT_KEY_ASC" > "$key" && rpm --import "$key" >/dev/null 2>&1
            rm -f "$key"
            ;;
    esac
}
artcraft_forget_rpm_key() { # [file] [trusted]: undoes what artcraft_trust_rpm_key added
    # Unless a repository someone or another install added in the meantime reads the key from the file.
    if ! artcraft_mentions 'RPM-GPG-KEY-artcraft' "$(artcraft_rpm_dir)"/*.repo; then
        for added do
            case "$added" in
                file) if artcraft_same "$artcraft_rpm_key" "$ARTCRAFT_KEY_ASC"; then rm -f "$artcraft_rpm_key"; fi ;;
                trusted) for key in $(artcraft_trusted_keys); do rpm -e "$key" >/dev/null 2>&1; done ;;
            esac
        done
    fi
    rm -f "$artcraft_key_added"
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
    # -y trusts whatever key the file names, so only for the built-in key.
    [ "$(grep '^[[:space:]]*gpgkey' /etc/yum.repos.d/artcraft.repo)" = "gpgkey=file://$artcraft_rpm_key" ] \
        && artcraft_same "$artcraft_rpm_key" "$ARTCRAFT_KEY_ASC" || return 0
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
    artcraft_mark "$artcraft_pending" || return 1
    artcraft_put /etc/pacman.d/artcraft.conf "$ARTCRAFT_PACMAN_CONF" || return 1
    [ -e /etc/pacman.conf.artcraft-backup ] || cp -p /etc/pacman.conf /etc/pacman.conf.artcraft-backup || return 1
    artcraft_edit_pacman_conf artcraft artcraft_with_include
}

artcraft_set_up() {
    seen=$artcraft_state/repository-$artcraft_format
    if ! "artcraft_has_$artcraft_format"; then
        # It was there once and is gone: someone took it out.
        [ ! -e "$seen" ] || return 0
        # A signal between a hold and its marker would leave a hold that nothing releases.
        trap '' HUP INT PIPE TERM
        artcraft_hold_pinned || { artcraft_free_pinned; return 0; }
        trap : HUP INT PIPE TERM
        "artcraft_add_$artcraft_format"
        added=$?
        [ "$added" -eq 0 ] || artcraft_free_pinned
        case $added in
            0) ;;
            # Someone set it up another way. If they take that out later, it stays out too.
            2) artcraft_mark "$seen"; return ;;
            # This system has no such package tool.
            3) return 0 ;;
            *) return 1 ;;
        esac
    fi
    artcraft_mark "$seen" || return 1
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

# The names of all installed packages. Asked about one package, the tools give the same status for one
# that isn't installed and for a database they can't read. dpkg also knows packages that were removed.
artcraft_installed_deb() {
    known=$(dpkg-query -W -f "\${Package} \${db:Status-Status}\n") || return 1
    printf '%s\n' "$known" | sed -e '/ not-installed$/d' -e '/ config-files$/d' -e 's/ .*//'
}
artcraft_installed_rpm() { rpm -qa --qf '%{NAME}\n'; }
artcraft_installed_arch() { pacman -Qq; }

artcraft_hold_pinned() { # holds the installed packages of $artcraft_pinned; fails at the first it can't hold
    held_pinned=
    [ -n "$artcraft_pinned" ] || return 0
    if ! installed=$("artcraft_installed_$artcraft_format"); then
        echo "Couldn't read which pinned apps are installed, so the ArtCraft package repository isn't added." >&2
        return 1
    fi
    for package in $artcraft_pinned; do
        printf '%s\n' "$installed" | grep -Fxq -- "$package" || continue
        "artcraft_hold_$artcraft_format" "$package"
        case $? in
            0)
                if artcraft_mark "$artcraft_held-$package"; then
                    held_pinned="$held_pinned $package"
                    continue
                fi
                "artcraft_free_$artcraft_format" "$package"
                ;;
            2) continue ;;
        esac
        echo "Couldn't keep $package at its version, so the ArtCraft package repository isn't added." >&2
        return 1
    done
}
artcraft_free_pinned() { # the holds artcraft_hold_pinned made, when the repository isn't added
    trap '' HUP INT PIPE TERM
    # Unless another run added it in the meantime: that one found the packages held and left them so.
    ! "artcraft_has_$artcraft_format" || return 0
    for package in $held_pinned; do
        # A hold that can't be released keeps its marker, so the package's next update releases it.
        if "artcraft_free_$artcraft_format" "$package"; then rm -f "$artcraft_held-$package"; fi
    done
}

artcraft_packages() { # command...: <name>=<version> of the packages it installs, <name>= of those it may remove
    for arg do
        version=
        case "$artcraft_want:$arg" in
            remove:*) name=$arg ;;
            *:/*.deb)
                name=$(dpkg-deb -f "$arg" Package 2>/dev/null)
                version=$(dpkg-deb -f "$arg" Version 2>/dev/null)
                ;;
            *:/*.rpm)
                name=$(rpm -qp --qf '%{NAME}' "$arg" 2>/dev/null)
                version=$(rpm -qp --qf "$artcraft_rpm_version" "$arg" 2>/dev/null)
                ;;
            *:/*.pkg.tar.*) name=$(pacman -Qqp "$arg" 2>/dev/null) ;;
            *) continue ;;
        esac
        # Nothing a package tool could read as an option, and nothing that leaves the marker folder.
        case "$name" in '' | [.-]* | *[!A-Za-z0-9._+-]*) continue ;; esac
        case "$version" in *[!A-Za-z0-9._+~^:-]*) version= ;; esac
        printf '%s\n' "$name=$version"
    done
}

# The version of an installed package, a line for each architecture. Nothing asks for it on Arch.
artcraft_rpm_version='%{EPOCHNUM}:%{VERSION}-%{RELEASE}.%{ARCH}\n'
artcraft_version_deb() { dpkg-query -W -f "\${Version}\n" "$1" 2>/dev/null; }
artcraft_version_rpm() { rpm -q --qf "$artcraft_rpm_version" "$1" 2>/dev/null; }

# apt, dnf and zypper let go of their lock before the hold can be made, so another package tool can
# put another version in first. This tells, once the hold is there: a hold on that one isn't kept.
artcraft_has_version() { # package version: false when the package has another version
    # An rpm-ostree install shows only after the restart.
    [ "$artcraft_format" != arch ] && [ -n "$2" ] && [ ! -e /run/ostree-booted ] || return 0
    current=$("artcraft_version_$artcraft_format" "$1") || return 0
    printf '%s\n' "$current" | grep -Fxq -- "$2"
}

# Makes a released hold again, on the version that was held or the one the command was to install and
# hold. `-` for a version that isn't known, or that wasn't picked.
artcraft_restore() { # package held picked
    if [ -n "${2#-}" ] && ! "artcraft_version_$artcraft_format" "$1" | grep -Fxq -e "$2" -e "$3"; then
        # Another package tool put a version in that nobody picked.
        rm -f "$artcraft_held-$1"
    else
        "artcraft_hold_$artcraft_format" "$1"
        case $? in
            0) ;;
            # Someone made one by hand since ours was released: only theirs is left.
            2) rm -f "$artcraft_held-$1" ;;
            *)
                rm -f "$artcraft_held-$1"
                echo "Couldn't restore the hold on $1." >&2
                ;;
        esac
    fi
    rm -f "$artcraft_released-$1"
}

artcraft_undo() { # at the end of the script: whatever it changed before a command that didn't work
    trap '' HUP INT PIPE TERM
    for entry in $released; do
        versions=${entry#*=}
        artcraft_restore "${entry%%=*}" "${versions%%=*}" "${versions#*=}"
    done
    for package in $held_early; do
        artcraft_free_arch "$package"
        rm -f "$artcraft_held-$package"
    done
    # shellcheck disable=SC2086 # a list of words
    [ -z "$key_added" ] || artcraft_forget_rpm_key $key_added
    rmdir "$artcraft_state/held" "$artcraft_state" 2>/dev/null
}

artcraft_repair() { # what a run that was killed left, from its records
    for record in "$artcraft_released"-*; do
        [ -f "$record" ] || continue
        package=${record#"$artcraft_released"-}
        read -r pid version picked < "$record"
        artcraft_running "$pid" && continue
        if [ -e "$artcraft_held-$package" ]; then artcraft_restore "$package" "$version" "${picked:--}"; fi
        rm -f "$artcraft_released-$package"
    done
    if [ "$artcraft_format" = rpm ] && [ -f "$artcraft_key_added" ]; then
        read -r pid added < "$artcraft_key_added"
        # shellcheck disable=SC2086 # a list of words
        artcraft_running "$pid" || artcraft_forget_rpm_key $added
    fi
}

packages=$(LC_ALL=C; artcraft_packages "$@")
released=
held_early=
key_added=
stopped=
trap 'stopped=yes' HUP INT PIPE TERM
trap artcraft_undo EXIT
artcraft_repair
for entry in $packages; do
    package=${entry%%=*}
    if [ "$artcraft_format" = arch ]; then
        # pacman takes a package file whatever IgnorePkg says: that is only for `pacman -Syu`
        # (https://man.archlinux.org/man/pacman.conf.5). So the hold is there before the version it
        # is for, no other pacman can come between the two, and ours stays until the command worked.
        [ "$artcraft_want" = hold ] && artcraft_hold_arch "$package" || continue
        if artcraft_mark "$artcraft_held-$package"; then
            held_early="$held_early $package"
        else
            artcraft_free_arch "$package"
        fi
    elif [ -e "$artcraft_held-$package" ]; then
        version=$("artcraft_version_$artcraft_format" "$package" | sed 1q)
        picked=
        [ "$artcraft_want" != hold ] || picked=${entry#*=}
        if ! artcraft_record "$artcraft_released-$package" "${version:--}" "${picked:--}"; then
            echo "Couldn't write to $artcraft_state, so the hold on $package stays." >&2
        elif "artcraft_free_$artcraft_format" "$package"; then
            released="$released $package=${version:--}=${picked:--}"
        else
            rm -f "$artcraft_released-$package"
        fi
    fi
done
case "$artcraft_format:$artcraft_want:$artcraft_move" in
    rpm:remove:*) ;;
    rpm:*:move) artcraft_trust_rpm_key || true ;;
    # zypper needs the key for the package itself.
    rpm:*) if artcraft_zypper; then artcraft_trust_rpm_key || true; fi ;;
esac
[ -z "$stopped" ] || exit 143
"$@"
status=$?
[ "$status" -eq 0 ] || exit "$status"

# The command worked, so a signal no longer stops anything half-way.
trap '' HUP INT PIPE TERM
for entry in $packages; do
    package=${entry%%=*} version=${entry#*=}
    if [ "$artcraft_want" != hold ]; then
        case "$artcraft_format $released " in
            arch*) [ -e "$artcraft_held-$package" ] && artcraft_free_arch "$package" || continue ;;
            *" $package="*) ;;
            *) continue ;;
        esac
        rm -f "$artcraft_held-$package" "$artcraft_released-$package"
        continue
    fi
    "artcraft_hold_$artcraft_format" "$package"
    case $? in
        0)
            if artcraft_has_version "$package" "$version" && artcraft_mark "$artcraft_held-$package"; then
                rm -f "$artcraft_released-$package"
                continue
            fi
            "artcraft_free_$artcraft_format" "$package"
            ;;
        2)
            # Held during the command, or by someone else since ours was released: theirs stays.
            case "$released " in *" $package="*) rm -f "$artcraft_held-$package" "$artcraft_released-$package" ;; esac
            continue
            ;;
    esac
    rm -f "$artcraft_held-$package" "$artcraft_released-$package"
    artcraft_move=stay
    echo "Couldn't keep $package at this version, so the ArtCraft package repository isn't added." >&2
done
[ -z "$key_added" ] || rm -f "$artcraft_key_added"
released='' held_early='' key_added=''
# A signal can end a step of the setup, but not the script. A step that ends early changes nothing,
# or the next run goes on from it.
trap : HUP INT PIPE TERM
if [ "$artcraft_move" = move ]; then
    artcraft_set_up || echo "Couldn't add the ArtCraft package repository; the app still updates through ArtCraft." >&2
fi
exit 0
