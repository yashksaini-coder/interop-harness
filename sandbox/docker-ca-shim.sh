#!/usr/bin/env bash
# Sandbox-only shim: inject the sandbox proxy CA into every build stage so package
# downloads inside `docker build` work behind the TLS-intercepting egress proxy.
# Not part of the harness; delete outside this sandbox.
REAL=/usr/bin/docker
if [ "$1" != "build" ]; then exec $REAL "$@"; fi
args=("$@"); df=""; ctx=""
for ((i=1;i<${#args[@]};i++)); do
  case "${args[$i]}" in
    -f|--file) df="${args[$((i+1))]}"; fi_idx=$((i+1)); i=$((i+1));;
    -t|--tag|--build-arg|--target|--platform|--build-context|--label|--progress|-o|--output|--secret|--ssh|--cache-from|--cache-to) i=$((i+1));;
    -*) ;;
    *) ctx="${args[$i]}";;
  esac
done
[ -z "$df" ] && df="${ctx:-.}/Dockerfile"
tmp=$(mktemp /tmp/Dockerfile.ccr.XXXXXX)
awk 'BEGIN{IGNORECASE=1}
  {print}
  /^[[:space:]]*FROM[[:space:]]/ {
    print "COPY --from=ccrca ca-bundle.crt /etc/ccr-ca-bundle.crt"
    print "ENV SSL_CERT_FILE=/etc/ccr-ca-bundle.crt CARGO_HTTP_CAINFO=/etc/ccr-ca-bundle.crt NODE_EXTRA_CA_CERTS=/etc/ccr-ca-bundle.crt PIP_CERT=/etc/ccr-ca-bundle.crt REQUESTS_CA_BUNDLE=/etc/ccr-ca-bundle.crt GIT_SSL_CAINFO=/etc/ccr-ca-bundle.crt CURL_CA_BUNDLE=/etc/ccr-ca-bundle.crt UV_NATIVE_TLS=1 npm_config_cafile=/etc/ccr-ca-bundle.crt"
  }' "$df" > "$tmp"
if [ -n "${fi_idx:-}" ]; then args[$fi_idx]="$tmp"; else args+=("-f" "$tmp"); fi
exec $REAL "${args[@]}" --build-context ccrca=/root/.ccr
