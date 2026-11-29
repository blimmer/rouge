#!/bin/sh
set -eu
adb shell am force-stop dev.rouge.mobile.smoke
adb shell am start -W -n dev.rouge.mobile.smoke/.RougeActivity >/dev/null
for _ in $(seq 1 20); do
    if adb shell uiautomator dump /sdcard/rouge-smoke.xml >/dev/null && adb shell cat /sdcard/rouge-smoke.xml | grep -q 'Web page connected'; then
        exit 0
    fi
    sleep 1
done
printf '%s\n' 'No Rust callback from the embedded Android WebView' >&2
exit 1
