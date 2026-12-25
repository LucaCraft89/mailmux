#!/bin/bash
# Installs an x86_64 APK in a new emulator and fails unless the sign-in
# screen shows, then checks how formatted mail is drawn. Needs KVM and the Android SDK (ANDROID_HOME).
#   app/android/smoke.sh app.apk picture.png
set -euo pipefail
apk=$1 picture=$2
image="system-images;android-34;default;x86_64"
tools=$ANDROID_HOME/cmdline-tools/latest/bin
adb=$ANDROID_HOME/platform-tools/adb
# The two tools look in different places by themselves.
ANDROID_AVD_HOME=$(mktemp -d)
export ANDROID_AVD_HOME
yes | "$tools/sdkmanager" emulator platform-tools "$image" > /dev/null || true
echo no | "$tools/avdmanager" create avd -n mailmux -k "$image" -d pixel_6 --force
"$ANDROID_HOME/emulator/emulator" -avd mailmux -no-window -no-audio -no-boot-anim -no-snapshot \
  -gpu swiftshader_indirect &
trap '$adb emu kill || true' EXIT
timeout 300 "$adb" wait-for-device
timeout 300 "$adb" shell 'while [ "$(getprop sys.boot_completed)" != 1 ]; do sleep 2; done'
"$adb" install "$apk"
"$adb" logcat -c
"$adb" shell am start -W -n io.github.lucacraft89.mailmux/.MainActivity
shows=
for _ in $(seq 12); do
  sleep 5
  "$adb" shell uiautomator dump /sdcard/ui.xml > /dev/null || continue
  if "$adb" shell cat /sdcard/ui.xml | grep "Welcome to Mailmux" > /dev/null; then
    shows=1
    break
  fi
done
"$adb" exec-out screencap -p > "$picture"
if [ -z "$shows" ]; then
  "$adb" logcat -d -b crash,main | tail -100
  exit 1
fi
echo "The sign-in screen shows."

# A formatted message, whose render process ends once as if memory was short.
"$adb" uninstall io.github.lucacraft89.mailmux
"$adb" root
"$adb" wait-for-device
cd "$(dirname "$0")/.."
log=$(mktemp)
timeout 1200 flutter test integration_test -d emulator-5554 --reporter expanded --dart-define=LOSE_RENDERER=true > "$log" 2>&1 &
test=$!
while kill -0 $test 2> /dev/null; do
  if grep "MAIL VIEW SHOWS" "$log" > /dev/null; then
    sleep 2
    "$adb" exec-out screencap -p > "${picture%.png}-mail.png"
    "$adb" shell 'ps -A | grep -i -e webview -e mailmux; kill -9 $(pgrep -f [w]ebview.*sandboxed)' || true
    sleep 8
    "$adb" exec-out screencap -p > "${picture%.png}-mail-again.png"
    break
  fi
  sleep 1
done
if ! wait $test; then
  tail -60 "$log"
  "$adb" logcat -d -b crash
  "$adb" logcat -d | grep -i -e chromium -e " flutter " -e "Renderer" | tail -60
  exit 1
fi
echo "A formatted message shows, and comes back."
