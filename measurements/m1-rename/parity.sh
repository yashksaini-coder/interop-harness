#!/usr/bin/env bash
# Milestone 1 check: peermatrix --list-tests gives the same tests as unified-testing's
# run.sh --list-tests for each flag set in cases.txt. Run measurements/remake/parity.sh first:
# it writes unified's lists to /tmp/parity/ut.N.
UT=${UT:-/home/user/src/unified-testing}
PM=${PM:-$(dirname "$0")/../../target/release/peermatrix}
mkdir -p /tmp/parity
n=0
while IFS= read -r line; do
  [ -z "$line" ] && continue
  n=$((n+1))
  eval "args=($line)"
  "$PM" run --repo "$UT" --list-tests "${args[@]}" 2>/dev/null | sort > /tmp/parity/pm.$n
  a=$(wc -l < /tmp/parity/ut.$n); b=$(wc -l < /tmp/parity/pm.$n)
  if cmp -s /tmp/parity/ut.$n /tmp/parity/pm.$n; then r=SAME; else r=DIFF; fi
  echo "$r unified=$a peermatrix=$b  flags: $line"
done < "${CASES:-$(dirname "$0")/cases.txt}"
