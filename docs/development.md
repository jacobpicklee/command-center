# Development

## Set up

1. Windows 11.
2. The Visual Studio C++ build tools with a Windows SDK. The SDK's resource compiler puts the icon into the exe.
3. [Rust](https://rustup.rs), stable, MSVC toolchain. The workspace uses edition 2024.
4. Two fonts: [Zen Maru Gothic](https://fonts.google.com/specimen/Zen+Maru+Gothic), Medium and Bold, for text, and
   "JetBrainsMono NFP" from the JetBrainsMono [Nerd Font](https://www.nerdfonts.com) for icons.

Nothing else is needed. All commands below run from the root of the repository. If `cargo` is not found, add
`%USERPROFILE%\.cargo\bin` to `PATH`.

## Build

```powershell
cargo build -p command-center             # debug, fast to build
cargo build --release -p command-center   # what gets installed: small and optimized, slower to build
```

The result is `target\debug\command-center.exe` or `target\release\command-center.exe`. It is one file without any
others beside it.

The first build of a single crate (`-p`) takes about half a minute even after the whole workspace was built, because
the `windows` crate is compiled again with fewer features. `cargo test --workspace` warns about an "output filename
collision", because several examples are called `live` or `shots`. Both are fine: `cargo run -p` always runs the right
one.

Checks that have to pass before a commit:

```powershell
cargo clippy --workspace --all-targets
cargo test --workspace
cargo fmt --all -- --check
```

## Run

**One module at a time.** Most work needs neither the whole program nor its effect on the desktop:

```powershell
cargo run -p cc-dock --example shots         # draws every state into target\shots, opens no window
cargo run -p cc-dock --example live -- 20    # only this module for 20 seconds, with a config of its own
```

The top of each `live.rs` says what its arguments do. Close the program before a live run. [Testing](testing.md) lists
them all.

**The whole program.** Only one copy runs at a time, and a second one ends without a message. Close the installed copy
first:

```powershell
& "$env:LOCALAPPDATA\Programs\command-center\command-center.exe" --quit
cargo run -p command-center
```

A development copy uses the real config. With **Start with Windows** on, it also points the login entry at itself,
until the installed copy starts the next time.

| Argument | What it does |
|---|---|
| none | Runs the program |
| `--quit` | Ends the running copy the normal way |
| `--restore` | Puts the Windows taskbar back, whatever state things are in |
| `--open ...` | Used by the program itself to open apps, files and folders |
| `--shell` | Used by the program itself to read the app list and icons |
| `--guard ...` | Used by the program itself to start its guard process |

## Install

```powershell
tools\install.ps1
```

It makes a release build, ends the running copy, copies the exe to `%LOCALAPPDATA%\Programs\command-center` and starts
it.

## Files at run time

`%APPDATA%\command-center\config.toml` holds the settings. The program writes the file itself, so edit it only while
the program is closed. Missing values get their defaults. A file that cannot be read is kept as `config.broken.toml`,
and the defaults are used.

| Key | Meaning |
|---|---|
| `start_with_windows` | Start at login |
| `hidden_tray_icons` | Exe names in lower case, without `.exe` |
| `dock_pins`, `start_pins` | App ids. `cargo run -p cc-apps --example apps` lists them |
| `[hotkeys]` `overlay`, `launcher` | Like `"Ctrl+Tab"` |
| `[modules]` `bars`, `launcher`, `start`, `center`, `music`, `games`, `discord`, `screenshots`, `clipboard`, `switcher`, `widgets`, `remote` | Which modules are on |
| `[widgets]` `off` | Widgets that are turned off: `music`, `pc`, `emerald`, `discord-messages`, `discord-friends`, `discord-servers`, or a game such as `clash` or `wow` |
| `[[widgets.places]]` `id`, `x`, `y` | Top left corner of a widget on the desktop, in physical pixels |
| `[music]` `soloist` | Full path of `soloist.exe`, or its name if it is on `PATH` |
| `[music]` `client_id` | Of the user's own app at Spotify, for playlists. No secret |
| `[[games.accounts]]` `game`, `name`, `slot` | Accounts. `slot` is the character to start with, counted from 0 |

In `%LOCALAPPDATA%\command-center`:

| File | Meaning |
|---|---|
| `log.txt` | Messages from `log!`. At 1 MB it becomes `log.old.txt` |
| `usage.txt` | How often each app was opened, for ranking |
| `taskbar.state` | The taskbar's original state. Exists only while it is hidden |
| `guard.restart` | When the guard last restarted the program |
| `monitors.txt` | What each monitor says it can do, as asking takes seconds |
| `soloist-volume.txt` | The volume to start Soloist with |
| `games\wow-addons.json` | Addons of World of Warcraft: numbers of mod and file, folders, channel. Without it, the list comes from WowUp again |
| `emerald\` | The Emerald widget: `emerald.sav` as the game saved it, `emerald.state` where it was stopped, `played.txt` the seconds played on this PC |
| `games\<game>.json` | SHA-1, size and time of each file of a game, so that a check reads only what changed |

Accounts are in Windows Credential Manager under `command-center:`. Soloist keeps its login in
`%LOCALAPPDATA%\soloist`.

## Debugging

- The program has no console. Use `cc_core::log!("...")`, or `cc_base::log!` in a service, and read `log.txt`. Each
  line has the time in Unix seconds and the module path. Examples do have a console, so `println!` works there.
- A module that fails is listed in the overlay with the reason, which is also in the log. Switching it on again loads
  it again.
- The guard ends a program that does not answer for 20 seconds. That includes one stopped in a debugger, so debug a
  `live` example instead. Only the dock's starts a guard.
- If the taskbar is missing after an experiment, run `command-center --restore`.

## Conventions

- `windows` features are listed per crate. Add only those you call.
- Dependencies shared by several crates, and all our own crates, are in the root `Cargo.toml` under
  `[workspace.dependencies]`.
- `assets/icon.svg` is the source of `assets/icon.ico`. Change both together.
- The [rules in AGENTS.md](../AGENTS.md#rules) apply to everybody.

## Discord's library

The friends widget needs `discord_partner_sdk.dll` (x64, release) from Discord's Social SDK. Download the SDK for C++ from
the [Developer Portal](https://discord.com/developers/applications), under **Social SDK** of the app, and put the file
into `vendor\discord`. Git ignores that folder. `tools\install.ps1` copies the library next to the installed exe. Without
it everything else works, and the widget says what is missing.

## The Emerald widget's files

The widget needs three files in `vendor\emerald`, which Git ignores as well. `tools\install.ps1` copies them next to the
installed exe. Without them there is no such widget.

| File | What |
|---|---|
| `emerald.dll` | gpSP behind the few functions that `cc-emerald/src/engine.rs` lists |
| `emerald.gba` | The changed game. Made from your own copy, never to be published |
| `emerald.sav` | The game to begin with. It has to be past the opening, as the autopilot starts after it |

To begin again, close the program and delete `%LOCALAPPDATA%\command-center\emerald`. A save of your own goes there as
`emerald.sav`, 128 KB large.
