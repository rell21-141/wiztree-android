#!/bin/bash
# Build WizTree Android vN — usage: ./build.sh <versionCode> <versionName>
set -euo pipefail
VC=${1:-10}; VN=${2:-0.2.8}
AAPT2=$PREFIX/bin/aapt2
PLATFORM=$PREFIX/share/android-sdk/platforms/android-36/android.jar
BT=$PREFIX/share/android-sdk/build-tools/35.0.0
export JAVA_HOME=$PREFIX/lib/jvm/java-21-openjdk
export PATH=$JAVA_HOME/bin:$PREFIX/bin:$PATH
cd "$(dirname "$0")"

echo "[1/5] cargo build (target aarch64-linux-android)"
(cd app && cargo build --release --target aarch64-linux-android)

echo "[2/5] aapt2 compile+link"
rm -f build/res.zip build/base.apk
$AAPT2 compile --dir app/res -o build/res.zip
sed "s/android:versionCode=\"[0-9]*\"/android:versionCode=\"$VC\"/; s/android:versionName=\"[^\"]*\"/android:versionName=\"$VN\"/" app/src/AndroidManifest.xml > build/AndroidManifest.xml
$AAPT2 link -o build/base.apk -I $PLATFORM --manifest build/AndroidManifest.xml build/res.zip

echo "[3/5] append .so (stored, lib/arm64-v8a)"
mkdir -p build/lib/arm64-v8a && cp app/target/aarch64-linux-android/release/libwiztree.so build/lib/arm64-v8a/
python3 - <<PY
import zipfile
with zipfile.ZipFile('build/base.apk','a') as z:
    zi = zipfile.ZipInfo('lib/arm64-v8a/libwiztree.so')
    zi.compress_type = zipfile.ZIP_STORED
    zi.external_attr = 0o644 << 16
    z.writestr(zi, open('build/lib/arm64-v8a/libwiztree.so','rb').read())
PY

echo "[4/5] sign"
rm -f build/wiztree-v$VN-signed.apk
java -jar $BT/lib/apksigner.jar sign --ks signing/release.keystore \
  --ks-pass pass:wiztree2026 --key-pass pass:wiztree2026 \
  --out build/wiztree-v$VN-signed.apk build/base.apk

echo "[5/5] verify"
java -jar $BT/lib/apksigner.jar verify build/wiztree-v$VN-signed.apk && \
ls -la build/wiztree-v$VN-signed.apk && echo "BUILD OK: wiztree-v$VN-signed.apk"
