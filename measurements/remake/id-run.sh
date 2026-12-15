#!/bin/bash
# usage: id-run.sh OUT [extra idesk args]
out=$1; shift
exec /home/claude/idesk/target/release/idesk run --repo /home/user/src/unified-testing --impl-select 'go-v0.50|go-v0.51|go-v0.52|rust-v0.56|js-v2.x|js-v3.x' --impl-ignore 'webrtc-direct-v2|chromium|firefox|webkit' --test-ignore '~failing' --out $out -y "$@"
