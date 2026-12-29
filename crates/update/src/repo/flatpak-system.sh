# shellcheck shell=sh disable=SC2329
# SC2329: artcraft_migrate is called below; shellcheck misses calls inside `if`.
# Runs as root through pkexec, after the variable `repo::SYSTEM_FLATPAK_SCRIPT` puts in front:
#   sh -c "$script" sh "$script" <flatpak> <installation flag> <app ref> <version> <app id> <bundle>
# Moves a system-wide Flatpak bundle install onto the ArtCraft remote when the remote has this
# exact version, and otherwise installs the downloaded bundle as before. The bundle is the copy
# the root step made and checked.
# If someone removes the remote, a later bundle move adds it again.
# No awk here: a minimal openSUSE has none, and the app would silently stay on its bundle.
# HUP, INT, PIPE or TERM stop it only while the app is as it was, and a remote it added goes again.
# Each Flatpak step changes the app whole or not at all, so SIGKILL or a power loss can only leave
# the app's old or new version, and the ArtCraft remote with its key: the next update uses that.
self=$1
shift
flatpak=$1 scope=$2 ref=$3 version=$4 id=$5 bundle=$6
added=
stopped=
switching=
trap 'stopped=yes' HUP INT PIPE TERM
trap artcraft_take_back EXIT

artcraft_take_back() { # the remote this added (Flatpak refuses while anything uses it)
    trap '' HUP INT PIPE TERM
    [ "$added" = yes ] || return 0
    added=
    "$flatpak" "$scope" remote-delete artcraft-oci >&2 || true
}

# Flatpak asks its OCI authenticator for a registry token over the session bus, which pkexec
# leaves out: without one the pull fails and the bundle would always go in. So the script runs
# again under a private bus, when the system has the tool. The authenticator that bus starts can
# outlive it with the bus's output open, so that output goes to files: the app reads this
# script's output to its end.
if [ -n "$version" ] && [ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ] && [ -z "${ARTCRAFT_BUS:-}" ] \
    && command -v dbus-run-session >/dev/null 2>&1 && output=$(mktemp -d); then
    ARTCRAFT_BUS=private dbus-run-session -- /bin/sh -c "$self" sh "$self" "$@" </dev/null >"$output/out" 2>"$output/err"
    rc=$?
    cat "$output/out"
    cat "$output/err" >&2
    rm -rf "$output"
    # 127: the private bus couldn't start. The downloaded bundle can still be installed.
    [ "$rc" -eq 127 ] || exit "$rc"
fi

artcraft_finish() { # status: end the script, and the authenticator of the private bus with it
    if [ "${ARTCRAFT_BUS:-}" = private ]; then
        pid=$(dbus-send --session --print-reply=literal --dest=org.freedesktop.DBus / \
            org.freedesktop.DBus.GetConnectionUnixProcessID string:org.flatpak.Authenticator.Oci 2>/dev/null \
            | sed -n 's/^[[:space:]]*uint32[[:space:]]\{1,\}\([0-9]\{1,\}\)[[:space:]]*$/\1/p')
        case "$pid" in '' | *[!0-9]*) ;; *) kill "$pid" 2>/dev/null ;; esac
    fi
    exit "$1"
}

# Only Flatpak 1.17.1 and newer checks an app from an OCI remote against the remote's signatures
# (https://github.com/flatpak/flatpak/releases/tag/1.17.1). A version that can't be read counts as
# an older one, as in `checks_oci_signatures`.
artcraft_checks_signatures() {
    release=$("$flatpak" --version) || return 1
    # Nothing unless the output is that one line.
    numbers=$(printf '%s\n' "$release" | sed -n '1{$s/^Flatpak \([0-9]\{1,\}\)[.]\([0-9]\{1,\}\)[.]\([0-9]\{1,\}\)$/\1 \2 \3/p;}')
    [ -n "$numbers" ] || return 1
    read -r major minor patch <<EOF
$numbers
EOF
    [ "$major" -eq 1 ] || { [ "$major" -gt 1 ]; return; }
    [ "$minor" -eq 17 ] || { [ "$minor" -gt 17 ]; return; }
    [ "$patch" -ge 1 ]
}

tab=$(printf '\t')

