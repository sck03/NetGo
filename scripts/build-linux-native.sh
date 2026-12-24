#!/bin/sh
set -eu
cd "$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)"
build=${NETGO_NATIVE_BUILD:-.cache/linux-native-build}
json=${NETGO_JSON_INCLUDE:-.tools/native-json}
remote_only=false
case "${1:-}" in
 --remote-only) remote_only=true; shift;;
 "") ;;
 *) echo 'Usage: build-linux-native.sh [--remote-only]' >&2; exit 2;;
esac
[ "$#" -eq 0 ] || { echo 'Unexpected arguments' >&2; exit 2; }
cmake -S apps/linux -B "$build" -G Ninja -DCMAKE_BUILD_TYPE=Release -DJSON_INCLUDE="$PWD/$json" -DNETGO_TRANSPORT_TESTS=ON -DBUILD_TESTING=ON
if "$remote_only"; then
 cmake --build "$build" --parallel 4 --target netgo-remote remote-direct-tests remote-device-tests linux-direct-device-tests
 ctest --test-dir "$build" --output-on-failure --no-tests=error -R '^(remote-direct|remote-device|linux-direct-device)$'
else
 cmake --build "$build" --parallel 4
 ctest --test-dir "$build" --output-on-failure --no-tests=error
fi
mkdir -p dist/remote-linux-amd64
cp "$build/netgo-remote" apps/linux/netgo-remote.desktop THIRD_PARTY_NOTICES.md dist/remote-linux-amd64/
cp docs/DIRECT.zh-CN.md dist/remote-linux-amd64/README.md
(cd dist/remote-linux-amd64 && sha256sum netgo-remote netgo-remote.desktop THIRD_PARTY_NOTICES.md README.md > SHA256SUMS)
version=$(python3 -B scripts/build_config.py --target linux-client --field version)
tar -czf "dist/NetGo-${version}-remote-linux-amd64.tar.gz" -C dist remote-linux-amd64/netgo-remote remote-linux-amd64/netgo-remote.desktop remote-linux-amd64/THIRD_PARTY_NOTICES.md remote-linux-amd64/README.md remote-linux-amd64/SHA256SUMS
if "$remote_only"; then exit 0; fi
mkdir -p dist/linux-desktop-amd64
cp "$build/netgo-desktop" dist/linux-desktop-amd64/netgo-desktop
(cd dist/linux-desktop-amd64 && sha256sum netgo-desktop > SHA256SUMS)
