#!/bin/bash
P=${PM:-$(dirname "$0")/../../target/release/peermatrix}
F=/tmp/pm/ut-fault/transport/images/faulty-go/fault.sh
run() { s=$(date +%s.%N); $P run --repo /tmp/pm/ut-fault --ids faulty-go,go-v0.52 --transport-select 'tcp|ws|quic-v1' --timeout 10 --workers 2 --out /tmp/pm/m6/run$1 --store /tmp/pm/m6store.jsonl > /tmp/pm/m6/run$1.out 2> /tmp/pm/m6/run$1.err; e=$(date +%s.%N); echo "run $1 ($2): $(tail -2 /tmp/pm/m6/run$1.out | head -1)  wall $(echo "$e - $s" | bc) s"; }
mkdir -p /tmp/pm/m6
cp $F /tmp/pm/m6/fault-v1.sh
for i in 1 2 3 4; do run $i "fault.sh v1"; done
# v2: the ws+tls dialer crash is fixed, a tcp+noise dialer crash is new
sed -i 's/^if \[ "\$TRANSPORT" = ws \] && \[ "\$SECURE_CHANNEL" = tls \]/if [ "$TRANSPORT" = tcp ] \&\& [ "$SECURE_CHANNEL" = noise ]/; s/injected: dialer crashes before dialing/injected (v2): dialer crashes on tcp+noise/' $F
cp $F /tmp/pm/m6/fault-v2.sh
for i in 5 6 7; do run $i "fault.sh v2"; done
echo done
