#!/usr/bin/env bash
# Idle cost of patina: CPU ticks (utime+stime) from 3 s to 13 s after
# start with no input, then memory and threads. Used for the idle numbers
# in docs/perf.md. Keep the pointer away from the window while it runs
# (pointer events cost CPU too).
#
#   PATINA_HOME=<scratch> scripts/measure-idle.sh [patina args...]
set -euo pipefail
target/release/patina "$@" >/dev/null 2>&1 &
pid=$!
trap 'kill $pid 2>/dev/null || true' EXIT
sleep 3
t1=$(awk '{print $14+$15}' "/proc/$pid/stat")
sleep 10
t2=$(awk '{print $14+$15}' "/proc/$pid/stat")
rss=$(awk '/VmRSS/{print $2}' "/proc/$pid/status")
anon=$(awk '/RssAnon/{print $2}' "/proc/$pid/status")
pss=$(awk '/^Pss:/{print $2}' "/proc/$pid/smaps_rollup")
threads=$(ls "/proc/$pid/task" | wc -l)
echo "idle_ticks=$((t2 - t1)) rss_kib=$rss anon_kib=$anon pss_kib=$pss threads=$threads"
