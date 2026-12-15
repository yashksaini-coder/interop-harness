#!/bin/bash
cd /home/user/src/unified-testing/transport
PATH=/opt/shim:/opt/yq:$PATH ./run.sh --impl-select 'go-v0.50|go-v0.51|go-v0.52|rust-v0.56|js-v2.x|js-v3.x' --impl-ignore 'webrtc-direct-v2|chromium|firefox|webkit' --test-ignore '~failing' --workers 2 --yes
