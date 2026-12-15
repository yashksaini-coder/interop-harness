#!/usr/bin/env bash
# usage: measure.sh NAME -- cmd...   writes /home/user/runs/NAME.{log,csv,time}
name="$1"; shift; shift
/home/user/tools/sample.sh /home/user/runs/$name.csv & sp=$!
s=$(date +%s.%N); "$@" > /home/user/runs/$name.log 2>&1; rc=$?; e=$(date +%s.%N)
kill $sp; echo "wall_s=$(echo "$e-$s"|bc) rc=$rc" > /home/user/runs/$name.time
python3 /home/user/tools/summarize.py /home/user/runs/$name.csv >> /home/user/runs/$name.time
cat /home/user/runs/$name.time
