#!/usr/bin/env bash
# usage: sample.sh OUTFILE  -- samples host CPU busy %, mem used MB, running containers every 1s until killed
out="$1"; echo "ts,cpu_busy_pct,mem_used_mb,containers" > "$out"
read -r _ u n s i w x y z _ < /proc/stat; pb=$((u+n+s+x+y+z)); pt=$((pb+i+w))
while true; do
  sleep 1
  read -r _ u n s i w x y z _ < /proc/stat; b=$((u+n+s+x+y+z)); t=$((b+i+w))
  db=$((b-pb)); dt=$((t-pt)); pb=$b; pt=$t
  m=$(awk '/MemTotal/{t=$2}/MemAvailable/{a=$2}END{print int((t-a)/1024)}' /proc/meminfo)
  c=$(docker ps -q 2>/dev/null | wc -l)
  echo "$(date +%s),$((100*db/(dt>0?dt:1))),$m,$c" >> "$out"
done
