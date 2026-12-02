#!/usr/bin/env bash
# Run the desktop subprocess path against a private Ubuntu CUPS scheduler.
set -euo pipefail

if [[ $# != 2 || $(uname -s) != Linux || $EUID == 0 ]]; then
    echo "usage (Linux, normal user): bash $0 /path/to/print_acceptance NEW_RESULTS_DIRECTORY" >&2
    exit 2
fi

export PATH="/usr/sbin:$PATH" LC_ALL=C
for tool in cupsd lp lpadmin lpstat pdftoppm python3 sudo timeout; do
    command -v "$tool" >/dev/null || { echo "missing $tool" >&2; exit 2; }
done
ppd=/usr/share/ppd/cupsfilters/Generic-PDF_Printer-PDF.ppd
[[ -r $ppd ]] || { echo "install the cups-filters package for its virtual PDF driver" >&2; exit 2; }
sudo -n true
harness=$(realpath -- "$1")
[[ -x $harness && -f $harness ]] || { echo "build the print_acceptance example first" >&2; exit 2; }
verifier="$(dirname -- "${BASH_SOURCE[0]}")/verify.py"
mkdir -- "$2"
results=$(realpath -- "$2")
work=$(mktemp -d /tmp/craft-print-cups.XXXXXXXX)
config_dir=
state_dir=
spool_dir=
cache_dir=
scheduler=
cleanup() {
    local dir status=0
    if [[ -n $scheduler ]]; then
        printf '\n' >&"$stop_fd"
        wait "$scheduler" 2>/dev/null || true
    fi
    for dir in "$config_dir" "$state_dir" "$spool_dir" "$cache_dir"; do
        if [[ -n $dir ]]; then
            sudo -n rm -rf -- "$dir" || status=1
        fi
    done
    rm -rf -- "$work" || status=1
    return "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# Ubuntu's cupsd AppArmor profile allows these standard CUPS trees. Use fresh
# directories for all daemon state and keep the socket accessible only to this user.
config_dir=$(sudo -n mktemp -d /etc/cups/craft-print-acceptance.XXXXXXXX)
state_root=/run/cups
if [[ ! -d $state_root ]]; then
    # A disposable container may not have CUPS runtime directories from systemd.
    state_root=/var/spool/cups
fi
state_dir=$(sudo -n mktemp -d "$state_root/craft-print-acceptance.XXXXXXXX")
spool_dir=$(sudo -n mktemp -d /var/spool/cups/craft-print-acceptance.XXXXXXXX)
cache_dir=$(sudo -n mktemp -d /var/cache/cups/craft-print-acceptance.XXXXXXXX)
sudo -n chmod 0711 "$state_dir"
sudo -n install -d -m 0700 -o "$EUID" "$state_dir/socket"
sudo -n install -d -m 0700 "$spool_dir/capture"
sudo -n install -d -m 1770 -o root -g lp "$spool_dir/tmp"
mkdir -m 0700 "$work/home"
export CUPS_SERVER="$state_dir/socket/cups.sock" HOME="$work/home"
queue=craft-print-capture
capture="$spool_dir/capture/job.pdf"
device_uri="file:$capture"

sudo -n tee "$config_dir/cups-files.conf" >/dev/null <<EOF
User lp
Group lp
ServerRoot $config_dir
StateDir $state_dir
RequestRoot $spool_dir
CacheDir $cache_dir
TempDir $spool_dir/tmp
Printcap $state_dir/printcap
AccessLog stderr
ErrorLog stderr
PageLog stderr
FileDevice Yes
EOF
sudo -n tee "$config_dir/cupsd.conf" >/dev/null <<EOF
Listen $CUPS_SERVER
Browsing No
WebInterface No
DefaultShared No
PreserveJobHistory Yes
PreserveJobFiles No
LogLevel debug2
<Location />
  Order allow,deny
  Allow from localhost
</Location>
<Policy default>
  <Limit All>
    Order allow,deny
    Allow from localhost
  </Limit>
</Policy>
EOF
config=(-c "$config_dir/cupsd.conf" -s "$config_dir/cups-files.conf")
sudo -n "$(command -v cupsd)" -t "${config[@]}" >"$results/scheduler-config.log" 2>&1
# Keep control of the foreground scheduler through a private pipe. The supervisor
# can only signal its own child, and the timeout also bounds a suspended run.
mkfifo -m 0600 "$work/stop"
exec {stop_fd}<>"$work/stop"
sudo -n timeout -k 5s 20m bash -c '
    "$@" </dev/null &
    child=$!
    IFS= read -r _
    kill -TERM %1 2>/dev/null || true
    wait "$child" || true
' scheduler "$(command -v cupsd)" -f "${config[@]}" <&"$stop_fd" >"$results/scheduler.log" 2>&1 &
scheduler=$!

ready=false
for attempt in {1..30}; do
    if [[ -S $CUPS_SERVER ]] && timeout 2s lpstat -r | grep -Fxq 'scheduler is running'; then
        ready=true
        break
    fi
    sleep 1
done
if [[ $ready != true ]]; then
    echo "private CUPS scheduler failed to start, see $results/scheduler.log" >&2
    exit 1
fi

# A file destination has no hardware to generate copies. Tell the distribution's existing
# PDF driver to materialize them in the capture using its normal filters.
awk '!/^\*cupsManualCopies:/ { print } END { print "*cupsManualCopies: True" }' "$ppd" >"$work/capture.ppd"
timeout 20s lpadmin -h "$CUPS_SERVER" -p "$queue" -E -v "$device_uri" -P "$work/capture.ppd" -o PageSize=A4
# CUPS's lpstat prints the filesystem path, omitting the file: scheme.
timeout 10s lpstat -v "$queue" | tee "$results/queue-device.log"
if ! grep -Fxq -- "device for $queue: $capture" "$results/queue-device.log"; then
    echo "destination is not the expected test file, see $results/queue-device.log" >&2
    exit 1
fi
# Check the installed PPD without asking libcups to fetch it by its advertised HTTP URI.
sudo -n grep -E '^\*DefaultPageSize:' "$config_dir/ppd/$queue.ppd" | tee "$results/queue-options.log"
grep -Fxq '*DefaultPageSize: A4' "$results/queue-options.log"

# Hosted investigation only. Preserve transport diagnostics independently of capture.
probe_options() {
    local status=0
    "$@" 2>&1 || status=$?
    printf 'exit_status=%s\n' "$status"
}
probe_options timeout 10s lpstat -H >"$results/catalog-scheduler.log"
probe_options timeout 10s strace -f -s 256 -e trace=connect -o "$results/catalog-default.trace" \
    lpoptions -p "$queue" -l >"$results/catalog-default.log"
probe_options timeout 10s strace -f -s 256 -e trace=connect -o "$results/catalog-explicit.trace" \
    lpoptions -h "$CUPS_SERVER" -p "$queue" -l >"$results/catalog-explicit.log"
probe_options timeout 10s env CUPS_SERVERROOT="$config_dir" \
    lpoptions -h "$CUPS_SERVER" -p "$queue" -l >"$results/catalog-client-root.log"
probe_options timeout 10s curl --silent --show-error --unix-socket "$CUPS_SERVER" --head \
    "http://localhost/printers/$queue.ppd" >"$results/catalog-ppd-http.log"
probe_options timeout 20s "$harness" probe-cups-catalog "$queue" >"$results/catalog-shared.log"

timeout 20s "$harness" list | tee "$results/discovery.log"
grep -Fxq "$queue" "$results/discovery.log"

failed=0
check_output() {
    local case=$1 job_id completed elapsed
    shift
    sudo -n test ! -e "$capture"
    timeout 60s "$harness" submit "$case" "$queue" --media Letter 2>&1 | tee "$results/$case.log"
    job_id=$(sed -nE 's/^spooler="request id is (craft-print-capture-[0-9]+) .*$/\1/p' "$results/$case.log")
    [[ -n $job_id ]]
    for elapsed in {1..90}; do
        completed=$(timeout 10s lpstat -W completed -o "$queue")
        if sudo -n test -s "$capture" && awk -v id="$job_id" '$1 == id { seen=1 } END { exit !seen }' <<<"$completed"; then
            sudo -n cat -- "$capture" >"$results/$case.pdf"
            sudo -n rm -- "$capture"
            if ! python3 "$verifier" "$results/$case.pdf" "$@" 2>&1 | tee "$results/$case.verify.log"; then
                failed=1
            fi
            return
        fi
        sleep 1
    done
    echo "$job_id never yielded an output file, see $results/scheduler.log" >&2
    exit 1
}

# Letter is deliberately different from the queue's default A4. The independent
# verifier checks the actual Letter output, as well as page order and content.
check_output baseline 1 2 3 4
check_output range 2 4
check_output large {1..104}
check_output collated 1 2 3 4 1 2 3 4
check_output uncollated 1 1 2 2 3 3 4 4

jobs=$(timeout 10s lpstat -W completed -o "$queue")
timeout 30s "$harness" submit cancel "$queue" 2>&1 | tee "$results/cancel.log"
grep -q '^cancelled=' "$results/cancel.log"
timeout 30s "$harness" submit error craft-print-missing 2>&1 | tee "$results/error.log"
grep -q '^rejected=' "$results/error.log"
sudo -n test ! -e "$capture"
[[ -z $(timeout 10s lpstat -W not-completed -o "$queue") ]]
[[ $(timeout 10s lpstat -W completed -o "$queue") == "$jobs" ]]
(cd "$results" && sha256sum -- ./*.pdf > SHA256SUMS)
exit "$failed"
