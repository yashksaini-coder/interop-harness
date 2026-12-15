#!/bin/bash
for c in cpu cpuacct memory cpuset; do echo $$ > /sys/fs/cgroup/$c/medium/cgroup.procs; done
exec "$@"
