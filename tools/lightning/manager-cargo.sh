#!/usr/bin/env bash
# Scope the Wayland decoration fix to this manager build. Keep the shared SDK intact.
set -euo pipefail
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd -P)
cd "$root"
sdk_id=$(cargo pkgid --offline --locked -p hex-toolkit)
sdk_url=${sdk_id%#*}
sdk=${sdk_url#path+file://}
backend="$sdk/src/wayland/mod.rs"
if [[ ! -f "$backend" ]] || { grep -Fq 'pre_fullscreen' "$backend" && grep -Fq 'nwse-resize' "$backend"; }; then
    exec cargo "$@"
fi

# Only the two patched files need local copies. Keep following changes to
# the rest of the toolkit without rebuilding it on every invocation.
local_sdk="${CARGO_TARGET_DIR:-$root/target}/hextk-csd"
mkdir -p "$local_sdk/src/wayland"
local_sdk=$(cd "$local_sdk" && pwd -P)
for item in "$sdk"/{Cargo.toml,vendor,icons,src/*,src/wayland/*}; do
    relative=${item#"$sdk/"}
    case "$relative" in src/wayland|src/wayland/mod.rs|src/wayland/ffi.rs) continue;; esac
    if [[ ! "$local_sdk/$relative" -ef "$item" ]]; then
        ln -sfnT "$item" "$local_sdk/$relative"
    fi
done
staging=$(mktemp -d "$local_sdk/.patch.XXXXXXXX")
trap 'rm -rf -- "$staging"' EXIT
mkdir -p "$staging/src/wayland"
cp "$sdk"/src/wayland/{mod,ffi}.rs "$staging/src/wayland/"
patch --batch --forward --quiet -d "$staging" -p1 < tools/lightning/hextk-wayland-titlebar.diff
for file in src/wayland/{mod,ffi}.rs; do
    cmp -s "$staging/$file" "$local_sdk/$file" || mv "$staging/$file" "$local_sdk/$file"
done
cargo --config "patch.'${sdk_url#path+}'.hex-toolkit.path='$local_sdk'" "$@"
