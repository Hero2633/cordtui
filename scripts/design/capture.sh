#!/usr/bin/env bash
# 只在开发目录保留样例数据，保证重复采集时不会覆盖既有基线。
set -euo pipefail
cd "$(dirname "$0")/../.."
out="${1:-target/design/current}"
if [[ -e "$out" ]]; then
    echo "Choose a fresh output directory: $out" >&2
    exit 1
fi
example=design_baseline
args=()
density=()
case "${2:-}" in
    --preview) example=design_preview; args=(--capture) ;;
    "") ;;
    comfortable|balanced|compact) density=("$2") ;;
    *) echo "Usage: $0 [output] [comfortable|balanced|compact|--preview]" >&2; exit 1 ;;
esac
cargo build --locked -p cordtui-tui --example "$example"
for lang in zh en; do
    for size in 60x20 80x24 100x30 120x36 140x42 160x45 200x55; do
        "${CARGO_TARGET_DIR:-target}/debug/examples/$example" "${args[@]}" "$out/$lang-$size" "${size%x*}" "${size#*x}" "$lang" "${density[@]}"
    done
done
echo "Saved $(find "$out" -name '*.cells' | wc -l) offline screens in $out"
