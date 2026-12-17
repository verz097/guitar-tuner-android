#!/bin/bash
# Сборка APK гитарного тюнера на этой машине: Rust-ядро, Java-прослойка,
# ресурсы через aapt2 и подпись apksigner.
set -euo pipefail
cd "$(dirname "$0")"

# Пароль keystore не хранится в репозитории: задайте его в окружении.
: "${KEYSTORE_PASS:?Set KEYSTORE_PASS to your keystore password}"

export RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo
export PATH=/opt/cargo/bin:$PATH
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=/opt/android/clang-android
export CC_aarch64_linux_android=/opt/android/clang-android
export AR_aarch64_linux_android=/usr/bin/llvm-ar
# Таблицы раскрутки не нужны при panic=abort, а ICF и gc-sections убирают
# одинаковый и мёртвый код — это заметно уменьшает библиотеку.
export RUSTFLAGS="-C force-unwind-tables=no -C link-arg=-Wl,--gc-sections -C link-arg=-Wl,--icf=all"

SDK_JAR=/opt/android/android-28.jar
R8_JAR=/opt/android/r8.jar
APKSIGNER=/opt/android/apksigner.jar
BUILD_TOOLS=/opt/android/tools
export LD_LIBRARY_PATH="$BUILD_TOOLS/lib/aarch64-linux-gnu:$BUILD_TOOLS/lib/aarch64-linux-gnu/android:$BUILD_TOOLS/lib"
JAVA=/usr/lib/jvm/java-21-openjdk/bin/java
JAVAC=/usr/lib/jvm/java-21-openjdk/bin/javac
KEYTOOL=/usr/lib/jvm/java-21-openjdk/bin/keytool

BUILD=build
rm -rf "$BUILD"
mkdir -p "$BUILD/classes" "$BUILD/dex" "$BUILD/res"

echo "== Rust"
cargo build --release --offline --target aarch64-linux-android

echo "== Java"
"$JAVAC" --release 8 -classpath "$SDK_JAR" -d "$BUILD/classes" \
    java/dev/guitartuner/MainActivity.java
"$JAVA" -cp "$R8_JAR" com.android.tools.r8.D8 --lib "$SDK_JAR" \
    --min-api 26 --output "$BUILD/dex" \
    "$BUILD/classes/dev/guitartuner/MainActivity.class"

echo "== Resources"
"$BUILD_TOOLS/bin/aapt2" compile --dir res -o "$BUILD/res/resources.zip"
"$BUILD_TOOLS/bin/aapt2" link \
    -I "$SDK_JAR" \
    --manifest AndroidManifest.xml \
    --min-sdk-version 26 --target-sdk-version 34 \
    --version-code 5 --version-name 1.4 \
    -o "$BUILD/base.apk" \
    "$BUILD/res/resources.zip"

echo "== Package"
cd "$BUILD"
cp dex/classes.dex .
mkdir -p lib/arm64-v8a
cp ../target/aarch64-linux-android/release/libguitartuner.so lib/arm64-v8a/
# classes.dex можно сжать, нативную библиотеку — нет: Android грузит её
# прямо из APK (extractNativeLibs=false), значит нужен store и выравнивание.
python3 - <<'PY'
import zipfile
apk = 'base.apk'
with zipfile.ZipFile(apk, 'a', zipfile.ZIP_DEFLATED) as z:
    z.write('classes.dex', 'classes.dex', compress_type=zipfile.ZIP_DEFLATED)
with zipfile.ZipFile(apk, 'a', zipfile.ZIP_STORED) as z:
    z.write('lib/arm64-v8a/libguitartuner.so', 'lib/arm64-v8a/libguitartuner.so',
            compress_type=zipfile.ZIP_STORED)
PY

"$BUILD_TOOLS/bin/zipalign" -f -p 4 base.apk aligned.apk

if [ ! -f ../keystore.jks ]; then
    echo "== Keystore"
    "$KEYTOOL" -genkeypair -keystore ../keystore.jks -storepass "$KEYSTORE_PASS" \
        -keypass "$KEYSTORE_PASS" -alias tuner -keyalg RSA -keysize 2048 \
        -validity 10000 -dname "CN=Guitar Tuner, O=dev.guitartuner, C=RU"
fi

echo "== Sign"
"$JAVA" -jar "$APKSIGNER" sign \
    --ks ../keystore.jks --ks-pass pass:"$KEYSTORE_PASS" --key-pass pass:"$KEYSTORE_PASS" \
    --out ../guitar-tuner.apk aligned.apk
"$JAVA" -jar "$APKSIGNER" verify --print-certs ../guitar-tuner.apk | head -6
cd ..
"$BUILD_TOOLS/bin/aapt2" dump badging guitar-tuner.apk | head -6
ls -lh guitar-tuner.apk
