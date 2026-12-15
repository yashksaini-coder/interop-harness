#!/bin/bash
# put this shell (and so dockerd + containerd) into the medium cgroup, then exec dockerd
for c in cpu cpuacct memory cpuset; do
  d=/sys/fs/cgroup/$c/medium; [ -d $d ] || continue
  echo $$ > $d/cgroup.procs
done
exec dockerd --cgroup-parent=/medium
