# Architecture

## Overview

```
command-center                 the exe: module list, overlay, arguments
  ├─ cc-topbar  cc-dock  cc-launcher  cc-start  cc-center  cc-music  cc-games  cc-chat
  │  cc-screenshots  cc-clipboard  cc-switcher  cc-widgets  cc-remote  modules: UI
  │    └─ cc-core              module system, windows, drawing, config
  ├─ cc-shell                  taskbar, guard process, Win key, Alt+Tab
  └─ cc-apps  cc-sys  cc-tray  cc-notify  cc-wins  cc-soloist  cc-spotify  cc-play  cc-discord  cc-emerald  services: no UI
       ├─ cc-net               HTTPS
       └─ cc-base              small shared types, log
```

UI crates depend on `cc-core` and on the services they need, never on each other. Services and `cc-shell` depend only
on `cc-base`, `cc-net` and `windows`. That way each crate can be built, run and tested alone.

| Crate | What it offers |
|---|---|
| `cc-base` | `Image`, `Callback<T>`, `log!`, `no_panic`, `keep_mta`, wide strings, data and config folders |
| `cc-core` | `Module`, `Ctx`, `App`, `Surface`, `Canvas`, `Menu`, `Tip`, `TextField`, `Config`, `theme`, `shot` |
| `cc-shell` | `taskbar::HiddenTaskbar`, `guard::Guard`, `keys::claim`, `keys::claim_switching` |
| `cc-apps` | `Catalog` of installed apps, `icon`, `launch`, `open`, `fuzzy`, `Usage`, `serve` for its helper |
| `cc-sys` | `audio`, `media`, `network`, `bluetooth`, `disks`, `load`, `monitors`, `processes`, `session` (lock, sleep, restart and so on) |
| `cc-tray` | `Tray`: other programs' notification-area icons, and clicks on them |
| `cc-notify` | `Notifications`, `dnd` |
| `cc-wins` | `Tracker` of taskbar windows and the order they were used in, `activate`, `minimize`, `close`, `icon` |
| `cc-net` | `Client`: `get`, `post`, `put`, `delete`, `size` and `download` over HTTPS |
| `cc-soloist` | `Soloist`: plays Spotify on this PC |
| `cc-spotify` | `Account`: the user's playlists and liked songs, through Spotify's Web API. `SignIn` |
| `cc-play` | `Game` and everything games share: accounts, `check`, `update`, `start`. World of Warcraft, through Battle.net. And how long any game was in front |
| `cc-discord` | `Session`: friends, new messages and servers of the Discord that runs on this PC |
| `cc-emerald` | `Player`: a Pokemon Emerald that plays by itself, as pictures and a `Status` |

## Modules

`MODULES` in [`command-center/src/main.rs`](../crates/command-center/src/main.rs) lists them. A module has one or more
parts, each with a `load` function that returns a `Box<dyn Module>`. Dropping that box unloads it. Parts load in order
and unload in reverse, and each can fail without taking the others down.

Modules are compiled in. They do not know each other and talk only through `Ctx`:

- `ctx.act(Action::Notifications)` asks whichever module provides it. If none does, the program sends Windows' own
  shortcut instead (`stock_windows` in `main.rs`).
- `ctx.broadcast(System::Unread(Some(3)))` tells everybody. The bell on the top bar works like this, and so does what
  is playing.
- `ctx.show_page(Page { .. })` puts a page into the overlay. The overlay draws the frame and passes on what happens
  inside, without knowing whose page it is.

- `ctx.show_widget(Widget { .. })` offers a widget for the desktop. `cc-widgets` owns its window and its place, in the
  same way.

[Creating modules](creating-modules.md) explains the API.

## Threads

One UI thread owns every window and every module. Its loop takes one event at a time from a queue and hands it to the
module it belongs to. While a module runs, its requests (`act`, `broadcast`, `set_module`, `fail`, `quit`) only queue
up; they are carried out after it returns.

Services run their own threads or get called on Windows' threads. They report through a `Callback<T>`, which only
posts a message to the module that started them. A message to a module that was unloaded meanwhile is dropped.

