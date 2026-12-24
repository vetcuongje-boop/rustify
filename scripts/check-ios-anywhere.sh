#!/bin/bash
# Checks the Rust code for iOS on a computer without Xcode. It finds everything the compiler has to
# say, but builds nothing: C code of dependencies is not compiled, only answered with empty files.
set -euo pipefail
cd "$(dirname "$0")/.."

tools=$(mktemp -d)
trap 'rm -rf "$tools"' EXIT
mkdir "$tools/sdk" "$tools/bin"
cat > "$tools/cc" <<'CC'
#!/bin/bash
# Build scripts ask which compiler this is. Everything else gets an empty file.
out=
last=
for a in "$@"; do
    case $a in
    -E) exec gcc -E "${@: -1}" ;;
    esac
    [ "$last" = -o ] && out=$a
    last=$a
done
[ -z "$out" ] || : > "$out"
CC
cat > "$tools/ar" <<'AR'
#!/bin/bash
for a in "$@"; do
    case $a in
    *.a) [ -e "$a" ] || printf '!<arch>\n' > "$a" ;;
    esac
done
AR
cat > "$tools/bin/xcrun" <<XCRUN
#!/bin/bash
case "\$*" in
*version*) echo 18.0 ;;
*) echo "$tools/sdk" ;;
esac
XCRUN
chmod +x "$tools"/{cc,ar,bin/xcrun}
# Only xcrun goes on the path: build scripts themselves are linked with the real cc.
export PATH="$tools/bin:$PATH" SDKROOT="$tools/sdk" IPHONEOS_DEPLOYMENT_TARGET=16.0
export CC_aarch64_apple_ios="$tools/cc" CXX_aarch64_apple_ios="$tools/cc" AR_aarch64_apple_ios="$tools/ar"
cargo check --locked --target aarch64-apple-ios -p rustify "$@"
