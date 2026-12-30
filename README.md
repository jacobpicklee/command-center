<img src="assets/icon.svg" width="64" height="64" alt="">

# command-center

A native, low-memory command center for Windows 11: top bar, dock, search, Start menu, notifications, quick settings,
Spotify and a launcher for games in one small Rust program. A light theme in blush and raspberry, few settings, and plain Windows again
whenever it is closed or something breaks.

| Shortcut | Opens |
|---|---|
| Ctrl+\` | The overlay: modules, settings, music and games |
| Ctrl+Tab | Search |
| Alt+Tab | The open windows, with live previews |
| Win | Start menu |
| Win+N | Notifications and calendar |
| Win+A | Volume, output device, Bluetooth, do not disturb |
| Win+V | What you copied earlier |
| PrtSc | Takes a screenshot of every monitor |
| Ctrl+PrtSc | Takes one of an area or a window that you pick |
| Alt+PrtSc | Takes one of the active window |

The first two can be changed in the overlay.

## Modules

Each one loads and unloads on its own from the overlay. With a module off, Windows does that job itself again.

| Module | What it does |
|---|---|
| **Bars** | A top bar and a dock on every monitor. The bar shows what is playing, the clock, tray icons, disks, network, volume and notifications. The dock shows pinned and running apps |
| **Launcher** | Finds apps and files, calculates, and runs commands |
| **Start** | Search, pinned apps, all apps and power buttons on the Win key |
| **Center** | Notifications with a calendar, quick settings, and everything your monitors let a PC set: brightness, colors, input, resolution and more |
| **Music** | Plays Spotify on this PC, with a small player, your playlists and the queue. Also shows what other programs play |
| **Games** | Updates and starts games, with one account or several at once |
| **Discord** | Shows new messages and which friends are online, lets you write to them, and opens the channels of your servers |
| **Screenshots** | Copies pictures of the screen and saves them in your Screenshots folder |
| **Clipboard** | Finds what you copied earlier and pastes it |
| **Switcher** | Switches between open windows with Alt+Tab |
| **Widgets** | Puts games, Discord, what is playing and how busy the PC is on the desktop, behind all windows |
| **Remote** | A page for your phone: close programs, change the volume, pause, lock, turn the screens off, sleep |

Good to know:

- **Search:** Enter opens, Ctrl+Enter opens as admin, Alt+1 to Alt+6 pick a row. `>` runs the rest as a command,
  `kill` ends a program, and `lock`, `sleep` or `restart` do what they say.
- **Dock:** right-click an app to pin it. Middle-click opens a new window. Clicking the active app minimizes it.
- **Tray:** middle-click an icon to hide it. The chevron shows hidden ones.
- **Volume:** scroll over it to change it, middle-click to mute. The volume keys show a small window of the bars' own.
- **What is playing:** click it for the player and what is up next, middle-click to pause.
- **Screenshots:** with Ctrl+PrtSc the screen freezes. Drag over an area, or click a window. Esc or a right click
  cancels. Click the note afterwards to see the file in its folder. Games in exclusive fullscreen can come out black;
  borderless works.
- **Clipboard:** type to search, Enter pastes, Delete removes. It shows Windows' own history, so nothing is stored
  twice. Turn the history on under Settings > System > Clipboard.
- **Alt+Tab:** a quick press goes straight to the previous window. While Alt is held, Tab, Shift+Tab, the arrows or the
  mouse select a window, and letting go of Alt opens it. Type to search, press 1 to 9 to jump to a window, Delete to
  close one, Esc to cancel. In fullscreen programs and admin windows you get Windows' own Alt+Tab.
- **Widgets:** drag one by any empty part of it. It snaps to the edges and to the others, and stays there. The
  **Widgets** page of the overlay turns each one on and off. They come from Games, Discord, Music and Center, so
  those have to be on.
- **Discord:** click **Connect** on the widget, then **Authorize** in Discord once. Click a message to open it
  in Discord. Click a friend to write to them, or a server to see its channels. Friends need a file from Discord, see
  [Development](docs/development.md#discords-library).
- **Emerald:** a widget with a Pokémon game that plays by itself for as long as the widget can be seen, also behind other
  windows. It follows the story up to the Champion and catches new Pokémon it meets on the way. After that it goes
  looking for the ones it is missing, also with a fishing rod, and then for shiny ones. The cup counts its badges, the star the Pokémon it has caught, the last one its
  Poké Balls. Playing on this PC helps it: every ten minutes with a game in front earn it an Ultra Ball, counted in
  yellow, which it keeps for the ones that are hard to catch. The button pauses it. It needs files that do not come with
  the program, see
  [Development](docs/development.md#the-emerald-widgets-files).
- **This PC:** a widget with how full the drive with Windows and the memory are, and how busy the processor and the
  graphics card are, as an average over two seconds.

### Your phone

The page of **Remote** reaches your phone through [Tailscale](https://tailscale.com), which has to run on both. Set it up
once, with HTTPS certificates turned on in Tailscale's admin console:

```powershell
tailscale serve --bg --https=8443 http://127.0.0.1:47810
```

`tailscale serve status` then shows the address, such as `https://pc.example.ts.net:8443`. Open it on the phone, and add
it to the home screen to have it as an app. Only devices that are signed in to Tailscale as you get to see it, and only
while you are signed in to Windows. Locking is fine.

