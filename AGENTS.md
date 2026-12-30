# command-center, for coding agents

A native Windows 11 program in Rust: an overlay plus the modules Bars, Launcher, Start, Center, Music, Games,
Discord, Screenshots, Clipboard, Switcher, Widgets and Remote. One exe, one UI thread, about 20 MB of memory. It hides the Windows
taskbar and takes over the Win key and Alt+Tab, so a mistake here is visible to the whole desktop.

Read before changing things:

- [docs/architecture.md](docs/architecture.md): how it fits together, and what Windows does that is not obvious
- [docs/creating-modules.md](docs/creating-modules.md): the module API, with a complete example
- [docs/testing.md](docs/testing.md): how to check a change
- [docs/development.md](docs/development.md): building, running, config and logs

## Commands

Run from the root of the repository. In Git Bash, cargo may need `export PATH="$HOME/.cargo/bin:$PATH"`.

```
cargo clippy --workspace --all-targets     # must give no warnings
cargo test --workspace                     # safe at any time, touches nothing on the desktop
cargo fmt --all -- --check
cargo run -p cc-dock --example shots       # pictures in target/shots, also for the other modules
tools/install.ps1                          # release build, replaces and starts the installed copy
```

Only one copy of the program runs at a time. `cargo run -p command-center` ends at once, without a word, while the
installed copy is running.

## Where things are

| Path | What |
|---|---|
| `crates/command-center` | The exe: `MODULES`, arguments, the overlay |
| `crates/cc-topbar`, `cc-dock`, `cc-launcher`, `cc-start`, `cc-center`, `cc-music`, `cc-games`, `cc-chat`, `cc-screenshots`, `cc-clipboard`, `cc-switcher`, `cc-widgets` | The modules' UI |
| `crates/cc-remote` | The page for the phone, in `page/`, and the small server behind it |
| `crates/cc-core` | Module system, windows, drawing, theme, config, menus, text field, shortcuts |
| `crates/cc-apps`, `cc-sys`, `cc-tray`, `cc-notify`, `cc-wins`, `cc-soloist`, `cc-spotify`, `cc-play`, `cc-discord`, `cc-emerald` | Services without UI |
| `crates/cc-net` | HTTPS |
| `crates/cc-shell` | Hiding the taskbar, the guard process, the Win key, Alt+Tab and the volume keys |
| `crates/cc-base` | `log!`, `Image`, `Callback`, paths, `no_panic`. No UI |
| `tools/` | Install script and crash tests |

UI crates use `cc-core` and services, never each other. Services use only `cc-base`, `cc-net` and
`windows`, and a few small libraries.

## Rules

**When anything fails, Windows must be normal again.** This comes before every feature.

- `Drop` undoes everything a type did to Windows: hooks, windows, registrations, threads. Also after a `start` that
  only half worked.
- No `unwrap`, `expect` or unchecked indexing on data from Windows. Return a `Result` or `Option` and `log!` it.
- Wrap the body of every `extern "system"` function in `cc_base::no_panic`.
- A module that cannot do its job returns an error from `load`, or calls `ctx.fail(why)`. Stock Windows takes over.

**Memory and CPU are features.** Idle is about 20 MB and no CPU time.

- No polling and no busy threads. Windows events drive everything; the only regular ticks are the clock's, once
  a minute, and the PC widget's, every two seconds while it can be seen.
- No cache without a limit. Close a panel by dropping its `Surface`, along with its bitmaps.
- Never create a D3D device or use a web view: either costs more than the whole program.
- Nothing on the UI thread may block for more than about 5 ms. Use `ctx.worker` for disk, icons and slow calls.

**Never inject code** into other processes, and no DLL hooks. Low-level keyboard hooks and out-of-context WinEvent
hooks are fine.

**Accounts are not ours to show.**

- Tokens, passwords and keys are never in the config, the log, an error, a `Debug` output, a test or a picture. Tokens
  live in Credential Manager.
- What a server sends is data from a stranger: check it before it becomes a path, an address or a header.
- Network calls block. Make them on a worker, and only because the user opened or clicked something.

**Style**

- Painting is a pure function `paint(&View, &Canvas)`. `View` holds plain data only.
- Colours, font and radii come from `cc_core::theme`. No animations, gradients or shadows.
- Small files, plain names. Comments say only what Windows makes non-obvious.
- A new setting needs a very good reason. A new dependency too.
- Docs and comments describe this program as it is now, not its history or other products.

## Careful with the desktop

Somebody is probably using this PC while you work.

- `cargo test` and the `shots` examples are always safe. The `live` examples and `tools/live-test.ps1` are not: they
  open windows, send keys or hide the taskbar. Run them only when the change needs it, and say so first.
- Hold the desktop lock during a live run: create the folder `target\live-desktop.lock` and remove it after. If it
  exists, somebody else is running one.
- Never call `cc_sys::session` functions from a test. They really lock, sleep and restart the PC.
- Act only on windows, notifications and media sessions that the test itself created. Never print or log
  what is on the clipboard.
- If the taskbar is gone: `command-center --restore`.

## Before you say it is done

1. clippy without warnings, all tests passing, formatting clean.
2. Visible change: run that crate's `shots` and look at the pictures.
3. `cc-shell`, `cc-tray` or the module system changed: run `tools/live-test.ps1`.
4. New service, window or cache: check memory as in [docs/testing.md](docs/testing.md#memory-and-leaks).
5. Update the docs if behaviour, commands or the module API changed. The example in
   [docs/creating-modules.md](docs/creating-modules.md) must keep compiling.
