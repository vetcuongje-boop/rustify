#!/bin/bash
# Builds the app for iPhones and iPads on Linux, without a Mac and without Apple's SDK.
#
#   scripts/ios/build-linux.sh        then scripts/package-ios.sh makes the IPA
#
# Needs clang, lld and llvm of one version, python3 with pip, and
# `rustup target add aarch64-apple-ios`. The C headers and the symbols of the system library come
# from zig, which ships the ones Apple publishes as open source. Everything else the linker has to
# know is the list in symbols.txt. A symbol that is missing there stops the build.
set -euo pipefail
cd "$(dirname "$0")/../.."
work=${XDG_CACHE_HOME:-$HOME/.cache}/rustify-ios
sdk=$work/sdk
mkdir -p "$work"
if [ ! -d "$work/zig/ziglang" ]; then
    echo 'ziglang==0.17.1 --hash=sha256:ea6cc5d87b033cf0aedfbc8f9549a908cae6c50ac31f1698188fa48a74524b54' > "$work/zig.txt"
    python3 -m pip download -q --no-deps --require-hashes --only-binary :all: \
        --platform manylinux2010_x86_64 -r "$work/zig.txt" -d "$work"
    python3 -m zipfile -e "$work"/ziglang-*.whl "$work/zig"
fi
python3 scripts/ios/sdk.py "$work/zig/ziglang/lib/libc" "$sdk"

# Tools and build scripts ask xcrun where the SDK is.
mkdir -p "$work/bin"
printf '#!/bin/bash\ncase "$*" in *version*) echo 16.0 ;; *) echo "%s" ;; esac\n' "$sdk" > "$work/bin/xcrun"
chmod +x "$work/bin/xcrun"

export PATH="$work/bin:$PATH" SDKROOT="$sdk"
export IPHONEOS_DEPLOYMENT_TARGET="${IPHONEOS_DEPLOYMENT_TARGET:-16.0}"
export CC_aarch64_apple_ios=clang AR_aarch64_apple_ios=llvm-ar
export CARGO_TARGET_AARCH64_APPLE_IOS_LINKER=clang
flags=(-fuse-ld=lld -Wl,-S -Wl,-adhoc_codesign -Wl,--error-limit=0)
export CARGO_TARGET_AARCH64_APPLE_IOS_RUSTFLAGS="${flags[*]/#/-Clink-arg=}"
# The strip of this system does not know the format. The linker leaves the names out instead.
export CARGO_PROFILE_RELEASE_STRIP=none
cargo build --locked --release --target aarch64-apple-ios -p rustify "$@"

# What has to be on the device: every library, and what is asked of the system library. The list
# of the latter is that of macOS, so nothing here may be from a Mac only.
app=target/aarch64-apple-ios/release/Rustify
{
    llvm-objdump --macho --dylibs-used "$app"
    llvm-objdump --macho --private-headers "$app" | grep -A6 LC_BUILD_VERSION
    llvm-nm -u -m "$app" | sed -n 's/.*external \(_[^ ]*\).*(from libSystem.*/\1/p' | sort | fmt -w 180
} > "$work/uses.txt"
cat "$work/uses.txt"
# Tools that install the app replace this signature. Not all of them can add one.
llvm-objdump --macho --private-headers "$app" > "$work/headers.txt"
grep -q LC_CODE_SIGNATURE "$work/headers.txt" || { echo "error: the linker did not sign the program"; exit 1; }
