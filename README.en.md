<div align="center">

<img src="assets/gateway-illustration.png" width="96" alt="Hermes Lite">

# Hermes Lite

**A lightweight, native [Hermes Agent](https://github.com/NousResearch/hermes-agent) client: fast startup, low memory, fully themeable**

[简体中文](README.md) · English

[![Release](https://img.shields.io/github/v/release/hejuntt1014/hermes-desktop-lite?label=desktop)](https://github.com/hejuntt1014/hermes-desktop-lite/releases/latest)
[![Android](https://img.shields.io/github/v/release/hejuntt1014/hermes-desktop-lite?include_prereleases&filter=android-*&label=android)](https://github.com/hejuntt1014/hermes-desktop-lite/releases)
[![Downloads](https://img.shields.io/github/downloads/hejuntt1014/hermes-desktop-lite/total)](https://github.com/hejuntt1014/hermes-desktop-lite/releases)
[![License](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

</div>

<p align="center">
  <img src="docs/screenshots/themes-hero.webp" alt="The Winter Night, Sweet Dream, Deep Sea and Summer Day live themes" width="100%">
  <br><sub>Live themes: Winter Night · Sweet Dream · Deep Sea · Summer Day (rendered in real time)</sub>
</p>

Hermes Lite connects to your own Hermes gateway from a desktop app built with Rust and GPUI or a mobile app built with Flutter.

> Hermes Lite is a community project and is not made by Nous Research.

- **Performance**: the main window appears 0.85 s after a cold start, with about a seventh of the official desktop client's memory use. See [Performance](#performance)
- **Themes**: 13 built-in themes, 9 of them animated, plus AI-assisted theme design. See [Live themes](#live-themes)
- **Desktop pet**: a built-in pet, Xiaoke, driven by her own Hermes conversation. See [Desktop pet](#desktop-pet)
- **[Windows work screen](work-screen/README.en.md)** lets Hermes use your open apps on a virtual display while you keep working on your main screen.
- **Computer use on Linux and macOS** (preview) runs on the built-in [LiteCUA](https://github.com/hejuntt1014/LiteCUA/tree/main/unix) engine. On the main screen it works in the background without taking your mouse or focus, and a panel at the top stops it at any time, as does Esc (macOS asks for Input Monitoring). Work screen only mode puts programs on a separate display (an X display on Linux, a virtual display on macOS) with a live preview. Linux has been tested on a virtual display; the macOS build has only been compiled and has not yet been tested on a real Mac.
- **[Desktop MCP](experiments/litecua-mcp-relay/README.md)** lets you add local tools under Settings → MCP → This computer. With computer use enabled, Lite sets up the relay for supported gateway profiles, including new ones.
- **Cross-platform**: desktop apps for Windows, macOS and Linux; mobile apps for Android and iOS

Bug reports and feature requests go to [Issues](https://github.com/hejuntt1014/hermes-desktop-lite/issues).

## Getting started

1. Install [Hermes Agent](https://github.com/NousResearch/hermes-agent), or have a remote gateway you can reach
2. Download the package for your system from the [latest release](https://github.com/hejuntt1014/hermes-desktop-lite/releases/latest) (see [Download](#download) below)
3. Open Lite, click "Connect to gateway", and choose a local or remote gateway

**If the system blocks the first launch**: the packages are not code-signed or notarized yet, so your system may warn you the first time you open Lite.

- **macOS**: open the app once, then go to System Settings → Privacy & Security and click "Open Anyway" near the bottom. If macOS says the app "is damaged and can't be opened", run `xattr -dr com.apple.quarantine "/Applications/Hermes Desktop Lite.app"` in Terminal (adjust the path to where you put it)
- **Windows**: when SmartScreen says "Windows protected your PC", click "More info", then "Run anyway"
- Every desktop package comes with a `.sha256` file so you can check the download

## Download

| Platform | Download |
| --- | --- |
| Windows x64 · Linux x64 · macOS on Apple Silicon | [Latest desktop release](https://github.com/hejuntt1014/hermes-desktop-lite/releases/latest) |
| Android ARM64 / x86_64 | [Android previews](https://github.com/hejuntt1014/hermes-desktop-lite/releases) |
| iOS | Build it yourself, see [Building](#building) |

If Windows reports that `VCRUNTIME140.dll` is missing at startup, install the [Microsoft Visual C++ v14 x64 Redistributable](https://aka.ms/vc14/vc_redist.x64.exe).

## Live themes

<table>
  <tr><td colspan="3" align="center"><img src="docs/screenshots/themes/cloud-post.jpg" alt="Cloud Post · Twilight Letter"><br><sub>Cloud Post · Twilight Letter</sub></td></tr>
  <tr>
    <td width="33%" align="center"><img src="docs/screenshots/themes/winter.jpg" alt="Winter Night · snowfall theme"><br><sub>Winter Night · snowfall</sub></td>
    <td width="33%" align="center"><img src="docs/screenshots/themes/kawaii.jpg" alt="Sweet Dream · hearts and stars theme"><br><sub>Sweet Dream · hearts and stars</sub></td>
    <td width="33%" align="center"><img src="docs/screenshots/themes/abyss.jpg" alt="Deep Sea · jellyfish and fish theme"><br><sub>Deep Sea · jellyfish and fish</sub></td>
  </tr>
  <tr>
    <td width="33%" align="center"><img src="docs/screenshots/themes/summer.jpg" alt="Summer Day · bubbles theme"><br><sub>Summer Day · bubbles</sub></td>
    <td width="33%" align="center"><img src="docs/screenshots/themes/spring.jpg" alt="Sakura Spring · petals theme"><br><sub>Sakura Spring · petals</sub></td>
    <td width="33%" align="center"><img src="docs/screenshots/themes/autumn.jpg" alt="Golden Autumn · leaves theme"><br><sub>Golden Autumn · leaves</sub></td>
  </tr>
  <tr>
    <td width="33%" align="center"><img src="docs/screenshots/themes/frost.jpg" alt="Clear Snow · snowfall theme"><br><sub>Clear Snow · snowfall</sub></td>
    <td width="33%" align="center"><img src="docs/screenshots/themes/xiaoke.jpg" alt="Little Claude · night sky theme"><br><sub>Little Claude · night sky</sub></td>
    <td width="33%" align="center"><img src="docs/screenshots/themes/terminal.jpg" alt="Blue Hour theme"><br><sub>Blue Hour</sub></td>
  </tr>
  <tr>
    <td width="33%" align="center"><img src="docs/screenshots/themes/default.jpg" alt="Default theme"><br><sub>Default</sub></td>
    <td width="33%" align="center"><img src="docs/screenshots/themes/pink.jpg" alt="Pink theme"><br><sub>Pink</sub></td>
    <td width="33%" align="center"><img src="docs/screenshots/themes/paper.jpg" alt="Parchment theme"><br><sub>Parchment</sub></td>
  </tr>
</table>

- Winter Night, Clear Snow, Sakura Spring, Summer Day, Golden Autumn, Sweet Dream, Little Claude, Deep Sea and Cloud Post support live animation. Particles in Sakura Spring, Golden Autumn, Summer Day and Sweet Dream respond to the pointer.
- **Cloud Post** offers Twilight Letter and Sky Whale wallpapers under **Settings → Appearance**.
- **Wallpapers**: each theme keeps its own wallpaper, image opacity and window transparency; the ↺ badge on a theme card restores its defaults
- **AI theme design**: in Settings → Appearance, click "✨ Design with AI". Hermes turns a description into a palette, a particle effect and a wallpaper (when the gateway has an image backend), and returns a theme card in the chat to preview before installing
- **Theme packages**: themes export as `.hermes-theme` files; see the [theme format](docs/theme-format.md)

## Performance

On Windows x64, Lite v0.1.0 took **84% less time** than the official Hermes Desktop client to display a reply when restoring the same conversation from a cold start. Its process tree used **86% less private memory**.

| Metric | Hermes Lite v0.1.0 | Official Hermes Desktop |
| --- | ---: | ---: |
| Cold start to main window | 0.851 s | 3.141 s |
| Cold start to visible historical reply | 1.270 s | 8.159 s |
| Private memory after cold start | 65.0 MiB | 466.8 MiB |
| Warm start to main window | 204 ms | 358 ms |
| Private memory after warm start | 191.0 MiB | 747.4 MiB |

Both clients used the same profile and restored the same conversation containing one prompt and one reply. Figures are medians of three runs. The official client was built from upstream commit `e96221fa73d2`.

## Desktop pet

<p align="center">
  <img src="docs/screenshots/pet-demo.gif" alt="Xiaoke walking up to a window and pushing it aside" width="640">
  <br><sub>Pushing a window: she walks up to its edge, shoves it aside and drops down. <a href="docs/screenshots/pet-demo.mp4">Screen recording (MP4)</a>: standing on a window, climbing, pushing a window</sub>
</p>

Lite ships with a desktop pet, Xiaoke (小可酱). She is more than an animated sticker: every pet has its own Hermes conversation as a "brain", so she notices what happens on your computer, chats with you, teaches herself new moves and picks up habits that fit your routine.

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/pet-settings.jpg" alt="Pet settings: needs, affection and desktop games"></td>
    <td width="50%"><img src="docs/screenshots/pet-habits.jpg" alt="Learned moves and habits"></td>
  </tr>
</table>

<p align="center">
  <img src="docs/screenshots/pet-games.jpg" alt="Playing gomoku with Xiaoke in a speech-bubble window above her head" width="100%">
  <br><sub>Mini games open in a speech bubble above her, and she chats while you play</sub>
</p>

- **Ready out of the box**: her look and the moves she knows are built into Lite. On a gateway that doesn't have her yet, the Desktop pet settings page offers to install her in one click; from then on she is an ordinary pet on that gateway, visible to other devices and clients
- **Raising her**: fullness, mood, energy and affection change over time; she reacts to pats, pokes and treats. Finished tasks and playtime drop fish, rice balls, milk, cake and candy
- **Brain**: her brain is a Hermes conversation on your gateway, in a `lite-pet` profile of its own (created on first use; it shares your keys and model and never reads or writes your main profile’s memories and skills). The client sends it short reports of what she noticed (tasks finishing or failing, questions waiting for you, the app you're in, you leaving and coming back, optional screenshots) and the brain decides what to say and do. Double-click her to ask a question; drop files on her to have them summarised, translated or reviewed
- **Self-evolution**: as affection grows, the brain draws new moves for her with the `pet-evolution` skill, or you can ask for one in settings. Moves carry a thin guide line marking where she sits or the wall she holds, and the client uses it to place her exactly on a window edge or the screen edge. With self-evolution enabled, Lite installs or updates the skill in the gateway’s `lite-pet` profile (the brain’s own profile, created on first use) and keeps a newer installed release.
- **Habits**: the brain gives moves trigger rules, such as "stretch after the owner has worked 90 minutes", "push a window at 09:30 on weekdays", "sit with the owner when they've been away 10 minutes late at night". Triggers include random, time of day, leaving and returning, long work stretches, typing, music, switching to an app, battery, CPU, tasks finishing or failing, being petted or fed, and states the brain names itself (`feel`). Rules add to the built-in reactions; you can try, switch off or delete each one in settings
- **Desktop games**: stand on a window and sit on its edge, climb the screen edges, hang from the top of the screen, hide behind the topmost window and peek out from any side, push windows, duck behind the taskbar, chase the cursor, type along, dance to music, hide during full screen. Each can be switched on or off and previewed
- **Auto reports** — Under Desktop pet → Brain, choose Off or an interval of 1, 2, 5, 15, 30 or 60 minutes. The default is 15 minutes. Only new activity triggers reports. Urgent events may arrive sooner. Delivery pauses during a turn, while waiting for confirmation and for two minutes after a main conversation turn lasting at least two minutes. Off discards pending observations and screenshots. You can still chat, teach moves and request games.
- **Mini games** — Describe a game under Desktop pet → Mini games. On gateways with background delegation the pet can chat while a subagent builds the game using the delegation settings of the lite-pet profile. Open Details and controls to see live output, add instructions or stop the worker. Lite checks the original job after reconnecting. Resetting the conversation or stopping the gateway may interrupt development. Play the game once it syncs to this device.
- **Outfits**: ask for new clothes and the client draws a whole new look from her current body; the moves she knows are redrawn for it in one batch
- **A backend fix for drawing**: "Generate a pet" and outfits are drawn by the gateway directly. When the gateway has more than one profile (the brain's `lite-pet` counts), official Hermes (up to v1.0.0) can't read the image backend's key and drawing fails (upstream [#130450](https://github.com/NousResearch/hermes-agent/issues/130450); the fix, [PR #130466](https://github.com/NousResearch/hermes-agent/pull/130466), is not merged yet). Lite notices, asks whether to fix it, and on a yes opens a conversation where Hermes checks and patches its own install from a brief. The brain drawing her own moves is not affected
- **Her companion.** Xiaoke decides what animal she'd like to raise and may show you two portraits to choose from. She feeds it, plays with it and rests beside it. Its growth pauses while Lite is closed. When it goes back to its den, activities that need both animals pause too. Adoption, growing up and learning a companion trick that needs new art each use one of Xiaoke’s evolutions. The adult set includes its existing tricks. Replaying them is free.
- **Several computers.** Each computer remembers its own pet's needs, affection and gateway conversation. Moves, outfits and habits sync through the gateway. Each device's pet raises her own companion.
- **Company**: pomodoro timer, reminders, and a diary she writes every night

## Mobile

<table>
  <tr>
    <td align="center"><img src="docs/screenshots/mobile-home.png" width="200" alt="New chat"><br><sub>New chat</sub></td>
    <td align="center"><img src="docs/screenshots/mobile-chat.png" width="200" alt="Chat"><br><sub>Chat</sub></td>
    <td align="center"><img src="docs/screenshots/mobile-sidebar.png" width="200" alt="Sidebar"><br><sub>Sidebar</sub></td>
    <td align="center"><img src="docs/screenshots/mobile-menu.png" width="200" alt="Attachment menu"><br><sub>Attachment menu</sub></td>
    <td align="center"><img src="docs/screenshots/mobile-voice.png" width="200" alt="Voice conversation"><br><sub>Voice</sub></td>
  </tr>
</table>

- **Conversations**: tabs, conversation list, search and profile switching
- **Chat**: streamed replies, attachments and images, model and reasoning level, clarifications and approvals
- **Voice**: dictation and voice conversation, with GPT-Live by default
- **Also**: scheduled tasks, workspace files, automatic reconnection, and Simplified Chinese and English

## Building

### Desktop

Requires Rust 1.100, pinned by `rust-toolchain.toml`.

The Windows client embeds the desktop engine and Bash utilities. Build the self-contained `lite-control.exe` package with `scripts/pack-work-screen.ps1` and the shell package with `python scripts/pack-device-runtime.py --git-root <git-for-windows-installation>`.

To try UI changes on Windows, run `cargo build-ui-windows` from this directory. It uses the incremental cache and Rust’s bundled linker to build `target/debug/hermes-desktop-lite.exe`. Use `cargo build --locked` for variable inspection in a debugger.

To try a release build locally, use the `release` profile. It skips LTO, so it builds faster.

```sh
cargo build --release
```

The binary is written to `target/release/hermes-desktop-lite`.

Shipped builds use the `dist` profile, as CI does: full LTO, one codegen unit and no symbol table, for a smaller binary at the cost of a much slower build.

```sh
cargo build --profile dist
```

The binary is written to `target/dist/hermes-desktop-lite`. On Linux, install the GPUI system dependencies first; see [`.github/workflows/desktop.yml`](.github/workflows/desktop.yml).

### Mobile

Requires Flutter 3.50.1 and rustup. The build compiles the shared Rust session protocol for the target architecture.

```sh
cd mobile
flutter pub get
flutter build apk --release --split-per-abi --target-platform android-arm64
```

See [`mobile/README.md`](mobile/README.md) for iOS, signing and emulator builds. On Windows, build Android from a project path that contains only ASCII characters.

## Technology

| Component | Technology |
| --- | --- |
| Desktop | Rust, [GPUI](https://www.gpui.rs/) |
| Mobile | Dart, Flutter |
| Shared session protocol | Rust ([`crates/hermes-client-core`](crates/hermes-client-core)) |

## Design and licensing

The desktop interface draws inspiration from the official Hermes Desktop client. The source code is [MIT-licensed](LICENSE); bundled assets are distributed under their respective licenses, see the [third-party notices](THIRD_PARTY_NOTICES.md). [Upstream project](https://github.com/NousResearch/hermes-agent/tree/f7e2898aaefc8f967dbf7345e3999a65672fe60e/apps/desktop)