Slow work belongs on a worker: `ctx.worker(|| Msg::Icon(..))` runs on a short-lived thread with COM ready, and the
result arrives as a message.

## Drawing

Windows are layered, with Direct2D and DirectWrite drawing in software into a memory bitmap. A GPU device alone would
take about 50 MB, the software path takes about 3 MB, and a full-width bar takes 0.15 ms to draw.

Nothing is drawn unless a module calls `surface.draw(..)`, and that paints everything again. Coordinates inside a
surface are logical pixels (`Rect`), so a paint function does not care about scaling. Places on the desktop are
physical pixels (`PxRect`).

`surface.draw_pixels(..)` is for the rare window that shows a ready picture. It hands out the window's own memory and
sends only the part that changed to the screen, so that the frozen screen can keep up with the pointer.

## Opening things

To open an app, file or folder, the shell loads its search parser, word lists and other programs' menu handlers into
the program that asks, and never unloads them. `cc-apps` therefore starts the same exe again with `--open` and the thing
to open. That copy takes everything with it when it ends, a moment later. Tests and examples have no such exe and
open things in their own process.

Reading the app list and icons is the same: the shell's app database, its picture decoders and other programs' icon
handlers come to about 9 MB in the program that asks. So `cc-apps` starts the exe with `--shell` for them, and that
helper answers over its standard input and output.

- It stays for 5 seconds after the last question, so the bursts of icons for one panel find the same one. A batch
  arrives about 50 ms later than it would from our own process.
- If it gives no answer for 30 seconds, it is ended. An icon it failed over is missing, and is not read in our
  process instead: whatever ended the helper would be in the program next. The app list is asked for a second time.
- If it does not start at all, both are read in our own process, as in tests and examples.
- Watching for new apps stays in the program, as it has to be there all the time. That is about 1 MB.

## Music

Spotify plays through Soloist, a program of Spotify's own without a window. `cc-soloist` starts it, or joins one that
already runs, and talks to it over a web socket on this PC. One thread waits for news and one sends, so nothing is
polled.

- A Soloist that we started is in a job object: Windows ends it with us, even if we are killed. One that was already
  running goes on.
- The API key goes to Soloist's standard input and nowhere else. Soloist keeps it and the login.
- `cc-music` shows Spotify whenever it plays. While it does not, any other program that Windows knows to be playing is
  shown, such as a browser.

Soloist cannot say which playlists there are. `cc-spotify` asks Spotify's Web API, through an app that the user
registered, and only while the player is open or something in it is clicked.

- **Signing in** happens in the browser, without a secret (PKCE). It comes back to a port on this PC that is open only
  meanwhile, for five minutes at most.
- **The token** that gets others is in Credential Manager as `command-center:spotify:<client id>`. The one for calls
  lasts an hour and is in memory only.
- **Soloist plays everything.** It starts whole playlists itself. It cannot start in the middle of one, so for a single
  song the Web API is told to play it on the device that Soloist is. Liked songs are no list that can be started, so
  100 of them are handed over.
- **Memory.** The names of the playlists stay, 1000 at most. Songs come 50 at a time as they are scrolled to, and go
  when the list or the player is closed.

## Screenshots

`BitBlt` copies the screen on a worker. Capturing through Windows.Graphics.Capture would need a GPU device. The price is
that a game in exclusive fullscreen, which goes past the desktop, can come out black.

For picking an area, each monitor gets a window with its own frozen picture, so every scale stays exact. All of it is
about 60 MB on three monitors, and is freed before the result is encoded. The PNG and the clipboard's copy are written
on a worker too, a few rows at a time.

## Clipboard

Windows keeps the history, and `cc-clipboard` only shows it: through `Windows.ApplicationModel.DataTransfer.Clipboard`,
on a thread that lives as long as the panel. What programs keep out of the history, such as passwords, never gets here.
With the history turned off, Win+V goes to Windows.

Pasting makes the entry the current one, waits until Enter is up, closes the panel, and presses Ctrl+V only once the
program from before is in front again. If it does not come back, the entry just stays on the clipboard.

