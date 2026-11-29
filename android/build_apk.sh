#!/usr/bin/env bash
set -euo pipefail

# Pure Android SDK APK packager for BuffCord (BC.apk) — zero Gradle / AndroidX bloat.
# Usage: bash android/build_apk.sh <so_dir> <out_apk> <version_name> <version_code>

SO_DIR="${1:-target/android-libs}"
OUT_APK="${2:-BC.apk}"
VERSION_NAME="${3:-2.2.0}"
VERSION_CODE="${4:-220}"

ANDROID_SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-/usr/local/lib/android/sdk}}"
if [[ ! -d "$ANDROID_SDK" ]]; then
  echo "::error::Android SDK not found at $ANDROID_SDK"
  exit 1
fi

# Pick android-34 or highest available platform jar >= 34
ANDROID_JAR=""
if [[ -f "$ANDROID_SDK/platforms/android-34/android.jar" ]]; then
  ANDROID_JAR="$ANDROID_SDK/platforms/android-34/android.jar"
else
  ANDROID_JAR="$(find "$ANDROID_SDK/platforms" -maxdepth 2 -name 'android.jar' | sort -V | tail -n 1)"
fi
if [[ -z "$ANDROID_JAR" || ! -f "$ANDROID_JAR" ]]; then
  echo "::error::No android.jar found under $ANDROID_SDK/platforms"
  exit 1
fi

BUILD_TOOLS="$(find "$ANDROID_SDK/build-tools" -mindepth 1 -maxdepth 1 -type d | sort -V | tail -n 1)"
if [[ -z "$BUILD_TOOLS" || ! -x "$BUILD_TOOLS/aapt2" ]]; then
  echo "::error::Android build-tools (aapt2/d8/zipalign/apksigner) not found under $ANDROID_SDK/build-tools"
  exit 1
fi

echo "Using Android platform: $ANDROID_JAR"
echo "Using Android build-tools: $BUILD_TOOLS"

if [[ ! -f "$SO_DIR/arm64-v8a/libbuffcord.so" ]]; then
  echo "::error::Missing $SO_DIR/arm64-v8a/libbuffcord.so"
  exit 1
fi

BUILD_DIR="target/apk-build"
rm -rf "$BUILD_DIR"
mkdir -p "$BUILD_DIR/gen" "$BUILD_DIR/classes" "$BUILD_DIR/dex"

# 1. Compile resources with aapt2
"$BUILD_TOOLS/aapt2" compile \
  --dir android/res \
  -o "$BUILD_DIR/res.zip"

# 2. Link resources + AndroidManifest.xml and generate R.java
"$BUILD_TOOLS/aapt2" link \
  -I "$ANDROID_JAR" \
  --manifest android/AndroidManifest.xml \
  --min-sdk-version 26 \
  --target-sdk-version 34 \
  --version-code "$VERSION_CODE" \
  --version-name "$VERSION_NAME" \
  --java "$BUILD_DIR/gen" \
  -o "$BUILD_DIR/base.apk" \
  "$BUILD_DIR/res.zip"

# 3. Compile Java shell + generated R.java
mapfile -t JAVA_FILES < <(find "$BUILD_DIR/gen" android/src -name '*.java' | sort)
javac \
  -encoding UTF-8 \
  -source 8 \
  -target 8 \
  -Xlint:-options \
  -classpath "$ANDROID_JAR" \
  -d "$BUILD_DIR/classes" \
  "${JAVA_FILES[@]}"

# 4. Convert Java bytecode to Android DEX via d8
mapfile -t CLASS_FILES < <(find "$BUILD_DIR/classes" -name '*.class' | sort)
"$BUILD_TOOLS/d8" \
  --release \
  --min-api 26 \
  --lib "$ANDROID_JAR" \
  --output "$BUILD_DIR/dex" \
  "${CLASS_FILES[@]}"

# 5. Assemble base APK + classes.dex + Rust native libraries (arm64-v8a, armeabi-v7a)
python3 - "$BUILD_DIR/base.apk" "$BUILD_DIR/dex" "$SO_DIR" "$BUILD_DIR/unsigned.apk" <<'PYEOF'
import os
import sys
import zipfile

base_apk, dex_dir, so_dir, out_apk = sys.argv[1:5]

with zipfile.ZipFile(base_apk, "r") as zin, zipfile.ZipFile(out_apk, "w") as zout:
    for item in zin.infolist():
        data = zin.read(item.filename)
        zout.writestr(item, data)

    for fname in sorted(os.listdir(dex_dir)):
        if fname.endswith(".dex"):
            zout.write(
                os.path.join(dex_dir, fname),
                arcname=fname,
                compress_type=zipfile.ZIP_DEFLATED,
            )

    for abi in ("arm64-v8a", "armeabi-v7a", "x86_64"):
        so_path = os.path.join(so_dir, abi, "libbuffcord.so")
        if os.path.isfile(so_path):
            zout.write(
                so_path,
                arcname=f"lib/{abi}/libbuffcord.so",
                compress_type=zipfile.ZIP_STORED,
            )
            print(f"Packed lib/{abi}/libbuffcord.so ({os.path.getsize(so_path):,} bytes)")
PYEOF

# 6. Page-align APK for fast memory-mapped loading
"$BUILD_TOOLS/zipalign" -f -p 4 "$BUILD_DIR/unsigned.apk" "$BUILD_DIR/aligned.apk"

# 7. Sign APK (uses optional repo secret keystore, or creates a fresh release signing cert)
KEYSTORE_PATH="$BUILD_DIR/buffcord-release.p12"
KS_PASS="${ANDROID_KEYSTORE_PASSWORD:-buffcord-release-pass}"
KEY_PASS="${ANDROID_KEY_PASSWORD:-$KS_PASS}"
KEY_ALIAS="${ANDROID_KEY_ALIAS:-buffcord}"

if [[ -n "${ANDROID_KEYSTORE_BASE64:-}" ]]; then
  echo "$ANDROID_KEYSTORE_BASE64" | base64 -d > "$KEYSTORE_PATH"
else
  keytool -genkeypair \
    -keystore "$KEYSTORE_PATH" \
    -storetype PKCS12 \
    -storepass "$KS_PASS" \
    -keypass "$KEY_PASS" \
    -alias "$KEY_ALIAS" \
    -keyalg RSA \
    -keysize 2048 \
    -validity 10000 \
    -dname "CN=BuffCord, OU=Buffer, O=Buffer, L=Stockholm, C=SE" \
    >/dev/null 2>&1
fi

"$BUILD_TOOLS/apksigner" sign \
  --v1-signing-enabled true \
  --v2-signing-enabled true \
  --v3-signing-enabled true \
  --ks "$KEYSTORE_PATH" \
  --ks-pass "pass:$KS_PASS" \
  --key-pass "pass:$KEY_PASS" \
  --ks-key-alias "$KEY_ALIAS" \
  --out "$OUT_APK" \
  "$BUILD_DIR/aligned.apk"

# 8. Verify APK signature & print summary
"$BUILD_TOOLS/apksigner" verify --verbose "$OUT_APK"
sha256sum "$OUT_APK" > "${OUT_APK}.sha256"
ls -lh "$OUT_APK" "${OUT_APK}.sha256"
