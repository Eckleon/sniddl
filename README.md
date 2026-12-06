<p align="center"><img src="build/icon.png" width="120" alt="Sniddl logo"></p>

# Sniddl

A friendly Twitch chat app for Windows. Watch any channel's chat, with tabs, emotes and easy-to-use settings.

**[Download the latest version](https://github.com/Eckleon/sniddl/releases/latest)**: get `Sniddl-Setup-x.y.z.exe` to install, or `Sniddl-Portable-x.y.z.exe` to run without installing.

> Windows may say "Windows protected your PC" the first time, because Sniddl isn't code-signed. Click **More info**, then **Run anyway**.

## Features

- **Tabs for every channel**, with unread counts and a red count when someone mentions you. In the Windows app each tab also shows whether the channel is live and how many are watching
- **Twitch, YouTube and Kick** (Windows app): add a channel from any of them, or paste its link, and turn on **All in one tab** to read every open chat in one place, each line marked with where it came from. YouTube and Kick are read through their websites, no keys needed
- **Scroll up to pause** the chat while you read; one click jumps back to live
- **Emotes** from Twitch, 7TV, BTTV and FFZ (hover for a bigger view)
- **Click any name** to see that person's recent messages, highlight them or hide them
- **Highlight words**, hide bots, dark/light theme, adjustable text size
- **Sound alerts** for every message, highlights or mentions. In busy chats sounds thin out and get quieter on their own (or pick Fewer / Much fewer), and you can right-click a tab to mute one channel. In the Windows app you can add your own sounds too (mp3, mp4, m4a, wav, ogg or flac)
- **Pin on top** to keep chat over a game or stream
- **Updates itself.** The installed app tells you when a new version is out and updates with one click.

Sniddl is read-only for now: you can watch chat but not send messages yet.

## Native version (Rust)

`native/` is Sniddl rewritten in Rust (egui) so it stays light while you game: one small exe, a fraction of the memory of the Electron app, and it only redraws when chat changes. It keeps the same features and carries over your settings from the Electron version the first time it runs.

It also has a **game overlay** for people with one screen: click 🎮 (or press **Ctrl+Shift+O** anywhere) and chat becomes a small, see-through window on top of your game. Hover it to switch channels, change the background, move it (drag the logo) or resize it (bottom-right corner). Click 🔒 or press Ctrl+Shift+O to lock it so your clicks go through to the game; press Ctrl+Shift+O again to unlock. Games need to run in Borderless or Windowed fullscreen: in exclusive Fullscreen, Windows doesn't show other windows on top.

```powershell
.\tools\build-native.ps1
```

This writes `dist-native\Sniddl-<version>-win64.exe`. It needs Rust (`rustup`, GNU toolchain) and Node (to add the icon). The version comes from `native/Cargo.toml`.

## Development (Electron version)

```powershell
npm install
npm start
```

## Releasing an update

1. Bump `"version"` in `package.json` (e.g. `0.1.0` → `0.1.1`).
2. Run:

   ```powershell
   .\tools\release.ps1 -Publish
   ```

   This builds the installer and portable exe and publishes them as a GitHub release. It needs the GitHub CLI signed in (`gh auth login`).

Installed copies of Sniddl find the new release within a few hours, or right away via **Settings → Check for updates**.
