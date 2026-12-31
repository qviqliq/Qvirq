# Qvirq

A Windows browser written in Rust. Pages are rendered by the Microsoft Edge WebView2 engine. The interface is in Russian.

## Features

- import of passwords, bookmarks, history and tabs;
- ad and tracker blocking;
- VPN through Cloudflare WARP (WARP is installed separately);
- themes, wallpapers (including video), and a start page with shortcuts, search and most visited sites;
- start page options: tile titles, larger tiles, suggestions and an optional news feed (Google News);
- "liquid glass" theme with adjustable frost, tint, refraction and saturation;
- page screenshots: visible part, selected area or the whole page (Ctrl+Shift+S);
- updates from settings: the installer is downloaded from this repository's releases and verified with SHA-256;
- extensions from the Chrome Web Store (not all of them work);
- tab pinning and muting, sleeping of inactive tabs, tab search;
- split view: two tabs side by side (right-click a tab);
- picture-in-picture video on top of all windows;
- game mode: while a full-screen program is open, background tabs sleep and the browser gives up CPU priority;
- typing and tab sounds with volume control;
- error log without page addresses;
- Windows confirmation before passwords are shown, password-protected backup.

## Installation

Download `Qvirq-Setup.exe` from the [latest release](../../releases/latest) and run it. The file is not signed, so Windows may show a SmartScreen warning.

## Building from source

You need Rust (MSVC) and the Visual Studio build tools.

```powershell
powershell -ExecutionPolicy Bypass -File .\make-setup.ps1
```
