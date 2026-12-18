#!/usr/bin/env bash
# Compare unified-testing run.sh --list-tests with peermatrix run --list-tests for the same flags.
export PATH=/opt/yq:$PATH
UT=${UT:-/home/user/src/unified-testing}
ID=${PM:-$(dirname "$0")/../../target/release/peermatrix}
mkdir -p /tmp/parity
n=0
while IFS= read -r line; do
  [ -z "$line" ] && continue
  n=$((n+1))
  eval "args=($line)"
  (cd $UT/transport && timeout 900 ./run.sh --list-tests -y --cache-dir /tmp/utcache "${args[@]}" 2>&1) | sed -n 's/^    - //p' | sort > /tmp/parity/ut.$n
  $ID run --repo $UT --list-tests "${args[@]}" 2>/dev/null | sort > /tmp/parity/id.$n
  a=$(wc -l < /tmp/parity/ut.$n); b=$(wc -l < /tmp/parity/id.$n)
  if cmp -s /tmp/parity/ut.$n /tmp/parity/id.$n; then r=SAME; else r=DIFF; fi
  echo "$r unified=$a peermatrix=$b  flags: $line"
done < "${CASES:-$(dirname "$0")/../m1-rename/cases.txt}"
