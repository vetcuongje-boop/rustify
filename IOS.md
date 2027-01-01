# Rustify on iPhone and iPad

The same Rust code as on the desktop, with a layout for phones: tabs at the bottom, a player that opens over the page, and sheets for the queue, the lyrics and the devices. An iPad uses the desktop layout while the window is 600 points wide or more.

> [!WARNING]
> The IPA is unsigned, so iOS will not open it directly: a signing tool signs it with your Apple account on the device (see Installing).

Needs iOS or iPadOS 14 or later. On iOS 26 and later the glass edges bend further, like the system's own; ProMotion displays follow the frame rate picked in Settings → Appearance (10 to 144 fps, above the display rate it follows the display).

## Installing

The IPA has no signature of an Apple account, so iOS does not open it directly. A tool signs it with yours and installs it: [AltStore](https://altstore.io), [SideStore](https://sidestore.io), [TrollStore](https://trollstore.app) or [Sideloadly](https://sideloadly.io). With a free Apple account the app runs for seven days and then has to be signed again. With a paid developer account it is a year.

1. Download `Rustify-<version>-ios-arm64.ipa` from the [latest Release](https://github.com/vetcuongje-boop/rustify/releases/latest), or open **Actions**, **iOS**, the newest green run, and download **Rustify-ios** at the bottom (the same IPA inside a ZIP; GitHub sign-in required).
2. Unpack the ZIP. It contains `Rustify-<version>-ios-arm64.ipa`.
3. Open the IPA in the tool of your choice.
4. On the device, allow the developer in **Settings, General, VPN & Device Management**, and turn on **Developer Mode** in **Settings, Privacy & Security** if iOS asks for it.

## What is different

- Music goes on with the screen off. The lock screen and Control Center show the cover and control playback.
- Hold a song to get its menu. Swipe from the left edge to go back.
- Local files: put them into **Rustify** in the Files app, then add the folder in **Local files**.
- Not there: Discord, the mini player, the tray, custom CSS, looping videos, and updates from within the app.
- If the app crashes, the reason is in `rustify-crash.txt`, in **Rustify** in the Files app.

## Building

On Linux, without a Mac. It needs `clang`, `lld` and `llvm` of one version, Python with pip, ImageMagick and zip:

```sh
rustup target add aarch64-apple-ios
scripts/ios/build-linux.sh
scripts/package-ios.sh        # dist/ios/Rustify-<version>-ios-arm64.ipa
```

There is no SDK of Apple in it. The C headers and the symbols of the system library come from zig. What the app uses of the frameworks is listed in [`scripts/ios/symbols.txt`](scripts/ios/symbols.txt); new code that calls something else needs a new line there, and the linker says which.

On a Mac with Xcode:

```sh
rustup target add aarch64-apple-ios
IPHONEOS_DEPLOYMENT_TARGET=14.0 cargo build --locked --release --target aarch64-apple-ios -p rustify
scripts/package-ios.sh
```

`BUNDLE_ID=com.example.rustify scripts/package-ios.sh` gives the app another identifier.

To see the phone layout without a phone, `scripts/ui-lab.sh walk phone` goes through it on Linux and saves pictures to `target/ui-lab/shots`.