- **Close** asks a program to close, as its own close button does. If it is still there after a few seconds, the page
  offers **Force**. A program without a window can only be ended.
- **Goodnight** pauses what is playing, locks the PC and turns the screens off. The PC stays on.
- **Sleep** asks first, because the phone cannot wake the PC again.
- Programs that run as administrator cannot be closed from there.

`tailscale serve --https=8443 off` takes the address away again.

### Spotify

Needs Spotify Premium, Soloist, which is Spotify's player without a window, and an API key for it. Both come from
[developer.spotify.com](https://developer.spotify.com/documentation/soloist).

1. On the **Music** page of the overlay, say where `soloist.exe` is and paste the key.
2. In Spotify on any device in the same network, pick **command-center** in the list of devices.

Soloist remembers who signed in, so this is needed once. From then on this PC is one of your Spotify devices while
command-center runs.

To see your playlists and liked songs in the player, and to give songs a heart, sign in to Spotify's Web API as well:

1. In [Spotify's dashboard](https://developer.spotify.com/dashboard), create an app with **Web API** ticked and
   `http://127.0.0.1:8989/login` as its redirect URI.
2. Paste its **Client ID** on the Music page, press **Sign in** and agree in the browser. The client secret is not
   needed, so keep it to yourself.

The songs still play through Soloist. Spotify asks for a new sign-in every six months. It does not show other
programs what is in the playlists it makes itself, such as Discover Weekly.

### Games

Corporate Clash has a page and a widget. Add an account on its page, and it can also install the game. **Play** looks for an
update first, installs it and then starts. Press it on several accounts and they start one after the other. Which toon an
account starts with is chosen when you add or edit it.

The widget is for playing and updating, and the page for accounts. The widget asks the game's server only
when you click something.

World of Warcraft shows if the game and Battle.net are installed. Its widget has **Forever** and **Retail**.
**Play** opens Battle.net if it is closed, which signs in by itself, lets it update the game and starts it. Only one of
the two runs at a time. A WoW that has gone on without a window for half a minute is closed. One that is frozen gets a
**Force close** button. Battle.net is closed again after playing if **Play** has opened it, unless it is busy or you
opened its window. If it wants something, such as signing in again, the widget says so and Battle.net comes to the front.

The page of World of Warcraft updates, installs and removes addons from CurseForge. That needs an API key of your own,
which the page asks for and keeps in Windows Credential Manager. The widget updates all addons at once. CurseForge is
asked only when you click something, and Play leaves addons as they are. The first time, the list of addons comes from
WowUp if you have used that. Stop updating with it then, as neither hears of what the other does. Addons that came from
elsewhere are not listed and not touched, and neither are the settings of any addon.

In Battle.net, multiple instances have to stay turned off under **Settings**, **App**. The widget checks that before it
asks for a game, because Battle.net would otherwise open a second copy and forget who is signed in.

A password is sent to the game's server once and not kept. The key it answers with is in Windows Credential Manager.

## Install

Needs Windows 11, [Rust](https://rustup.rs) with the Visual Studio C++ build tools, and two fonts:
[Zen Maru Gothic](https://fonts.google.com/specimen/Zen+Maru+Gothic), Medium and Bold, for text, and "JetBrainsMono NFP" from
the JetBrainsMono [Nerd Font](https://www.nerdfonts.com) for icons.

```powershell
tools\install.ps1
```

If Windows does not allow scripts, use `powershell -ExecutionPolicy Bypass -File tools\install.ps1`.

This builds the program, puts it in `%LOCALAPPDATA%\Programs\command-center` and starts it. Run it again to update.
Turn on **Start with Windows** in the overlay to have it at every login.

To remove it, remove your accounts on the pages of the games, turn **Start with Windows** off, choose **Quit** in the
overlay, and delete that folder together with the two below. Games stay installed.

| Path | Holds |
|---|---|
| `%APPDATA%\command-center` | Settings: `config.toml` |
| `%LOCALAPPDATA%\command-center` | Log, usage counts, what was found when checking games, which addons are installed, what your monitors can do, and the state of the Windows taskbar while it is hidden |
| Credential Manager, `command-center:…` | One entry for each account of a game, and the CurseForge key |

## If something goes wrong

Windows goes back to normal by itself when the program quits, crashes, hangs or is killed. After a crash the program
starts again once. If it fails twice within five minutes, it stays off.

If the taskbar is ever missing anyway:

```powershell
& "$env:LOCALAPPDATA\Programs\command-center\command-center.exe" --restore
```

Failing that, restart `explorer.exe` from Task Manager and turn off "Automatically hide the taskbar" in Settings. The
reasons for a failure are in `%LOCALAPPDATA%\command-center\log.txt`.

## Development

- [Development](docs/development.md): set up, build, run, install, debug
- [Architecture](docs/architecture.md): crates, threads, drawing, what happens when something fails
- [Creating modules](docs/creating-modules.md): a module from nothing to the overlay, step by step
- [Testing](docs/testing.md): unit tests, pictures, live runs, crash tests, memory
- [AGENTS.md](AGENTS.md): the short version, for coding agents

## License

[MIT](LICENSE). Licences of included code are in
[THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt). The icon of a game belongs to those who make the game.
