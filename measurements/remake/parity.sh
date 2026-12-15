#!/usr/bin/env bash
# Compare unified-testing run.sh --list-tests with idesk run --list-tests for the same flags.
export PATH=/opt/yq:$PATH
UT=/home/user/src/unified-testing
ID=/home/claude/idesk/target/release/idesk
n=0
while IFS= read -r line; do
  [ -z "$line" ] && continue
  n=$((n+1))
  eval "args=($line)"
  (cd $UT/transport && timeout 900 ./run.sh --list-tests -y --cache-dir /tmp/utcache "${args[@]}" 2>&1) | sed -n 's/^    - //p' | sort > /tmp/parity/ut.$n
  $ID run --repo $UT --list-tests "${args[@]}" 2>/dev/null | sort > /tmp/parity/id.$n
  a=$(wc -l < /tmp/parity/ut.$n); b=$(wc -l < /tmp/parity/id.$n)
  if cmp -s /tmp/parity/ut.$n /tmp/parity/id.$n; then r=SAME; else r=DIFF; fi
  echo "$r unified=$a idesk=$b  flags: $line"
done < /tmp/parity/cases.txt