## Switcher

`cc-switcher` shows the open windows while Alt is held. A session lasts from Alt+Tab until Alt goes up. The panel comes
after 150 ms, so a quick Alt+Tab switches without one.

The panel never takes the keyboard. The hook in `cc-shell` sends the module every key of a session and keeps it from the
program in front, so the focus moves only once, to the chosen window. `keys/switching.rs` decides which key belongs to
whom, as a pure function. Three rules keep keys from sticking:

- Alt, Shift, Ctrl and Win always reach Windows, so it knows which of them are down.
- The release of any other key is swallowed only if its press was.
- While a session runs, a timer looks ten times a second whether Alt is still down. The lock screen and admin windows
  hide its release from the hook. The session is then cancelled, and nothing is switched.

Alt+Tab is left to Windows while a fullscreen program or an admin window is in front, while the UI thread hangs, and
while the module is off. Once Windows has it, Windows keeps it until Alt goes up.

The previews are DWM thumbnails: Windows draws the live windows itself on top of the panel. They take next to no memory
of ours and need no picture of the screen, but nothing of ours can be drawn over them. A minimized window keeps the
preview it had when it was last open. One that was never open since it started shows its icon.

## Volume keys

The top bar claims them while there is an output device, changes the volume itself and shows it for a moment. Windows
never sees the keys, so its own display stays away. Without a device or audio service, or with Bars off, they go to
Windows as usual. Changes from elsewhere, such as a wheel on a headset, only show on the bar.

## Monitors

`cc_sys::monitors` talks to the monitors themselves over DDC/CI, a slow line in the display cable, and reads and sets
how Windows drives them. `cc-center` shows the brightness in quick settings and everything else on its page in the
overlay. What a monitor offers comes from its own list, so each one shows other settings.

- A monitor cannot say that something changed, so it is asked, and only while quick settings or the page is open. Each
  one has a thread of its own then: an answer takes 60 ms, and the list of what it can do about 6 seconds. That list
  never changes and is kept in `monitors.txt`.
- While a slider moves, only the newest value is sent. A moment later the monitor is asked whether it kept it. If not,
  it gets the value again, and in the end the slider shows what the monitor has.
- **Changes that may leave a screen dark** are tried first: another input, turning off, another resolution, refresh
  rate or rotation. A question appears, for the first two on another monitor. Without a "Keep" they go back after 15
  seconds, and also when the module is unloaded. Only what was kept is written to Windows' settings.
- A monitor that was turned off or switched away on purpose has "Bring it back" in both places, for as long as the
  program runs.

## Games

A game is one file in `cc-play` that says how to sign in, which files there are and how to start it. Everything else is
shared, and the pages in `cc-games` are the same for every game.

**Accounts.** A password is used once, to get a token from the game's server. The token is in Windows Credential
Manager as `command-center:<game>:<name>`. The config has only names and characters.

**Updating.** The server lists every file with its SHA-1. `check` compares them with what is installed and remembers
the result together with size and time, so that only changed files are read again. `update` then goes in this order:

1. Each file is downloaded, unpacked and hashed in one go, six at a time, into `.update` in the game's folder.
2. Only when all of them are there and right do they move into place, one after the other.

So stopping, a cut connection or a full disk leaves the game as it was. If the PC goes off during step 2, the next
check finds what is missing, and the update takes it from `.update` without downloading it again.

Paths come from a server, so `paths.rs` refuses the whole list if one of them could lead out of the folder. Files that
are not on the list are never touched.

**Starting.** The game runs on its own and goes on when command-center ends.

### World of Warcraft

Battle.net signs in, updates and starts it, so this is no `Game`: it has a widget and a page of its own, in
`cc-games/src/wow`, and `wow.rs` and `addons.rs` in `cc-play`. `flow.rs` decides everything about playing, without Windows, from what a look on a worker has found.

- **Asking Battle.net.** `Battle.net.exe --autostarted` opens it, and `--exec="launch …"` asks the one that runs to
  start a game. That works only once it has signed in and knows its games, so we wait for both. Told earlier, or
  together with opening it, it only selects the game.
