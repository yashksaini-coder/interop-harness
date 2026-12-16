#!/bin/sh
# Fault-injection wrapper for demonstrating the judge. Sandbox only.
case "$TRANSPORT" in
  webtransport) echo "transport webtransport not supported by this build" >&2; exit 127;;
esac
if [ "$TRANSPORT" = tcp ] && [ "$SECURE_CHANNEL" = noise ] && [ "$IS_DIALER" = true ]; then
  echo "injected (v2): dialer crashes on tcp+noise" >&2; exit 1; fi
if [ "$TRANSPORT" = tcp ] && [ "$SECURE_CHANNEL" = tls ] && [ "$IS_DIALER" = false ]; then
  echo "injected: listener hangs without listening" >&2; exec sleep 600; fi
if [ "$TRANSPORT" = quic-v1 ] && [ "$IS_DIALER" = true ]; then
  r=$(od -An -N1 -tu1 /dev/urandom | tr -d ' ')
  if [ $((r % 2)) -eq 0 ]; then echo "injected: random dialer failure" >&2; exit 1; fi; fi
exec /testplan "$@"
