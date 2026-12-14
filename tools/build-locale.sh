#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."
for po in po/*.po; do
  [ -e "$po" ] || continue
  lang=$(basename "$po" .po)
  mkdir -p "po/.build/$lang/LC_MESSAGES"
  msgfmt --check --statistics -o "po/.build/$lang/LC_MESSAGES/figment.mo" "$po"
  echo "==> Built locale: $lang"
done
