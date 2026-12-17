#!/usr/bin/env bash
# Run only against a disposable emulator that has finished booting.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
src="$here/../../../android/src/main/java/com/mux/reactnativeplayer"
sdk="${ANDROID_HOME:?Set ANDROID_HOME}"
android="$sdk/platforms/android-36/android.jar"
tools="$sdk/build-tools/36.0.0"
stdlib="$(dirname "$(readlink -f "$(command -v kotlinc)")")/../lib/kotlin-stdlib.jar"
pkg=com.mux.reactnativeplayer.smoke
[[ $(adb get-serialno) == emulator-* ]] || { echo 'Select one running emulator' >&2; exit 1; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/classes" "$work/assets"
cp "${1:?Provide a 640x320 calibration MP4}" "$work/assets/panorama.mp4"

# Build the two production classes and a platform-only test Activity, without
# a second Gradle project, SDK credentials, or a dependency on an external stream.
javac --release 17 -d "$work/classes" "$src/MuxSurfaceRouter.java"
kotlinc -jvm-target 17 -classpath "$android:$work/classes" -d "$work/classes" \
  "$src/SpatialOutput.kt" "$here/SurfaceSmoke.kt"
cd "$work"
jar cf app.jar -C classes .
"$tools/d8" --release --min-api 29 --lib "$android" --output . app.jar "$stdlib" > dex.log 2>&1 || {
  tail -80 dex.log >&2
  exit 1
}
"$tools/aapt2" link -I "$android" --manifest "$here/AndroidManifest.xml" -A assets -0 mp4 -o raw.apk
zip -q raw.apk classes*.dex
"$tools/zipalign" -f 4 raw.apk aligned.apk
keytool -genkeypair -keystore smoke.p12 -alias smoke -keyalg RSA -validity 2 \
  -storepass ephemeral -dname CN=Emulator
"$tools/apksigner" sign --ks smoke.p12 --ks-pass pass:ephemeral --out smoke.apk aligned.apk

adb install --no-incremental smoke.apk
trap 'adb uninstall "$pkg" >/dev/null || true; rm -rf "$work"' EXIT
adb shell wm dismiss-keyguard
# Require three consecutive cold launches. A later success must never
# conceal a decoder handoff failure on a previous launch.
for attempt in 1 2 3; do
  run="${work##*/}-$attempt"
  adb shell am start -S -W -n "$pkg/com.mux.reactnativeplayer.SurfaceSmoke" --es run "$run"
  passed=false
  for _ in {1..60}; do
    adb logcat -d -v brief -s MuxSurfaceTest:I AndroidRuntime:E > result.log
    if grep -Fq "PASS $run 640x320" result.log; then
      grep -F "PASS $run 640x320" result.log
      passed=true
      break
    fi
    sleep 1
  done
  if [[ "$passed" != true ]]; then
    cat result.log >&2
    pid=$(adb shell pidof "$pkg" | tr -d '\r' || true)
    if [[ -n "$pid" ]]; then adb logcat -d --pid="$pid" -t 90 || true; fi
    echo "Android did not complete handoff on launch $attempt." >&2
    exit 1
  fi
done
