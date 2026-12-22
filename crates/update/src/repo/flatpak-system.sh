# shellcheck shell=sh disable=SC2329
# SC2329: artcraft_migrate is called below; shellcheck misses calls inside `if`.
# Runs as root through pkexec, after the variable `repo::SYSTEM_FLATPAK_SCRIPT` puts in front:
#   sh -c "$script" sh <flatpak> <installation flag> <app ref> <version> <bundle> <app id>
# Moves a system-wide Flatpak bundle install onto the ArtCraft remote when the remote has this
# exact version, and otherwise installs the downloaded bundle as before. Flatpak pulls and
# verifies before it removes the installed app, so a switch that fails leaves it untouched.
flatpak=$1 scope=$2 ref=$3 version=$4 bundle=$5 id=$6

artcraft_migrate() {
    remotes=$("$flatpak" "$scope" remotes --show-disabled --columns=name,url) || return 1
    remote=$(printf '%s\n' "$remotes" | awk -F '\t' '$2 == "oci+https://getartcraft.com" || $2 == "oci+https://getartcraft.com/" { print $1; exit }')
    if [ -z "$remote" ]; then
        # The name is taken by some other repository: leave it, and this app on its bundle.
        printf '%s\n' "$remotes" | cut -f 1 | grep -qx artcraft-oci && return 1
        descriptor=$(mktemp) || return 1
        printf '%s' "$ARTCRAFT_FLATPAKREPO" > "$descriptor" \
            && "$flatpak" "$scope" remote-add --if-not-exists --from artcraft-oci "$descriptor" >&2
        added=$?
        rm -f "$descriptor"
        [ "$added" -eq 0 ] || return 1
        remote=artcraft-oci
    fi
    # remote-ls only lists versions after the remote's AppStream catalog has been fetched.
    "$flatpak" "$scope" update --appstream "$remote" >&2 || return 1
    "$flatpak" "$scope" remote-ls --app --columns=ref,version "$remote" | grep -qxF "$(printf '%s\t%s' "$ref" "$version")" || return 1
    "$flatpak" "$scope" install --reinstall -y --noninteractive "$remote" "$ref" >&2 || return 1
    [ "$("$flatpak" "$scope" info --show-origin "$id")" = "$remote" ]
}

if artcraft_migrate; then
    echo ARTCRAFT-MIGRATED
    exit 0
fi
"$flatpak" "$scope" install -y --noninteractive --reinstall --bundle "$bundle" >&2 || exit
echo ARTCRAFT-BUNDLE
