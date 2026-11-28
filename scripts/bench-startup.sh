#!/usr/bin/env bash
# Startup benchmark: wall time from just before exec to the program's
# "ready" line, measured outside the process (so it includes exec, dynamic
# loading and Rust runtime setup, which in-process timers miss).
#
#   scripts/bench-startup.sh [-n RUNS] [-- CMD ARGS...]
#
# CMD must print `startup_ready_epoch_ns=<ns>` or
# `startup_first_frame_epoch_ns=<ns>` on stdout when ready, then exit.
# Default: target/release/patina --startup-report
#
# The first run is reported separately: after a rebuild or reboot it is the
# closest we get to a cold start without root (no page-cache dropping).
# Record results in docs/perf.md together with the machine info printed here.
set -euo pipefail

runs=10
while [[ $# -gt 0 ]]; do
  case $1 in
    -n) runs=$2; shift 2 ;;
    --) shift; break ;;
    -h|--help) sed -n '2,14p' "$0"; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done
if [[ $# -eq 0 ]]; then
  set -- target/release/patina --startup-report
fi
if (( BASH_VERSINFO[0] < 5 )); then
  echo "needs bash >= 5 (EPOCHREALTIME)" >&2; exit 2
fi

echo "# command: $*"
echo "# date: $(date -Iseconds)"
echo "# kernel: $(uname -sr)"
echo "# cpu: $(grep -m1 'model name' /proc/cpuinfo 2>/dev/null | cut -d: -f2- | sed 's/^ //' || uname -m)"
echo "# session: ${XDG_SESSION_TYPE:-unknown}${WGPU_BACKEND:+, WGPU_BACKEND=$WGPU_BACKEND}"

times=()
for ((i = 0; i < runs; i++)); do
  start=${EPOCHREALTIME/[.,]/}   # microseconds, no fork
  out=$("$@" 2>/dev/null) || { echo "run $i: command failed" >&2; exit 1; }
  ready=$(grep -Eo 'startup_(ready|first_frame)_epoch_ns=[0-9]+' <<<"$out" | head -1 | cut -d= -f2)
  if [[ -z $ready ]]; then
    echo "run $i: no startup_*_epoch_ns line in output" >&2; exit 1
  fi
  ms=$(awk -v r="$ready" -v s="$start" 'BEGIN { printf "%.2f", (r / 1000 - s) / 1000 }')
  times+=("$ms")
  printf 'run %2d: %8s ms\n' "$i" "$ms"
done

printf '%s\n' "${times[@]:1}" | sort -n | awk -v first="${times[0]}" '
  { v[NR] = $1 }
  END {
    printf "first run: %s ms\n", first
    if (NR == 0) exit
    p50 = v[int((NR + 1) / 2)]; p90 = v[int(NR * 0.9 + 0.999)]
    printf "warm (n=%d): min %s  p50 %s  p90 %s  max %s ms\n", NR, v[1], p50, p90, v[NR]
  }'
