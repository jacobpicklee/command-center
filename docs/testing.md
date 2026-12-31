# Testing

| Level | Command | Desktop |
|---|---|---|
| Unit tests | `cargo test --workspace` | Untouched, safe at any time |
| Pictures | `cargo run -p <crate> --example shots` | Untouched, safe at any time |
| Live run of one crate | `cargo run -p <crate> --example <name>` | Windows open, some send keys or hide the taskbar |
| Crash tests of the whole program | `tools\live-test.ps1` | Flickers for some minutes |

## Unit tests

They sit beside the code, in a `tests` module or a `*_tests.rs` file. Keep decisions in pure functions (layout,
ranking, parsing, grouping) and test those. Some tests read what is installed on the PC, such as the app catalog, and
must pass on any machine.

Two sets need the real desktop and are ignored unless asked for:

```powershell
cargo test -p cc-wins --test live -- --ignored --nocapture
cargo test -p cc-dock --lib -- --ignored --exact live_tests::on_the_desktop --nocapture
```

## Pictures

```powershell
cargo run -p cc-topbar --example shots     # also cc-dock, cc-launcher, cc-start, cc-center, cc-music, cc-games, cc-chat,
                                           # cc-screenshots, cc-clipboard, cc-switcher, cc-widgets
cargo run -p cc-core --example gallery -- target\shots\gallery.png     # every drawing element once
cargo test -p command-center               # writes the overlay's pictures
```

The page for the phone has no pictures. This shows it with invented data in a browser, where its buttons do nothing:

```powershell
cargo run -p cc-remote --example page -- 60     # http://127.0.0.1:47811 for 60 seconds
```

The pictures are drawn by the same paint functions as the real thing, with invented data, into `target\shots`. Look at them
after every visible change: alignment, spacing, cut-off text, contrast, and whether each icon exists in the font. Add
a state to `shots.rs` when you add one to the UI. Worth having are normal, hover, empty, loading, very long text and
very many items.

## Live runs

Close the program first (`command-center --quit`). Two copies would fight over the Win key, the tray and the taskbar.

| Example | What it checks |
|---|---|
| `cc-topbar live` | Memory, load and unload, every item of the bar, the tray |
| `cc-dock live` | The dock with the taskbar hidden and the guard running |
| `cc-launcher live` | Opening, typing, closing, starting an app |
| `cc-start live` | The Win key and the Start panel, with real key presses |
| `cc-center live` | Both panels, test notifications, leaks |
| `cc-shell taskbar` | Hiding the taskbar and ending in every bad way |
| `cc-shell keys` | Claiming Win, Win+N and Win+A |
| `cc-tray tray`, `icon`, `app_bar` | Receiving icons, a program with test icons, reserving screen space |
| `cc-notify notify` | The notification list, do not disturb |
| `cc-sys sys`, `player` | Every system service, media buttons against a test player |
| `cc-sys monitors` | What each monitor offers and how fast it answers. Only reads. With `--cycles 40`, leaks |
| `cc-sys load` | How busy the PC is, how long asking takes, with every engine and without those never used, handles. Only reads |
| `cc-apps apps` | The app catalog, icons, matching, memory. With `--apart`, through a helper as in the program |
| `cc-wins wins` | The window list, read only |
| `cc-music live` | What is playing, the player, memory. With `test`, against a media session of its own |
| `cc-soloist soloist` | Commands to the real Soloist, one after the other. **It really plays** |
| `cc-games live` | The pages in a frame of their own. With accounts, against the real game |
| `cc-games wow` | What the World of Warcraft widget sees, without a window. With `forever` or `retail`, **it plays the real game** |
| `cc-screenshots live` | Picking an area 40 times with a pointer that moves by itself, memory. With `hand`, the shortcuts |
| `cc-clipboard live` | Finding, pasting and deleting entries of its own, memory. With `hand`, Win+V |
| `cc-switcher live` | Alt+Tab with real keys and the mouse, between windows of its own, memory. With `hand`, all windows. With `toggle`, unloading |
| `cc-widgets live` | Two invented widgets: clicks, dragging, a fullscreen window, off and on, memory. With `desktop`, Win+D. With `hand`, for trying |
| `cc-remote live` | The page for the phone with the real programs of this PC. Opens nothing. **Its buttons are real** |
| `cc-discord probe` | What Discord lets us see. **Discord asks for permission.** Only reads |
| `cc-discord reach` | Which further permissions Discord gives the app. **Discord asks up to three times.** Only reads |
| `cc-discord friends` | Friends through the helper, and what that costs. **Discord asks for permission.** Sends nothing |
| `cc-emerald play` | The game without a window: what happens, what it costs, going on after a stop. Saves into a folder of its own |
| `command-center emerald` | The Emerald widget with a save of its own: cost, pausing, off and on, leaks. With `hand`, for looking |
| `cc-net memory` | Memory during downloads, against a server of its own. Opens nothing |
| `cc-play addons` | Which addons are installed. Only reads. With `check` or `search`, asks CurseForge. With `update` or `remove`, **it changes the real ones** |
| `cc-play fetch` | Checking and updating a game against the real server. Opens nothing |

