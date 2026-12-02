#!/usr/bin/env bash
# Run the desktop subprocess path against a private Ubuntu CUPS scheduler.
set -euo pipefail

if [[ $# != 2 || $(uname -s) != Linux || $EUID == 0 ]]; then
    echo "usage (Linux, normal user): bash $0 /path/to/print_acceptance NEW_RESULTS_DIRECTORY" >&2
    exit 2
fi

export PATH="/usr/sbin:$PATH" LC_ALL=C
for tool in cupsd lp lpadmin lpstat lpoptions pdftoppm python3 sudo timeout; do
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
scheduler=
cleanup() {
    if [[ -s $work/socket/cupsd.pid ]]; then
        sudo -n kill -TERM -- "$(cat "$work/socket/cupsd.pid")" 2>/dev/null || true
    fi
    if [[ -n $scheduler ]]; then
        wait "$scheduler" 2>/dev/null || true
    fi
    sudo -n rm -rf -- "$work"
}
trap cleanup EXIT

# The Unix socket is in its own mode-0700 directory. Only the test account and root
# can reach it. Filters run as lp and can write the capture directory.
chmod 0711 "$work"
mkdir -m 0700 "$work/socket" "$work/home"
mkdir "$work"/{config,cache,requests,temp,state,capture}
sudo -n chown lp:lp "$work/capture"
export CUPS_SERVER="$work/socket/cups.sock" HOME="$work/home"
queue=craft-print-capture
capture="$work/capture/job.pdf"

cat >"$work/config/cups-files.conf" <<EOF
User lp
Group lp
ServerRoot $work/config
StateDir $work/state
RequestRoot $work/requests
CacheDir $work/cache
TempDir $work/temp
Printcap $work/state/printcap
AccessLog stderr
ErrorLog stderr
PageLog stderr
FileDevice Yes
EOF
cat >"$work/config/cupsd.conf" <<EOF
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
config=(-c "$work/config/cupsd.conf" -s "$work/config/cups-files.conf")
sudo -n "$(command -v cupsd)" -t "${config[@]}" >"$results/scheduler-config.log" 2>&1
sudo -n bash -c 'printf "%s\n" "$$" >"$1"; shift; exec "$@"' scheduler \
    "$work/socket/cupsd.pid" "$(command -v cupsd)" -f "${config[@]}" >"$results/scheduler.log" 2>&1 &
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
awk '!/^\*cupsManualCopies:/ { print } END { print "*cupsManualCopies: True" }' "$ppd" >"$work/config/capture.ppd"
timeout 20s lpadmin -h "$CUPS_SERVER" -p "$queue" -E -v "file://$capture" -P "$work/config/capture.ppd" -o PageSize=A4
if [[ $(timeout 10s lpstat -v "$queue") != "device for $queue: file://$capture" ]]; then
    echo "destination is not the expected test file" >&2
    exit 1
fi
timeout 10s lpoptions -p "$queue" -l | tee "$results/queue-options.log"
grep -Eq '^PageSize/[^:]+:.* \*A4( |$)' "$results/queue-options.log"
timeout 20s "$harness" list | tee "$results/discovery.log"
grep -Fxq "$queue" "$results/discovery.log"

failed=0
check_output() {
    local case=$1 job_id completed elapsed
    shift
    [[ ! -e $capture ]]
    timeout 60s "$harness" submit "$case" "$queue" --media Letter 2>&1 | tee "$results/$case.log"
    job_id=$(sed -nE 's/^spooler="request id is (craft-print-capture-[0-9]+) .*$/\1/p' "$results/$case.log")
    [[ -n $job_id ]]
    for elapsed in {1..90}; do
        completed=$(timeout 10s lpstat -W completed -o "$queue")
        if [[ -s $capture ]] && awk -v id="$job_id" '$1 == id { seen=1 } END { exit !seen }' <<<"$completed"; then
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
[[ ! -e $capture && -z $(timeout 10s lpstat -W not-completed -o "$queue") ]]
[[ $(timeout 10s lpstat -W completed -o "$queue") == "$jobs" ]]
(cd "$results" && sha256sum -- ./*.pdf > SHA256SUMS)
exit "$failed"