- **Its log** is the only place that says how far it is. The format can change, so whatever is not understood counts as
  nothing, and without a readable log the user presses Play in Battle.net. The lines hold account numbers and never get
  into our log.
- **Several copies.** If Battle.net allows multiple instances, `--exec` opens a second one, and that deletes the saved
  sign-in. The log tells, and then nothing is asked.
- **Left over** is a WoW process without a window for 30 seconds. Its number and start time are compared before it is
  ended. One with a window is ended only by **Force close**. That shows after 20 seconds without a reaction, as a game
  that loads does not react either, and it does nothing if the game has recovered.
- **The timer.** Windows that come and go make us look. A timer does too, but only between Play and the game's window,
  while something is left over or frozen, and until the Battle.net that we opened has closed. Nothing tells when a file
  that somebody keeps open has grown.

**Addons** come from CurseForge, with the user's own key. `wow/addons.rs` in `cc-games` decides and does one thing at a
time, `shop.rs` has the page and the workers.

- **Which file.** A mod has files for several games. The newest one counts whose version type is that of this game and
  that is as finished as the addon's channel asks for, never one with a lower number than the installed one.
- **What is kept** is only what is on this PC anyway: the numbers of mod and file, the folders and the channel, in
  `wow-addons.json`. CurseForge's terms do not allow keeping its answers, so names come from the `.toc` files until the
  next check.
- **The zip** comes from a stranger. It is downloaded only from `*.forgecdn.net`, without the key, and its SHA-1 is
  compared before it is read. `zip.rs` refuses the whole addon if one path could lead out of its folder.
- **In place.** `swap.rs` unpacks into `.command-center-addons` beside `AddOns`, moves the old folders there and the new
  ones in. If one cannot be moved, all go back. If the PC goes off in between, the next update puts back what is
  missing.
- **What is not ours.** Only folders that the list has for this addon are replaced or removed. One that belongs to
  another addon on the list is left out, and if a new one is there already and on no list, the update fails. Nothing
  changes while that game runs.

## Discord

`cc-discord` talks to Discord's own interface for other programs (RPC), over the named pipe `discord-ipc-0` to `-9`.
Nothing in Discord is changed. `session.rs` has the one thread, which sleeps until Discord
or the user wants something. `model.rs` decides what each piece of news changes, without Windows.

- **Permission.** The user allows us once, in a question that Discord shows. An app that Discord has not approved works
  only for its owner and the testers on its list.
- **Any program can take the pipe's name.** So the exe behind it has to be called like a Discord before it gets a token.
- **The token** is in Credential Manager as `command-center:discord:<account id>` and lasts about a week. It is renewed
  only after a click: on a message, a friend or a server once half of it is over, or on **Connect** when it has ended. Discord's
  greeting names the account that is signed in, so each account has its own token, and another account starts without the
  messages and friends of the one before.
- **When Discord starts,** it does not tell. A new window of it makes us connect, with a few tries, as the pipe comes
  later than the window.
- **Discord greets an app about once in 30 seconds.** Another connection of ours before that waits, or times out and is
  tried again. So coming back can take half a minute, and so can an example that runs next to the installed copy.
- **When the user signs out of Discord,** it ends the connection with code 1000. It shows no new window and does not tell
  when somebody signs in, so we look every five seconds, for ten minutes at most. After that a button on the widget tries
  again.
- **Friends** come from Discord's Social SDK, a closed library of 10 MB that brings threads of its own and takes about
  40 MB. So it runs in a helper: the same exe, started with `--discord-friends`. `helper.rs` is that side and `sdk.rs` the
  library's C interface; `friends.rs` starts the helper and decides what its news changes. They talk in lines of JSON over
  its standard input and output, and it ends when the input does, so also when we are killed.
- **Only while wanted.** The helper runs while Discord does and the friends widget is on. It is connected to Discord's
  servers all that time, which is the only way to hear who is there.
