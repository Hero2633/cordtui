#!/usr/bin/env bash
# 只调用暂存和发布函数。模拟源、安装入口和配置均位于本次临时目录。
set -euo pipefail
# shellcheck source=scripts/install.sh
source "$(dirname "$0")/install.sh"
root="$(mktemp -d)"
trap 'rm -rf "$root"' EXIT
ARCH=x86_64
BIN_DIR="$root/bin"
CONCORD_ROOT="$root/core"
CONCORD_BIN_DIR="$CONCORD_ROOT/bin"
CONCORD_LIB_DIR="$CONCORD_ROOT/lib"
CONFIG_DIR="$root/config"
CORDTUI_ENTRY="$BIN_DIR/cordtui"
CORDD_ENTRY="$BIN_DIR/cordd"
CONCORD_ENTRY="$BIN_DIR/concord"
mkdir -p "$BIN_DIR" "$root/source" "$CONFIG_DIR"
printf 'original\n' > "$CORDTUI_ENTRY"
printf 'rules: []\n' > "$CONFIG_DIR/active.yaml"

make_package() {
  local name="$1" version="$2"
  printf '#!/bin/sh\necho %s\n' "$version" > "$root/source/$name"
  chmod 0755 "$root/source/$name"
}

make_package cordtui "cordtui 1.2.3"
make_package cordd "cordd 1.2.3"
make_package concord "0.1.1"
printf 'library\n' > "$root/source/libconcord_tsnet.so"
client="cordtui-v1.2.3-$ARCH-unknown-linux-musl.tar.gz"
core="concord-v0.1.1.3-$ARCH-unknown-linux-musl.tar.gz"
tar czf "$root/$client" -C "$root/source" cordtui cordd
tar czf "$root/$core" -C "$root/source" concord libconcord_tsnet.so
curl_github_api() {
  local tag=v1.2.3
  if [[ "$1" == */concord/releases/latest ]]; then tag=v0.1.1%2B3; fi
  if [[ "$scenario" == unstable ]]; then tag=v1.2.3-rc.1; fi
  printf '{"tag_name":"%s","draft":false,"prerelease":false}\n' "$tag"
}
curl_download() {
  local name="${1##*/}"
  if [[ "$name" != SHA256SUMS ]]; then
    cp "$root/$name" "$2"
  else
    if [[ "$scenario" == missing && "$1" == */concord/* ]]; then return 1; fi
    (cd "$root" && sha256sum "$client" "$core") >"$2"
    if [[ "$scenario" == tamper ]]; then sed -i 's/^[a-f0-9]*/invalid/' "$2"; fi
  fi
}

for scenario in missing tamper unstable; do
  TMP_DIR="$root/$scenario"
  mkdir "$TMP_DIR"
  set +e
  (set -e; prepare_install; publish_install) >"$root/log" 2>&1
  result=$?
  set -e
  [[ $result != 0 && "$(cat "$CORDTUI_ENTRY")" == original && ! -e "$CONCORD_ENTRY" && ! -e "$CORDD_ENTRY" ]]
done
scenario=valid
TMP_DIR="$root/$scenario"
mkdir "$TMP_DIR"
umask 077
prepare_install
publish_install
[[ "$(stat -c %a "$CONCORD_ROOT")" == 755 && "$(stat -c %a "$CONCORD_BIN_DIR")" == 755 ]]
[[ "$(stat -c %a "$CONCORD_BIN_DIR/libconcord_tsnet.so")" == 644 ]]
[[ "$("$CORDTUI_ENTRY" --version)" == 'cordtui 1.2.3' ]]
[[ "$("$CORDD_ENTRY" --version)" == 'cordd 1.2.3' ]]
[[ -L "$CONCORD_ENTRY" && "$("$CONCORD_ENTRY" --version)" == '0.1.1' ]]
grep -q '"tag":"v0.1.1+3"' "$CONCORD_BIN_DIR/concord.release.json"
grep -q "$(sha256sum "$CORDD_ENTRY" | cut -d' ' -f1)" "$BIN_DIR/cordd.release.json"
[[ "$(cat "$CONFIG_DIR/active.yaml")" == 'rules: []' ]]

# 最后一个入口无法覆盖，之前已移动的配套程序及内核目录应恢复。
printf 'previous\n' > "$CORDD_ENTRY"
printf 'old core\n' > "$CONCORD_BIN_DIR/previous"
rm "$CORDTUI_ENTRY"
mkdir "$CORDTUI_ENTRY"
rm "$TMP_DIR/permanent-entry"
set +e
(set -e; publish_install) >"$root/log" 2>&1
result=$?
set -e
[[ $result != 0 && "$(cat "$CORDD_ENTRY")" == previous && "$(cat "$CONCORD_BIN_DIR/previous")" == 'old core' ]]
[[ -L "$CONCORD_ENTRY" && -d "$CORDTUI_ENTRY" ]]
