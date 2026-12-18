#!/bin/bash
# usage: pm-run.sh OUT [extra peermatrix args]
out=$1; shift
PM=${PM:-$(dirname "$0")/../../target/release/peermatrix}
UT=${UT:-/home/user/src/unified-testing}
exec "$PM" run --repo "$UT" --impl-select 'go-v0.50|go-v0.51|go-v0.52|rust-v0.56|js-v2.x|js-v3.x' --impl-ignore 'webrtc-direct-v2|chromium|firefox|webkit' --test-ignore '~failing' --out "$out" -y "$@"