- **Writing.** A message goes out only when the user presses Enter, one at a time. Discord allows an app that it has not
  approved 100 of them in two hours. Older messages can be read only once two people have written through this app, and
  then those of the last 72 hours. Conversations are in memory only.
- **What came without a connection.** The library tells nothing about messages from while it was not connected. So after
  each new connection `friends.rs` asks for the last message of every conversation, and reads those with something newer
  than the last sign of life. This too only works for conversations that the library may read. What came while
  command-center was not running stays unknown, as nothing is kept.
- **Servers** come over RPC, with nothing but id and name. Discord tells neither the order nor the categories of
  channels, nor what is unread, so both lists are sorted by name. Channels are asked for when their server is clicked,
  which takes Discord up to a second. Only those to read are shown: opening a voice channel would join the call.
- **Discord's rules** for the SDK: show display names, do not recolour the logo, do not store the list of friends, say
  that a conversation is also in Discord.
- **Messages** are what Discord itself would notify about. It does not tell when one was read elsewhere, so they stay
  until they are clicked or cleared, or the program ends. They are kept nowhere else.

## Emerald

A Pokemon game that plays by itself, in a widget. The game is a changed Emerald with an autopilot inside: it presses the
buttons and writes what it is doing into the game's memory. `status.rs` finds that by its first four bytes, which
change together with the layout.

- **The emulator** is gpSP as a library, which translates the game's code into x64. It runs in a helper, the same exe
  started with `--emerald`, so that neither its 14 MB nor a crash of it is ours. `helper.rs` is that side, `engine.rs` the
  library's C interface, and `player.rs` starts it. It has no sound and gets no buttons. It runs below normal priority,
  and asks Windows for the efficient cores (`PROCESS_POWER_THROTTLING_EXECUTION_SPEED`), as it also plays on one monitor
  while there is a game on another.
- **Ultra Balls.** Ten minutes of playing on this PC earn one. `reward.rs` in `cc-games` follows which program is in front.
  After 30 seconds there it asks `cc_play::playing` whether it is a game: Windows keeps a list of those for its Game Mode,
  in `HKCU\System\GameConfigStore`. One timer waits for the next ball, and none runs while nothing is played. The time is
  in `played.txt`, and time asleep does not count.
- **How they get there.** Over its standard input the helper hears how many were earned since the beginning, and writes
  that number into the status, the only thing it ever writes into the game. The game takes what it did not get yet and
  remembers the sum in its own save. So none is lost or comes twice, whatever is stopped, or put back to an older save. If
  `played.txt` is lost, the sum in the game is where counting goes on.
- **Pictures** come over its standard output, 30 a second at most and only when they differ, with the status before each.
  Only the part that changed is sent and drawn, a third of a picture on average. We keep only the newest, and add up what
  changed in those we missed. When the input ends, so does the helper, so also when we are killed.
- **Saves** are in `saves.rs`. What the cartridge would keep is written each time the game saves. At the end the whole
  machine is kept too, so that it goes on in the middle of a fight. That state counts only with the same emulator,
  game and save, and is deleted before it is used: if it brought the emulator down, the next start is from the save. A
  file that is no save is never written over. A lock lets only one helper play.
- **When it runs.** Between `Shown` and `Hidden`, unless it is paused. After it failed, only a click starts it again.
- **Drawing.** Only the picture changes most of the time. `System::WidgetPicture` puts it right into the window's pixels,
  at a whole multiple of its size.

## Widgets

`cc-widgets` opens a `Kind::Desktop` surface for each widget that is offered and not turned off. It draws the frame,
moves the window, and saves the place in physical pixels of the desktop. The module that offers a widget keeps its
state and hears `Shown`, `Hidden` and input. If that module is turned off or fails, its widget goes with it.

- **Places.** `place.rs` decides, without Windows. The place the user chose is never changed by anybody else: if a
  monitor is gone, or a widget above has grown, a widget is moved only for as long as that lasts.
- **Covered.** While something fullscreen covers the monitor, the module hears `Hidden` and nothing is drawn. An
  ordinary window in front, even a maximized one, does not count.
