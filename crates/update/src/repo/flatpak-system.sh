# shellcheck shell=sh disable=SC2329
# SC2329: artcraft_migrate is called below; shellcheck misses calls inside `if`.
# Runs as root through pkexec, after the variable `repo::SYSTEM_FLATPAK_SCRIPT` puts in front:
#   sh -c "$script" sh "$script" <flatpak> <installation flag> <app ref> <version> <bundle> <app id>
# Moves a system-wide Flatpak bundle install onto the ArtCraft remote when the remote has this
# exact version, and otherwise installs the downloaded bundle as before.
self=$1
shift
# Flatpak asks its OCI authenticator for a registry token over the session bus, which pkexec
# leaves out: without one the pull fails and the bundle would always go in. A private bus for
# the length of this script, when the system has the tool; otherwise the bundle goes in.
if [ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ] && [ -z "${ARTCRAFT_NO_BUS:-}" ] && command -v dbus-run-session >/dev/null 2>&1; then
    ARTCRAFT_NO_BUS=1 dbus-run-session -- /bin/sh -c "$self" sh "$self" "$@" && exit 0
    # If the private bus could not start, the downloaded bundle can still be installed.
    [ "$?" -eq 127 ] || exit 1
fi
flatpak=$1 scope=$2 ref=$3 version=$4 bundle=$5 id=$6
added=

artcraft_migrate() {
    remotes=$("$flatpak" "$scope" remotes --show-disabled --columns=name,url) || return 1
    remote=$(printf '%s\n' "$remotes" | awk -F '\t' '$2 == "oci+https://getartcraft.com" || $2 == "oci+https://getartcraft.com/" { print $1; exit }')
    if [ -z "$remote" ]; then
        # The name is taken by some other repository: leave it, and this app on its bundle.
        printf '%s\n' "$remotes" | cut -f 1 | grep -qx artcraft-oci && return 1
        descriptor=$(mktemp) || return 1
        printf '%s' "$ARTCRAFT_FLATPAKREPO" > "$descriptor" \
            && "$flatpak" "$scope" remote-add --if-not-exists --from artcraft-oci "$descriptor" >&2
        rc=$?
        rm -f "$descriptor"
        [ "$rc" -eq 0 ] || return 1
        added=yes
        remote=artcraft-oci
    fi
    # remote-ls only lists versions after the remote's AppStream catalog has been fetched.
    "$flatpak" "$scope" update --appstream "$remote" >&2 || return 1
    listing=$("$flatpak" "$scope" remote-ls --app --columns=ref,version,commit:full "$remote") || return 1
    commit=$(printf '%s\n' "$listing" | awk -F '\t' -v ref="$ref" -v version="$version" '$1 == ref && "v" $2 == "v" version { print $3; exit }')
    case "$commit" in *[!a-fA-F0-9]*) return 1 ;; esac
    [ "${#commit}" -ge 12 ] || return 1
    "$flatpak" "$scope" install --reinstall -y --noninteractive "$remote" "$ref" >&2 || return 1
    installed=$("$flatpak" "$scope" info --show-commit "$id") || return 1
    case "$installed" in "$commit"*) ;; *) return 1 ;; esac
    [ "$("$flatpak" "$scope" info --show-origin "$id")" = "$remote" ]
}

# An empty version: the move is switched off, so the bundle goes in without trying the remote.
if [ -n "$version" ] && artcraft_migrate; then
    echo ARTCRAFT-MIGRATED
    exit 0
fi
# Nothing moved: take back the remote this added (Flatpak refuses while anything uses it).
if [ "$added" = yes ]; then
    "$flatpak" "$scope" remote-delete artcraft-oci >&2 || true
fi
result=$(LC_ALL=C "$flatpak" "$scope" install -y --noninteractive --reinstall --bundle "$bundle" 2>&1) || {
    rc=$?
    case "$result" in
        *" $id already installed"*|"$id already installed"*) ;;
        *) printf '%s\n' "$result" >&2; exit "$rc" ;;
    esac
}
echo ARTCRAFT-BUNDLE
