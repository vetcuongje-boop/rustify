#!/bin/bash
# Puts the iOS build into an IPA. Run it after one of
#
#   cargo build --locked --release --target aarch64-apple-ios -p rustify     on a Mac with Xcode
#   scripts/ios/build-linux.sh                                               on Linux
#
# On Linux it needs ImageMagick, zip and python3.
#
# The IPA has no signature of an Apple account. Whatever installs it (AltStore, SideStore,
# Sideloadly, Xcode) signs it with yours. BUNDLE_ID changes the name the app is known by.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VERSION="${VERSION:-$(grep '^version = "' "$ROOT/Cargo.toml" | head -1 | cut -d'"' -f2)}"
BUILD="${BUILD:-1}"
BUNDLE_ID="${BUNDLE_ID:-com.rustify.Rustify}"
MIN_IOS="${IPHONEOS_DEPLOYMENT_TARGET:-14.0}"
BIN="${1:-$ROOT/target/aarch64-apple-ios/release/Rustify}"
OUT="${OUT:-$ROOT/dist/ios}"

test -f "$BIN" || { echo "missing binary: $BIN"; exit 1; }
rm -rf "$OUT"
APP="$OUT/Payload/Rustify.app"
mkdir -p "$APP"
install -m 755 "$BIN" "$APP/Rustify"
install -m 644 "$ROOT/LICENSE" "$APP/LICENSE.txt"

# Names that iOS looks up by itself, with the size in points and the scale.
icon() {
    if [ "$(uname)" = Darwin ]; then
        sips -z "$1" "$1" "$ROOT/assets/rustify_ios.png" --out "$APP/$2.png" >/dev/null
    else
        convert "$ROOT/assets/rustify_ios.png" -resize "$1x$1" -strip -define png:color-type=2 "$APP/$2.png"
    fi
}
icon 120 AppIcon60x60@2x
icon 180 AppIcon60x60@3x
icon 76 AppIcon76x76~ipad
icon 152 AppIcon76x76@2x~ipad
icon 167 AppIcon83.5x83.5@2x~ipad

# Which SDK it was built with. Without one there is nothing to name.
SDK=
if [ "$(uname)" = Darwin ]; then
    SDK_VERSION="$(xcrun --sdk iphoneos --show-sdk-version)"
    SDK="<key>DTPlatformVersion</key>
    <string>${SDK_VERSION}</string>
    <key>DTSDKName</key>
    <string>iphoneos${SDK_VERSION}</string>
    <key>DTSDKBuild</key>
    <string>$(xcrun --sdk iphoneos --show-sdk-build-version)</string>"
fi
cat > "$APP/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleLocalizations</key>
    <array>
        <string>en</string>
        <string>de</string>
        <string>es</string>
        <string>pl</string>
        <string>ru</string>
    </array>
    <key>CFBundleDisplayName</key>
    <string>Rustify</string>
    <key>UIFileSharingEnabled</key>
    <true/>
    <key>LSSupportsOpeningDocumentsInPlace</key>
    <true/>
    <key>CFBundleExecutable</key>
    <string>Rustify</string>
    <key>CFBundleIdentifier</key>
    <string>${BUNDLE_ID}</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>Rustify</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>${VERSION}</string>
    <key>CFBundleVersion</key>
    <string>${BUILD}</string>
    <key>CFBundleSupportedPlatforms</key>
    <array>
        <string>iPhoneOS</string>
    </array>
    <key>CFBundleIcons</key>
    <dict>
        <key>CFBundlePrimaryIcon</key>
        <dict>
            <key>CFBundleIconFiles</key>
            <array>
                <string>AppIcon60x60</string>
            </array>
        </dict>
    </dict>
    <key>CFBundleIcons~ipad</key>
    <dict>
        <key>CFBundlePrimaryIcon</key>
        <dict>
            <key>CFBundleIconFiles</key>
            <array>
                <string>AppIcon60x60</string>
                <string>AppIcon76x76</string>
                <string>AppIcon83.5x83.5</string>
            </array>
        </dict>
    </dict>
    <key>DTPlatformName</key>
    <string>iphoneos</string>
    ${SDK}
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.music</string>
    <key>LSRequiresIPhoneOS</key>
    <true/>
    <key>MinimumOSVersion</key>
    <string>${MIN_IOS}</string>
    <key>UIDeviceFamily</key>
    <array>
        <integer>1</integer>
        <integer>2</integer>
    </array>
    <key>UIRequiredDeviceCapabilities</key>
    <array>
        <string>arm64</string>
        <string>metal</string>
    </array>
    <!-- Music goes on with the screen off and behind other apps. -->
    <key>UIBackgroundModes</key>
    <array>
        <string>audio</string>
    </array>
    <!-- The Files app and Finder can put music into the folder of the app. -->
    <key>UIFileSharingEnabled</key>
    <true/>
    <key>LSSupportsOpeningDocumentsInPlace</key>
    <true/>
    <!-- Without a launch screen iOS runs the app in a small window with black bars. -->
    <key>UILaunchScreen</key>
    <dict/>
    <key>UIUserInterfaceStyle</key>
    <string>Dark</string>
    <key>UIViewControllerBasedStatusBarAppearance</key>
    <true/>
    <key>CADisableMinimumFrameDurationOnPhone</key>
    <true/>
    <key>UISupportedInterfaceOrientations</key>
    <array>
        <string>UIInterfaceOrientationPortrait</string>
        <string>UIInterfaceOrientationLandscapeLeft</string>
        <string>UIInterfaceOrientationLandscapeRight</string>
    </array>
    <key>UISupportedInterfaceOrientations~ipad</key>
    <array>
        <string>UIInterfaceOrientationPortrait</string>
        <string>UIInterfaceOrientationPortraitUpsideDown</string>
        <string>UIInterfaceOrientationLandscapeLeft</string>
        <string>UIInterfaceOrientationLandscapeRight</string>
    </array>
</dict>
</plist>
PLIST
python3 - "$APP/Info.plist" <<'PY'
import plistlib, sys
with open(sys.argv[1], "rb") as f:
    info = plistlib.load(f)
with open(sys.argv[1], "wb") as f:
    plistlib.dump(info, f, fmt=plistlib.FMT_BINARY)
PY
printf 'APPL????' > "$APP/PkgInfo"

# An ad-hoc signature only makes the bundle complete. It does not install by itself. On Linux
# the linker has already put one into the program.
if [ "$(uname)" = Darwin ]; then
    codesign --force --sign - --timestamp=none "$APP"
fi

IPA="$OUT/Rustify-${VERSION}-ios-arm64.ipa"
(cd "$OUT" && zip -qry -9 "$IPA" Payload)
rm -rf "$OUT/Payload"
# iOS refuses to start a program without this bit.
zipinfo "$IPA" | grep -q "^-rwx.*Rustify.app/Rustify\$" || { echo "error: the program in the IPA is not executable"; exit 1; }
echo "Created:"
ls -lh "$IPA"
