# Microsoft Store listing

The text for Sniddl's Store page, ready to paste into Partner Center
(**Store listings → English**). Character limits are Microsoft's.

## Product name

Sniddl

## Short description (up to 1,000 characters; shown at the top of the page)

Read stream chat on your PC. Sniddl shows Twitch, YouTube, Kick and TikTok LIVE chat in tabs, or all together in one feed, and puts it over your game when you only have one screen. No account and no keys: it reads public chat the same way the websites do.

## Description (up to 10,000 characters)

Sniddl is a small Windows app for reading stream chat.

Chat is shown exactly as people type it, with no filtering, so it can include swearing or mature topics depending on the channel.

Add a channel by typing its Twitch name or pasting a YouTube, Kick or TikTok link. Each channel gets its own tab with a count of new messages, and the tab goes red when someone mentions you. While a channel is live, its tab shows a red dot and how many people are watching.

Turn on All in one tab and every open chat goes into a single feed. Each line starts with the Twitch, YouTube, Kick or TikTok logo, so you always know where it came from.

Game overlay
Playing on one screen? Press Ctrl+Shift+O and chat becomes a small see-through window on top of your game. Move it, resize it, and choose how see-through it is. Press Ctrl+Shift+O again to lock it, and your clicks go straight through to the game. Your game needs to run in Borderless or Windowed fullscreen.

Made for reading
• Scroll up to pause chat while you read back, then one click takes you back to the newest messages.
• Click a name to see what that person said recently, highlight them, or hide them.
• Highlight words you care about, and hide bots.
• Emotes from Twitch, 7TV, BTTV and FFZ, plus YouTube and Kick's own.
• Dark or light theme and any text size.
• Pin the window on top, next to your game or stream.

Sounds that know when to stop
Play a sound for every message, only for highlights, or only when you're mentioned. When chat gets busy the sounds thin out and get quieter on their own, so a raid doesn't turn into a wall of noise. Add your own sound from an mp3, wav, ogg or flac file, and right-click a tab to mute one channel.

Light on your PC
Sniddl is written in Rust. It's a few megabytes, uses little memory, and only redraws when a new message comes in. TikTok LIVE chat is read through Microsoft Edge WebView2, which is part of Windows, and only while that person is live.

Read-only for now
You can read chat, but not send messages yet.

Sniddl isn't made by or connected with Twitch, YouTube, Kick or TikTok.

## What's new in this version (up to 1,500 characters)

First version on the Microsoft Store.
• TikTok LIVE chat, alongside Twitch, YouTube and Kick.
• Rewritten in Rust: one small app that uses far less memory.
• Updates now come through the Microsoft Store.

## Product features (up to 20, 200 characters each)

1. Twitch, YouTube, Kick and TikTok LIVE chat in one app
2. All in one tab: every chat in a single feed, each line marked with its platform
3. Game overlay: see-through chat on top of your game, with click-through lock (Ctrl+Shift+O)
4. Live status and viewer counts on each tab
5. Scroll up to pause chat, one click to jump back to live
6. Click a name to see their recent messages, highlight them or hide them
7. Highlight words and hide bots
8. Emotes from Twitch, 7TV, BTTV and FFZ
9. Sound alerts that thin out and get quieter in busy chats
10. Your own alert sounds (mp3, wav, ogg, flac and more)
11. Dark and light themes, any text size, pin on top
12. No account or API keys needed

## Search terms (up to 7, 30 characters each)

1. twitch chat
2. stream chat
3. chat overlay
4. youtube live chat
5. kick chat
6. tiktok live chat
7. streamer tools

## Category

**Social** (subcategory: none). **Entertainment** also fits; pick one.

## Screenshots (required: at least 1, desktop, 1366×768 or larger, PNG)

Not made yet. Show made-up channels and chatters, or your own channel, not other streamers' chats:
the Store page is public, and real viewers' names and messages shouldn't be on it.

1. The main window with All chats on, showing all four platform logos.
2. One channel's tab, with highlights and a mention.
3. The game overlay on top of a game you have the rights to show (or a plain wallpaper).
4. Settings, showing sounds and the overlay options.

Caption ideas: "Every chat in one feed", "Chat on top of your game", "Highlights and mentions",
"Sounds that thin out when chat gets busy".

## Store logos (optional)

Partner Center can use the package's own logo. A 1:1 box art image (1080×1080 or 2160×2160)
helps the listing look sharp; `assets/logo.png` is only 256×256, so this needs a bigger logo file.

## Other fields

- **Website:** https://sniddl.com
- **Support contact:** a support email address or https://github.com/Eckleon/sniddl/issues
- **Privacy policy URL:** Microsoft asks for one from apps that connect to the internet. Sniddl collects
  nothing: settings stay on the PC, and it only fetches public chat, emotes and stream status from the
  platforms. A short page at https://sniddl.com/privacy saying so is enough.
- **Copyright and trademark info:** © 2026 Sniddl
- **Additional license terms:** leave empty (the Store's standard license applies).

## Age ratings (questionnaire in Partner Center)

Answer **yes** to "users can interact or share content": Sniddl shows other people's live chat
unfiltered. Expect a teen rating (IARC 12+ / ESRB Teen or similar).

## Pricing and availability

Free, all markets. Leave "Microsoft Store" visibility on so people can find it by searching.

## Package

Upload `dist\Sniddl-<version>-win64.msix`, built with `.\tools\build-msix.ps1`. Its identity
(`WizardZeb.Sniddl`, publisher WizardZeb) is already set to the product's, Store ID `9P8KF3JNG782`.
Once it's live, the Store page is https://apps.microsoft.com/detail/9P8KF3JNG782

Partner Center will ask about the **runFullTrust** capability: say Sniddl is a desktop app
(Rust and Win32) packaged as MSIX, and needs full trust to run as one.