- **Games** never asks a server because its widget is visible, only after a click.
- **Music** moves the seek bar once a second, and only while something plays and the widget or the player shows it.
- **Discord** redraws only when friends, messages or servers change, and hears nothing before one of its widgets was seen.
  Its widgets have one size each, with room for five rows, so that nothing around them moves.
- **Emerald** is a part of its own in `cc-games`, and the only widget that moves all the time.
- **This PC** is a part of its own in `cc-center`. Windows does not tell how busy it is, so `cc_sys::load` is asked every
  two seconds, on a worker, and only between `Shown` and `Hidden`. Its numbers for the graphics card come from the
  graphics kernel (`D3DKMTQueryStatistics`), without a D3D device or performance counters. A real card takes a quarter
  of a millisecond for each of its engines, and most are never used. So those that have never run are asked only in
  every 15th reading, and one that starts for the first time shows half a minute late at most.

## Remote

`cc-remote` shows a page on the owner's phone. It is plain HTML, CSS and JavaScript in `page/`, and part of the exe.

- **The server** listens on 127.0.0.1 only, so nothing on the network reaches it. `tailscale serve` takes the phone's
  requests, with HTTPS, and passes them on. One thread waits for connections. Each connection has one request and a
  thread that ends with it, eight at most.
- **Who may.** `tailscale serve` writes the name of whoever asks into each request, and removes one that came with it.
  `access.rs` compares it with the owner of this PC, which it asks `tailscale.exe` for at the first such request. The name
  of the PC has to be right as well, and for orders also the origin. Otherwise a website that is open on this PC could
  send orders to 127.0.0.1 itself. Programs that run on this PC are not kept out: they can end others anyway.
- **What it can do** is the list `Order` in `pc.rs` and nothing else. Every program is looked up again before it is closed,
  so only what the page could have shown is.
- **The page asks** every three seconds, and only while somebody looks at it. Nothing runs here in between. It keeps the
  order of the programs, so that no button moves under a finger.
- **Programs** are the processes of one exe together. Those of Windows are left out unless they have a window, and
  Tailscale's tray icon always is: without it Tailscale disconnects, and the phone with it.
- **Goodnight** turns the screens off two seconds after locking, because locking turns them on.

## When something fails

| Failure | What happens |
|---|---|
| A module fails to load, or panics | It is unloaded, the overlay says why, Windows takes over its job, the rest keeps running |
| The program crashes | It puts the taskbar back on the way out, and the guard starts it again |
| It is killed, or hangs for 20 seconds | The guard puts the taskbar back and starts it again |
| It fails twice within 5 minutes | It stays off |
| The guard is killed | The program starts a new one |
| Both are killed | The next start puts the taskbar back first, and `--restore` does it by hand |
| Sign-out or shutdown | Everything is undone before the session ends |

The pieces behind this, all in `cc-shell`:

- **Taskbar.** The original state goes to `taskbar.state` before anything changes. Then the taskbar is set to hide
  itself, which frees its space on the screen, and its windows are hidden. Explorer shows them again after it
  restarts, and for every window that opens or closes on the main monitor. An event hook hides them again. If something
  shows them much more often than that, the program gives the taskbar back rather than fight over it for ever. For
  some seconds after displays changed, more is allowed, as Explorer then shows them several times.
- **Guard.** The same exe, started with `--guard`, waiting on the program's process handle. Every 5 seconds it checks
  that the UI thread answers; four misses in a row count as a hang. It has no COM and no drawing, and takes about 2
  MB.
- **Crash handlers.** A panic hook and an exception filter, for getting the taskbar back a moment earlier than the
  guard could.
- **Keys.** A low-level keyboard hook that exists only while a module claims Win, Win+N, Win+A, Win+V, Alt+Tab or
  the volume keys. All other shortcuts reach Windows untouched. The hook runs inside every key press on the PC: no
  allocation, locking or file access in it.

The order in `main.rs` matters. Crash handlers come first, then the guard, then the modules. The guard goes last.

## What Windows does that is not obvious