The comment at the top of each file explains the arguments. For example:

```powershell
cargo run -p cc-center --example live -- 30       # 30 seconds to try Win+N and Win+A by hand
cargo run -p cc-dock --example live -- 20         # the dock for 20 seconds, with the taskbar hidden
cargo run -p cc-apps --example apps -- note       # how apps rank for "note"
```

`fetch` needs an account that is signed in, and a release build. With a folder, it installs the game below that one and
leaves the installed copy alone:

```powershell
cargo run --release -p cc-play --example fetch -- <account> C:\Temp\game 10     # stops after 10 seconds
cargo run --release -p cc-play --example fetch -- <account> C:\Temp\game        # goes on from there
```

Rules for live runs and for writing new ones:

- Hold the desktop lock: create the folder `target\live-desktop.lock`, and remove it afterwards. Some examples do it
  themselves. Creating it fails if somebody else holds it.
- Stay under a minute, put everything back, and do so after a failure too.
- Act only on windows, notifications and media sessions of your own. Send no keys unless your own window has the
  keyboard.
- Use `App::with_config` with a temporary file and shortcuts nobody uses, never the real config.
- Never call anything in `cc_sys::session`. It really locks, sleeps or restarts the PC.
- Print counts, names and sizes, never what a notification or window says, what is playing, or anything about an
  account.

## Crash tests

They break the running program in ten ways and check each time that the desktop recovers. Run them after changes to
`cc-shell`, `cc-tray`, the module system or `main.rs`.

```powershell
& "$env:LOCALAPPDATA\Programs\command-center\command-center.exe" --quit
cargo build --release --features crash-test -p command-center
tools\live-test.ps1 -Exe target\release\command-center.exe
tools\live-test.ps1 -Exe target\release\command-center.exe -Cases kill,hang     # only some
```

| Case | What happens to the program | Expected |
|---|---|---|
| `quit` | Ends normally | Desktop as before |
| `panic` | A module panics | Only that module goes |
| `guard` | The guard is killed | A new guard |
| `kill`, `tree` | It is killed, or killed with its children | Starts again once, stays off the second time |
| `violation`, `stack`, `abort` | It crashes | The same |
| `hang` | The UI thread stops | The same, after 20 seconds |
| `auto-hide` | Explorer's auto-hide is switched off | On again within seconds, and the dock is at the edge |

Run `tools\install.ps1` afterwards. It builds without `crash-test` and starts the installed copy again.

By hand, also check after changes to windows or the taskbar: another display scale, plugging a monitor in and out,
sleep and resume, a fullscreen program, and restarting Explorer.

## Memory and leaks

The number that counts is private memory. The overlay shows it at the top, and so does:

```powershell
Get-Process command-center | Select-Object Id, @{ n = 'MB'; e = { [math]::Round($_.PrivateMemorySize64 / 1MB, 1) } }, HandleCount
```

The small process is the guard. Always measure a release build.

| State | Target | Too much |
|---|---|---|
| All modules off | 6 MB | 10 MB |
| Everything on, idle | 25 MB | 40 MB |
| Search open with results | 30 MB | 45 MB |
| Guard | 2 MB | 3 MB |
| Helper for Discord friends | 40 MB | 60 MB |
| Helper for the Emerald widget | 14 MB | 20 MB |
| Helper for the app list and icons, while it is there | 12 MB | 20 MB |

A build with `crash-test` can also wear the program out. It opens and closes panels 320 times in all (`open`), or
turns modules off and on 100 times in all (`toggle`). After about a minute it quits by itself:

```powershell
$env:CC_CRASH = 'open'; target\release\command-center.exe; $env:CC_CRASH = $null
Get-Content "$env:LOCALAPPDATA\command-center\soak.txt"
```

To see what a part costs, `idle` writes one line ten seconds after the start, and `panels` measures with each panel open
and closed again. `widgets` measures five times with the widgets and without them. All of them then quit.

Memory may rise at first but has to level off. Handles, GDI and USER objects must not grow.
