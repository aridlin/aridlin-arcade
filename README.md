# Aridlin Arcade

A native Linux launcher for your Steam library. Pick a game, check what it needs and play. There’s no storefront, news feed or embedded browser.

Arcade uses Rust and egui with the typography, halftone artwork and green palette from [Aridlin Recovery](https://github.com/aridlin/aridlin-recovery).

![Installed games with Celeste selected and a grid of Hero Fade cards](docs/library.png)

## Install

For in-app Steam chat, install Node.js 22+ and npm before running the installer. The installer uses npm to install pinned chat dependencies. The game library also works on its own.

Download the Linux x86-64 archive and SHA256SUMS from [Releases](https://github.com/aridlin/aridlin-arcade/releases/latest). In the download directory, run

```sh
sha256sum -c SHA256SUMS
tar -xzf aridlin-arcade-linux-x86_64.tar.gz
cd aridlin-arcade-linux-x86_64
./install.sh
```

Open **Aridlin Arcade** from your application menu. You can also run `./aridlin-arcade` from the extracted folder. The app supports Wayland and X11 and uses OpenGL. Run Steam and sign in once so its local library is available.

## Find a game

- **Installed** shows games from all detected Steam libraries. Click a cover to preview it, double-click to play or right-click to manage it. Use **Ctrl+F** to search and **F5** to rescan.
- **Favourites** starts with your cached Steam favourites. Use the star beside Play to personalise the list locally.
- **Recently played** lists the 20 most recent games in play order.
- **Play today** mixes up to eight installed favourites, recent games and other picks each day. Skip replaces one pick until tomorrow. **Manage → Never suggest** keeps the game in your library without recommending it.
- **History** shows other games found in the local play history or collections. Steam checks access when you request installation. This offline list may omit games you own.
- **Hide** removes a title from every regular shelf. Restore it from **Hidden** whenever you want. Storage and Proton still show hidden installations.

![Play today with Terraria selected and eight daily suggestions](docs/play-today.png)

The library screenshots were captured on a virtual X11 display with sample profile data and locally generated Hero Fade cards. A fresh installation uses the artwork already available on your machine.

## Manage and play

**Storage** groups installations by Steam library, shows available space and ranks games by manifest size. Workshop files, shader caches and prefixes may contribute to other disk usage. Select a game to open its folder, request verification, move it in Steam Storage or request removal. Arcade asks before forwarding an uninstall request.

**Proton** lists installed builds, detected prefixes, overrides and previously used runtimes. Choose a game, open **Properties** and select **Compatibility** in Steam to change Proton.

The overlay button opens Steam’s in-game settings. Steam handles game execution, downloads, file operations and its [in-game overlay](https://partner.steamgames.com/doc/features/overlay).

## Chat in Arcade

![Friends sorted by game and availability alongside a direct conversation with sample messages](docs/friends.png)

Open **Friends → Connect** and scan the code using Steam Guard for the active library account. Approve only the Aridlin Arcade sign-in you just started. Connecting sets this chat session online. **Disconnect** or quit Arcade to end it. Each new session requires approval.

The native Rust panel shows friends in-game first, followed by other online friends, away friends and offline friends. Search by name, select a friend to load up to 80 recent messages, and press Enter or click Send. Before connecting, cached contacts have no live status.

A local Node.js process connects to Steam with [steam-session](https://github.com/DoctorMcKay/node-steam-session) and [steam-user](https://github.com/DoctorMcKay/node-steam-user). Arcade does not ask for your password, import your desktop login or save chat credentials or message history to disk. The screenshot uses a sample conversation and fictional contacts.

## Local data and artwork

Arcade reads Steam manifests, configuration and cached artwork. It never writes to the Steam library or changes your Steam collections directly. It stores preferences per profile in `$XDG_CONFIG_HOME/aridlin-arcade` (normally `~/.config/aridlin-arcade`). Use `ARCADE_STEAM_ROOT` to select another Steam installation. Use `ARCADE_CUSTOM_ART=1` to prefer custom Steam grid artwork over standard covers.

Optional Hero Fade cards take priority. Place portrait files named `<appid>p.jpg` and horizontal cards named `<appid>.jpg` in `$XDG_DATA_HOME/aridlin-arcade/hero-fade-v2` (normally under `~/.local/share`). Arcade keeps these files between launches. The RAM texture cache is separate.

For an optional **trusted local** card generator, put its absolute JavaScript path in the single-line file `~/.config/aridlin-arcade/renderer`. Arcade runs that script with Node when cards are missing, passing JSON on standard input. Run `aridlin-arcade --card-list` to see the format for your library. The renderer receives the local Steam path, account number and game list. Keep that output private. The standalone generator and game assets are not bundled.

## Build from source

Use a current stable Rust toolchain, a C linker, pkg-config and Linux graphics development libraries.

```sh
(cd chat && npm ci --ignore-scripts && node --test bridge.test.js)
cargo test --locked
cargo build --release --locked
./target/release/aridlin-arcade --scan
./target/release/aridlin-arcade
```

For local chat development, run the debug build from the repository root with `cargo run --locked`. The release binary uses the chat helper installed by `install.sh`.

The scanner supports text KeyValues, version 41 appinfo and version 42 shards. The installed library remains usable when the optional binary catalog is missing. Steam protocol actions depend on the installed client.

Archivo Black and IBM Plex Mono are distributed under their [respective](art/archivoblack-OFL.txt) [font licences](art/ibmplexmono-OFL.txt). Steam and Proton are trademarks of Valve. This independent project is unaffiliated with Valve. Game artwork belongs to its respective owners.