- **Taking the keyboard.** A panel gets it when it first draws, and dropping it gives the keyboard back. While Windows
  Search is open, Windows refuses every program that asks, so `cc-core/src/grab.rs` clicks a tiny window of ours and
  passes the keyboard on.
- **COM on threads that end.** Call `cc_base::keep_mta()` first. Otherwise COM unloads with the thread, and cached
  WinRT factories point at nothing. `ctx.worker` already takes care of it.
- **Drawing factories.** The Direct2D and DirectWrite factories are never freed, on purpose. Freeing them while the
  process ends crashes it.
- **Text.** It is drawn without clipping and without colour emoji. The first would cost 6 MB, the second half a MB.
- **Two taskbar windows.** `cc-tray` creates a hidden window of class `Shell_TrayWnd` in front of Explorer's, because
  that is where tray icons are sent. Check the owning process whenever you look for the taskbar.
- **Our own `SHAppBarMessage` calls** reach that window first, with a plain pointer where Explorer expects shared
  memory. `cc-tray/src/app_bar.rs` translates them. Passing the pointer on crashes Explorer.
- **A gap where a taskbar was.** Explorer can go on pushing bars away from an edge after its taskbar gave the space
  back, and `ABM_SETPOS` insists on it too. The work area tells the truth once our own bar is unregistered. If the
  edge is empty, `Surface::reserve` puts the bar there anyway and reserves only what is missing next to the gap, at
  least one pixel. The dock checks its place once more 3 seconds after the taskbars are gone or a display changed.
- **Auto-hide switches itself off.** Explorer can forget it when displays change, as after a new graphics driver. Its
  hidden taskbars then take their space back and push the dock up. `HiddenTaskbar` checks a second after displays or
  the work area change and sets it again. The dock comes down by itself.
- **Fullscreen programs.** Explorer's notice for bars, `ABN_FULLSCREENAPP`, comes at some times and not at others.
  `cc-core/src/fullscreen.rs` looks at the windows instead, whenever a shell hook message says that something changed.
  Windows also sends those messages, with the undocumented codes 53 and 54, when a window starts or stops covering its
  monitor without any change of focus, as with F11. Window move events would tell too, but come with every move of the
  mouse.
- **Win+D** does not hide windows that cannot be minimized: Explorer brings the desktop in front of them.
  `cc-core/src/desktop.rs` looks at the order of the windows after every shell hook message, and puts widgets directly
  in front of the desktop again, wherever it is. Making them children of an Explorer window would tie our input to
  Explorer's.
- **Places Windows denies.** `SetWindowPos` fails with "Access is denied" when the window to go behind belongs to a
  program with more rights, even a hidden one, such as those of `ctfmon` and graphics drivers. They can be right in
  front of the desktop, above all after signing in. `desktop.rs` then tries the next one further in front, but never
  passes a window that can be seen, and shows the widget in any case.
- **The Win key.** Windows opens Start when Win goes up with nothing pressed in between, so the hook sends the unused
  key 0xE8 first. Alt on its own opens a window's menu, and Alt+Shift changes the keyboard layout. A swallowed Tab
  would leave them on their own, so there the hook sends the same key.
- **Minimized windows.** For one that was never open, DWM has a thumbnail too, but only of a small title bar.
- **Admin windows.** While one is in front, Windows hides key presses from us, and the Win key and
  Alt+Tab do what they always did.
- **Store apps** live in windows of `ApplicationFrameHost.exe`. `cc-wins` finds the real process and app id.
- **WinHTTP's timeouts** are up to 4 seconds late, and a server that sends one header now and then blocks a call for
  ever. `cc-net` uses its asynchronous mode and waits by itself.
- **Monitors and wrong answers.** Some repeat their answer to the previous question when they do not know one. So
  `cc-sys` believes a choice only if the monitor lists that value and the answer differs from the one before. Only the
  low byte of an answer about the input means anything. While a monitor changes its preset or mode, it says yes to
  other settings and forgets them.
- **Asking other programs' windows** must never wait for them. Use `SendMessageTimeoutW`: the program may hang.