# The ArtCraft remote's name, under whatever name it was added. A bundle's own remote is named
# <app>-origin, and an app on a remote with such a name counts as a bundle install.
artcraft_remote() {
    printf '%s\n' "$remotes" | while IFS=$tab read -r name url _; do
        case "$name" in *-origin) continue ;; esac
        case "$url" in
            oci+https://getartcraft.com | oci+https://getartcraft.com/) printf '%s\n' "$name"; break ;;
        esac
    done
}

artcraft_listed_commit() { # the commit the remote's listing has for this app and version
    printf '%s\n' "$listing" | while IFS=$tab read -r listed number digest _; do
        if [ "$listed" = "$ref" ] && [ "$number" = "$version" ]; then
            printf '%s\n' "$digest"
            break
        fi
    done
}

artcraft_migrate() {
    artcraft_checks_signatures || return 1
    # Only a stable install that came from a bundle moves.
    case "$ref" in "app/$id/"*/stable) ;; *) return 1 ;; esac
    case "$("$flatpak" "$scope" info --show-origin "$id")" in *-origin) ;; *) return 1 ;; esac
    remotes=$("$flatpak" "$scope" remotes --show-disabled --columns=name,url) || return 1
    remote=$(artcraft_remote)
    if [ -z "$remote" ]; then
        # The name is taken by some other repository: leave it, and this app on its bundle.
        printf '%s\n' "$remotes" | cut -f 1 | grep -qx artcraft-oci && return 1
        descriptor=$(mktemp) || return 1
        # Without --if-not-exists this fails for a remote another program added meanwhile, so only
        # the one this added is taken back below. The other is used if it's the ArtCraft remote.
        printf '%s' "$ARTCRAFT_FLATPAKREPO" > "$descriptor" \
            && "$flatpak" "$scope" remote-add --from artcraft-oci "$descriptor" >&2 && added=yes
        rm -f "$descriptor"
        remotes=$("$flatpak" "$scope" remotes --show-disabled --columns=name,url) || return 1
        remote=$(artcraft_remote)
        [ "$remote" = artcraft-oci ] || return 1
    fi
    # remote-ls only lists versions after the remote's AppStream catalog has been fetched.
    "$flatpak" "$scope" update --appstream "$remote" >&2 || return 1
    listing=$("$flatpak" "$scope" remote-ls --app --columns=ref,version,commit:full "$remote") || return 1
    commit=$(artcraft_listed_commit)
    case "$commit" in *[!a-fA-F0-9]*) return 1 ;; esac
    [ "${#commit}" -ge 12 ] && [ -z "$stopped" ] || return 1
    switching=yes
    "$flatpak" "$scope" install --reinstall -y --noninteractive "$remote" "$ref" >&2 || return 1
    # For an OCI remote that commit is the image's digest. `info` prints it as the Alt-id, and the
    # commit Flatpak made from the image is another one. The labels are translated.
    installed=$("$flatpak" "$scope" info "$id") || return 1
    printf '%s\n' "$installed" | grep -Eq "(^|[[:space:]])$commit" || return 1
    [ "$("$flatpak" "$scope" info --show-origin "$id")" = "$remote" ]
}

# An empty version: the move is switched off, so the bundle goes in without trying the remote.
if [ -n "$version" ] && artcraft_migrate; then
    added=
    echo ARTCRAFT-MIGRATED
    artcraft_finish 0
fi
# Once the app may have switched to the remote, the bundle has to go in.
[ -z "$stopped" ] || [ -n "$switching" ] || artcraft_finish 1
result=$(LC_ALL=C "$flatpak" "$scope" install -y --noninteractive --reinstall --bundle "$bundle" 2>&1)
rc=$?
artcraft_take_back
if [ "$rc" -ne 0 ]; then
    # The app may still be on the remote, where the check above failed: then nothing below counts.
    if [ -n "$switching" ]; then
        case "$("$flatpak" "$scope" info --show-origin "$id")" in
            *-origin) ;;
            *) printf '%s\n' "$result" >&2; artcraft_finish 1 ;;
        esac
    fi
    case "$result" in
        # Flatpak says this only when the commit in the bundle is the one installed: an earlier
        # update landed, and only the restart is left.
        *" $id already installed"* | "$id already installed"*) ;;
        # Always 1: pkexec and the root step have statuses of their own.
        *) printf '%s\n' "$result" >&2; artcraft_finish 1 ;;
    esac
fi
echo ARTCRAFT-BUNDLE
artcraft_finish 0
