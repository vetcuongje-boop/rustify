# Rustify 0.1.9

## What’s new

- **iOS joins the official downloads.** Every release now carries the unsigned IPA (`Rustify-0.1.9-ios-arm64.ipa`) next to the Windows, macOS and Linux builds. Sign it with AltStore, SideStore, TrollStore or Sideloadly and install it on iPhone/iPad (iOS 14+); the [iOS guide](https://github.com/vetcuongje-boop/rustify/blob/v0.1.9/IOS.md) walks through the steps.
- Faster everywhere: catalog, manifest and token requests use a dedicated fast connection lane, album pages load in parallel, the token and the stream manifest are fetched together, and the app prefetches the next tracks plus the rows already on screen — songs you can see start almost instantly.
- New manual switches in Settings: **Reduce quality** pins playback to the low stream, and **Listening History** stops completed plays from being reported to Spotify. The manual track fade is now short (30 ms) instead of a long crossfade.
- The iPhone/iPad player gets proper touch gestures: tap the cover to play/pause, flick sideways to skip, drag the cover to scrub with a live time preview, flick down to close, and an equalizer button right on the player deck. The mini player skips on a sideways flick, and landscape phones get a compact layout with the full-screen cover gradient in both skins.
- Albums can be downloaded for offline listening from the album page — four tracks at a time, with automatic offline fallback when the network drops.
- Local files read their embedded tags: ID3/FLAC title, artist, album, duration and bitrate now show up in the library, with quality badges (MP3 / Ogg / FLAC) on local tracks and embedded cover art on the player.
- Interface and startup polish: brighter, springier press feedback, lazy loading of the profile and secondary pages, a trimmed Liquid Glass blur chain on weaker GPUs, and startup cache cleanup moved off the UI thread.

## Updating from 0.1.8

Choose **Update Now** when prompted or open **Settings → Check for updates**. On iOS, install the new IPA over the old one with your signing tool to keep your sign-in.

## Downloads

| Platform | Files |
| --- | --- |
| Windows x64 | `Rustify-0.1.9-windows-x86_64-Setup.exe` (installer) or `Rustify-0.1.9-windows-x86_64.exe` (portable) |
| macOS 12+ (Apple Silicon and Intel) | `Rustify-0.1.9-macos-universal.dmg` or `.zip` |
| Linux x86_64 (glibc 2.39+) | `.deb`, `.rpm`, Arch `.pkg.tar.zst`, AppImage, `.tar.gz`, or the standalone binary |
| iOS / iPadOS 14+ | `Rustify-0.1.9-ios-arm64.ipa` (unsigned — sign with AltStore, SideStore, TrollStore or Sideloadly) |
| NixOS / Nix | `nix run github:vetcuongje-boop/rustify` or `nix profile install github:vetcuongje-boop/rustify` |

The macOS app is ad-hoc signed. See the [macOS guide](https://github.com/vetcuongje-boop/rustify/blob/v0.1.9/MACOS.md#running-on-a-mac) for first-launch instructions and the [iOS guide](https://github.com/vetcuongje-boop/rustify/blob/v0.1.9/IOS.md#installing) for sideloading the IPA.

[Full changelog](https://github.com/vetcuongje-boop/rustify/compare/v0.1.8...v0.1.9) · [License and third-party resources](https://github.com/vetcuongje-boop/rustify/tree/v0.1.9#license-and-third-party-resources)
