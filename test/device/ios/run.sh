#!/usr/bin/env bash
# Build the production frame producer into a standalone simulator application.
set -euo pipefail
fixture=${1:?Usage: run.sh path/to/panorama.mp4}
here="$(cd "$(dirname "$0")" && pwd)"
native="$here/../../../ios"
scratch="$(mktemp -d)"
app="$scratch/MuxFrameSmoke.app"
bundle=dev.viro.MuxFrameSmoke
device=''
cleanup() {
  if [[ -n "$device" ]]; then
    xcrun simctl shutdown "$device" || true
    xcrun simctl delete "$device" || true
  fi
  rm -rf "$scratch"
}
trap cleanup EXIT
mkdir "$app"
cp "$here/Info.plist" "$app/"
cp "$fixture" "$app/panorama.mp4"
xcrun --sdk iphonesimulator clang -target "$(uname -m)-apple-ios17.0-simulator" \
  -isysroot "$(xcrun --sdk iphonesimulator --show-sdk-path)" -fobjc-arc -fblocks \
  -I "$native" "$native/MuxSpatialVideoFrames.m" "$here/main.m" \
  -framework UIKit -framework Foundation -framework AVFoundation -framework QuartzCore \
  -framework CoreVideo -framework CoreMedia -o "$app/MuxFrameSmoke"
codesign --force --sign - --timestamp=none "$app"

# Use a private simulator with a valid device/runtime pair from the runner.
pair="$(xcrun simctl list devices available -j | python3 -c '
import json, sys
devices = json.load(sys.stdin)["devices"]
for runtime in sorted((r for r in devices if ".iOS-" in r),
                      key=lambda r: tuple(map(int, r.split(".iOS-")[1].split("-"))),
                      reverse=True):
    for device in devices[runtime]:
        if device["name"].startswith("iPhone") and device.get("deviceTypeIdentifier"):
            print(device["deviceTypeIdentifier"], runtime)
            sys.exit(0)
sys.exit("No available iPhone Simulator")
')"
read -r model runtime <<< "$pair"
device="$(xcrun simctl create MuxFrameSmoke "$model" "$runtime")"
xcrun simctl bootstatus "$device" -b
xcrun simctl install "$device" "$app"
container="$(xcrun simctl get_app_container "$device" "$bundle" data)"
xcrun simctl launch "$device" "$bundle"
for ((i=0; i<90; i++)); do
  if [[ -s "$container/Documents/result.txt" ]]; then
    cat "$container/Documents/result.txt"
    grep -q '^PASS ' "$container/Documents/result.txt"
    exit
  fi
  sleep 1
done
echo 'No playback result from the simulator' >&2
xcrun simctl spawn "$device" log show --last 2m --predicate 'process == "MuxFrameSmoke"' | tail -60
exit 1
