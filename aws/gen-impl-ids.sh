#!/usr/bin/env bash
# Writes impl_ids.auto.tfvars from a unified-testing checkout, so there is one ECR repo per image.
set -euo pipefail
repo="${1:?usage: gen-impl-ids.sh <path to unified-testing>}"
here="$(cd "$(dirname "$0")" && pwd)"
rev="$(git -C "$repo" rev-parse --short HEAD 2>/dev/null || echo unknown)"
{
  echo "# Generated from unified-testing transport/images.yaml at ${rev}."
  echo "# Regenerate: aws/gen-impl-ids.sh <path to unified-testing>"
  echo "impl_ids = ["
  yq -r '.implementations[].id' "$repo/transport/images.yaml" | sed 's/.*/  "&",/'
  echo "]"
} > "$here/impl_ids.auto.tfvars"
echo "wrote $here/impl_ids.auto.tfvars"
