#!/usr/bin/env bash
# Compila MiauFiles para Android (arm64) y arma el APK firmado.
# Requisitos: rustup target add aarch64-linux-android; NDK r27+; build-tools 35; platform android-35.
#   ANDROID_NDK_HOME   → carpeta del NDK
#   ANDROID_BUILD_TOOLS → carpeta con aapt2, d8, zipalign, apksigner
#   ANDROID_JAR        → android.jar de la plataforma
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$(pwd)
NDK=${ANDROID_NDK_HOME:-$HOME/android/android-ndk-r27d}
BT=${ANDROID_BUILD_TOOLS:-$HOME/android/android-15}
AJAR=${ANDROID_JAR:-$HOME/android/android-35/android.jar}
API=26
VERSION=$(grep '^version' Cargo.toml | head -1 | cut -d'"' -f2)
TOOL=$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin

export CC_aarch64_linux_android=$TOOL/aarch64-linux-android$API-clang
export CXX_aarch64_linux_android=$TOOL/aarch64-linux-android$API-clang++
export AR_aarch64_linux_android=$TOOL/llvm-ar
export RANLIB_aarch64_linux_android=$TOOL/llvm-ranlib
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=$CC_aarch64_linux_android
export CXXSTDLIB_aarch64_linux_android=c++_static
export ANDROID_NDK_HOME=$NDK
# En Android pthread vive dentro de libc; unrar pide -lpthread, así que se da una biblioteca vacía.
STUBS=$ROOT/target/android-stubs
mkdir -p "$STUBS" && [ -f "$STUBS/libpthread.a" ] || "$TOOL/llvm-ar" rc "$STUBS/libpthread.a"
# unrar es C++ y no pide su biblioteca estándar: se enlaza libc++ estática al final.
export CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="-L $STUBS -C link-arg=-lc++_static -C link-arg=-lc++abi"

echo "== Rust (aarch64-linux-android) =="
cargo build --release --target aarch64-linux-android --lib

OUT=$ROOT/target/apk
rm -rf "$OUT" && mkdir -p "$OUT/classes" "$OUT/lib/arm64-v8a" "$OUT/res"
cp target/aarch64-linux-android/release/libmiaufiles.so "$OUT/lib/arm64-v8a/"

echo "== Java =="
javac -nowarn -source 11 -target 11 -classpath "$AJAR" -d "$OUT/classes" android/java/com/miau/files/*.java 2>&1 | grep -v "warning: \[options\]" || true
"$BT/d8" --release --min-api $API --lib "$AJAR" --output "$OUT" $(find "$OUT/classes" -name '*.class')

echo "== Recursos y empaquetado =="
"$BT/aapt2" compile --dir android/res -o "$OUT/res.zip"
"$BT/aapt2" link -o "$OUT/base.apk" -I "$AJAR" --manifest android/AndroidManifest.xml \
    --min-sdk-version $API --target-sdk-version 34 --version-name "$VERSION" "$OUT/res.zip"
( cd "$OUT" && zip -q -0 base.apk classes.dex && zip -q -0 -r base.apk lib )
"$BT/zipalign" -f -p 4 "$OUT/base.apk" "$OUT/aligned.apk"

KS=android/miaufiles.keystore
if [ ! -f "$KS" ]; then
    keytool -genkeypair -keystore "$KS" -storepass miaufiles -keypass miaufiles -alias miaufiles \
        -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=MiauFiles, O=JIUN2, C=MX" >/dev/null 2>&1
fi
mkdir -p target/dist
APK=target/dist/MiauFiles-$VERSION-android-arm64.apk
"$BT/apksigner" sign --ks "$KS" --ks-pass pass:miaufiles --key-pass pass:miaufiles --ks-key-alias miaufiles --out "$APK" "$OUT/aligned.apk"
"$BT/apksigner" verify "$APK"
ls -la "$APK"
