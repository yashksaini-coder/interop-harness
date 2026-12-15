#!/bin/bash
# usage: measure.sh NAME cmd...   -> wall, medium-cgroup CPU seconds, peak memory, docker disk
name=$1; shift
M=/sys/fs/cgroup/memory/medium; C=/sys/fs/cgroup/cpuacct/medium
echo 0 > $M/memory.max_usage_in_bytes 2>/dev/null
c0=$(cat $C/cpuacct.usage); t0=$(date +%s.%N)
d0=$(du -sb /var/lib/docker 2>/dev/null | cut -f1)
"$@" > /tmp/meas/$name.out 2> /tmp/meas/$name.err; rc=$?
t1=$(date +%s.%N); c1=$(cat $C/cpuacct.usage)
peak=$(cat $M/memory.max_usage_in_bytes)
d1=$(du -sb /var/lib/docker 2>/dev/null | cut -f1)
printf "%s rc=%s wall_s=%.1f cpu_s=%.1f peak_mem_mb=%d docker_disk_gb=%.2f (delta %.2f)\n" "$name" $rc $(echo "$t1-$t0"|bc) $(echo "($c1-$c0)/1000000000"|bc -l) $((peak/1048576)) $(echo "$d1/1000000000"|bc -l) $(echo "($d1-$d0)/1000000000"|bc -l) | tee -a /tmp/meas/summary.txt
