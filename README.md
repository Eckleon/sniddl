<p align="center"><img src="assets/logo.png" width="120" alt="Sniddl logo"></p>

# Sniddl

A friendly stream chat app for Windows: Twitch, YouTube, Kick and TikTok LIVE. Watch any channel's chat, with tabs, emotes and easy-to-use settings.

Website: [sniddl.com](https://sniddl.com)

**[Download the latest version](https://github.com/Eckleon/sniddl/releases/latest)**: get `Sniddl-x.y.z-win64.exe` and run it. It's one file with nothing to install, and it updates itself. Coming from the older 0.1.0 installer? Download it once; your settings come along.

> Windows may say "Windows protected your PC" the first time, because Sniddl isn't code-signed. Click **More info**, then **Run anyway**.

## Features

- **Tabs for every channel**, with unread counts and a red count when someone mentions you. In the Windows app each tab also shows whether the channel is live and how many are watching
- **Twitch, YouTube, Kick and TikTok LIVE** (Windows app): add a channel from any of them, or paste its link, and turn on **All in one tab** to read every open chat in one place, each line marked with where it came from. YouTube and Kick are read through their websites, no keys needed
- **TikTok LIVE** chat is read from TikTok's own live page, opened out of sight with Microsoft WebView2 (built into Windows 10 and 11). That page only runs while the person is live, and uses about 270 MB of memory while it does; Sniddl checks back every couple of minutes while they're offline and costs nothing extra then. Viewer levels and top-gifter badges show next to names
- **Scroll up to pause** the chat while you read; one click jumps back to live
- **Emotes** from Twitch, 7TV, BTTV and FFZ (hover for a bigger view)
- **Click any name** to see that person's recent messages, highlight them or hide them
- **Highlight words**, hide bots, dark/light theme, adjustable text size
- **Sound alerts** for every message, highlights or mentions. In busy chats sounds thin out and get quieter on their own (or pick Fewer / Much fewer), and you can right-click a tab to mute one channel. In the Windows app you can add your own sounds too (mp3, mp4, m4a, wav, ogg or flac)
- **Pin on top** to keep chat over a game or stream
- **Chaos Keys** (add-on, Windows app, off until you turn it on with the 🎲 button): Bits, tips, subs, gifted subs, raids, follows and channel point rewards press a key in your game, like "500 bits makes you drop your weapon". Start with a **ready-made setup** (Valorant, Minecraft, Rust, Fortnite, Counter-Strike 2, Apex Legends, GTA V) or paste a code another streamer shared (find some at [sniddl.com/codes](https://sniddl.com/codes)), or add your own games, each with its own rules: you pick the key or mouse button (left click, right click…) or several, together (C + Left click) or one after another (E, then Left click), the smallest amount, how long it's held and a cooldown (donations that arrive during it wait their turn). Pick a game's window and its rules take over by themselves while it's in front; its keys are pressed only there and let go the moment you leave it. **F8** (or a key you pick) pauses everything from inside the game. A **stream alert** can show viewers who did it and what happened: add its link in OBS as a Browser source. A **stream menu**, added the same way, lists what viewers can set off and what it costs, and follows your rules by itself, as a list or in vertical 9:16. Both run on your PC only. **Connect Twitch** to use new followers and channel point rewards: you approve it on twitch.tv, Sniddl can only read those two things, and the sign-in stays on your PC, encrypted. Tips count when StreamElements or Streamlabs announces them in chat, and other currencies are converted roughly. Keys are pressed the ordinary Windows way: games with anti-cheat may ignore them, and some forbid tools like this, so check your game's rules first. **Valorant:** automatic mouse clicks are against Riot's TOS and can get you banned.
- **Updates itself.** The installed app tells you when a new version is out and updates with one click.

Sniddl is read-only for now: you can watch chat but not send messages yet.

## About

Sniddl is written in Rust (egui) so it stays light while you game: one small exe, little memory, and it only redraws when chat changes. The first time it runs it carries over your settings from the old Electron version, if that was used on this PC. The Electron version lives on the [`electron`](https://github.com/Eckleon/sniddl/tree/electron) branch.

It also has a **game overlay** for people with one screen: click 🎮 (or press **Ctrl+Shift+O** anywhere) and chat becomes a small, see-through window on top of your game. Hover it to switch channels, change the background, move it (drag the logo) or resize it (bottom-right corner). Click 🔒 or press Ctrl+Shift+O to lock it so your clicks go through to the game; press Ctrl+Shift+O again to unlock. Games need to run in Borderless or Windowed fullscreen: in exclusive Fullscreen, Windows doesn't show other windows on top.

## Development

Needs Rust (`rustup`). To run it:

```powershell
cargo run
```

To build the release exe:

```powershell
.\tools\build.ps1
```

This writes `dist\Sniddl-<version>-win64.exe` with the icon and version details added (by `tools/stamp`). The version comes from `Cargo.toml`.

## Releasing an update

1. Bump `version` in `Cargo.toml` (e.g. `0.3.0` → `0.3.1`).
2. Build it with `.\tools\build.ps1`.
3. Publish it as the latest GitHub release (needs the GitHub CLI signed in, `gh auth login`):

   ```powershell
   gh release create v0.3.1 dist\Sniddl-0.3.1-win64.exe --title "Sniddl 0.3.1" --latest
   ```

Running copies find the new release within a few hours, or right away via **Settings → Check for updates**. They look for a file named `Sniddl-<version>-win64.exe` on the latest release.

## Microsoft Store

`store/` holds the Store package's manifest and images, and `store/listing.md` has the text for the Store page. To build the package (needs the Windows SDK as well):

```powershell
.\tools\build-msix.ps1
```

This writes `dist\Sniddl-<version>-win64.msix` to upload in Partner Center, where the product is Sniddl (Store ID `9P8KF3JNG782`); the Store signs it. The package identity in `tools\build-msix.ps1` comes from that product's **Product identity** page. Copies installed from the Store get their updates from the Store, so Sniddl's own updater stays off in them.

### Installing a test package

`.\tools\build-msix.ps1 -Sign` also signs the package with a test certificate and saves it as `dist\Sniddl-test.cer`. Windows installs the package only once that certificate is trusted, which takes an admin PowerShell:

```powershell
Import-Certificate -FilePath dist\Sniddl-test.cer -CertStoreLocation Cert:\LocalMachine\TrustedPeople
```

Then double-click the `.msix`. When you're done, uninstall Sniddl from Settings → Apps, and remove the certificate from `Cert:\LocalMachine\TrustedPeople`.

## Website

The website is the `site/` folder: one plain `index.html` with its images, no build step. It's served at [sniddl.com](https://sniddl.com) from Cloudflare Pages: the project `sniddl`, in the Cloudflare account `c294bf702f59376ebe37bf520e9432b5`. To put changes live (needs Node and a Cloudflare login with access to that account, `npx wrangler login`):

```powershell
$env:CLOUDFLARE_ACCOUNT_ID = "c294bf702f59376ebe37bf520e9432b5"
npx wrangler pages deploy site --project-name sniddl --branch main
```

Setting the account ID tells Wrangler which account to use when your login can reach more than one.

When you release a new version, update the version number, size and changes list in `site/index.html` too.