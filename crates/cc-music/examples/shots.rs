//! Pictures of every state, with invented data: `cargo run -p cc-music --example shots`

use cc_core::{Bitmap, Id, Image, Input, Page, Result, Widget, shot};
use cc_music::page::{self, Focus, Form, Info, SignedIn};
use cc_music::player::{self, Note, Program, Spotify, Tab, View};
use cc_music::playlists::{self, One, Shown};
use cc_music::widget::{self, From, Song};
use cc_soloist::{Link, Playback, Repeat, Status, Track};
use cc_spotify::{Playlist, Song as Listed};
use std::path::{Path, PathBuf};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

/// Invented.
const ID: &str = "0123456789abcdef0123456789abcdef";
const LONG: &str = "An exceedingly long name that nobody could ever fit on a single line of this player";

fn main() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    let _ = std::fs::create_dir_all(dir());
    spotify_shots()?;
    playlist_shots()?;
    other_shots()?;
    widget_shots()?;
    page_shots()
}

fn draw_cover(image: &Image, scale: f32) -> Option<Bitmap> {
    cc_music::draw_cover(image, player::COVER, player::COVER_RADIUS, scale)
}

fn widget_shots() -> Result<()> {
    let picture = cc_music::draw_cover(&picture(192, 192), widget::COVER, widget::COVER_RADIUS, 1.0);
    let save = |name: &str, hover, view: &widget::View, cover: Option<&Bitmap>| {
        let (w, h) = widget::SIZE;
        shot::png(&dir().join(format!("music-widget-{name}.png")), w, h, hover, shot::DESKTOP, |c| {
            Widget::paint_frame(c);
            widget::paint(view, cover, c);
        })
    };
    let song = || Song {
        title: "Paper Lanterns".into(),
        artist: "Harbor Lights".into(),
        from: From::Spotify { position_ms: 91_000, duration_ms: 238_000, can_seek: true },
        playing: true,
        can_toggle: true,
        can_previous: true,
        can_next: true,
        error: None,
    };
    let show = |name, hover, song, cover| save(name, hover, &widget::View::Song(song), cover);
    show("playing", None, song(), picture.as_ref())?;
    show("hover-seek", Some(player::SEEK), song(), picture.as_ref())?;
    show("hover-next", Some(player::NEXT), song(), picture.as_ref())?;
    show("hover-player", Some(widget::PLAYER), Song { playing: false, ..song() }, picture.as_ref())?;
    let off = Song {
        can_toggle: false,
        can_previous: false,
        can_next: false,
        from: From::Spotify { position_ms: 0, duration_ms: 0, can_seek: false },
        ..song()
    };
    show("nothing-allowed", None, off, None)?;
    let far = From::Spotify { position_ms: 35_999_000, duration_ms: 36_000_000, can_seek: true };
    show("long", None, Song { title: LONG.into(), artist: LONG.into(), from: far, ..song() }, None)?;
    show("error", None, Song { error: Some("The queue changed. Select it again.".into()), ..song() }, None)?;
    let program = Song { from: From::Program("msedge".into()), can_previous: false, ..song() };
    show("program", None, program, picture.as_ref())?;
    let why = "Soloist ended by itself. Trying again. Check the API key and the installed version if this goes on.";
    for (name, link, logged_in) in [
        ("starting", Link::Starting, false),
        ("missing", Link::Missing, false),
        ("failed", Link::Failed(why.repeat(3)), false),
        ("signed-out", Link::On, false),
        ("idle", Link::On, true),
    ] {
        let note = widget::View::Note(Note::about(&link, logged_in, "command-center"));
        save(&format!("note-{name}"), None, &note, None)?;
    }
    Ok(())
}

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/shots")
}

fn save(name: &str, hover: Option<Id>, view: &View) -> Result<()> {
    let path = dir().join(format!("music-{name}.png"));
    shot::png(&path, player::WIDTH, player::height(view), hover, shot::DESKTOP, |c| player::paint(view, c))
}

/// Stripes in a few colours, `w` by `h`.
fn picture(w: u32, h: u32) -> Image {
    let colours = [[0x5c, 0x2f, 0x3b], [0x74, 0x3d, 0x6a], [0x74, 0x55, 0xb5], [0x6a, 0x8a, 0xe8], [0x5e, 0x3b, 0x24]];
    let pixel = |i: u32| {
        let [b, g, r] = colours[((i / w) * 5 / h) as usize % 5];
        [b, g, r, 255]
    };
    Image { w, h, bgra: (0..w * h).flat_map(pixel).collect() }
}

fn track(title: &str, artist: &str, seconds: u64) -> Track {
    Track {
        uri: format!("spotify:track:{title}"),
        queue_id: title.into(),
        title: title.into(),
        artist: artist.into(),
        album: "Slow Tide".into(),
        cover_url: None,
        duration_ms: seconds * 1000,
    }
}

fn playback() -> Playback {
    let actions = ["play", "pause", "skip_next", "skip_prev", "seek", "shuffle", "set_repeat"];
    Playback {
        logged_in: true,
        is_active: true,
        device_name: "command-center".into(),
        status: Status::Playing,
        track: track("Paper Lanterns", "Harbor Lights", 238),
        queue: vec![
            track("Low Season", "Harbor Lights", 252),
            track("Glass Orchard", "Wren & Field", 207),
            track("Night Ferry", "Harbor Lights", 303),
            track(LONG, LONG, 3999),
            track("A Map of Rain", "The Quiet Engines", 221),
            track("Northbound", "Wren & Field", 260),
        ],
        volume: 64,
        shuffle: true,
        available_actions: actions.map(String::from).into(),
        ..Default::default()
    }
}

/// As if everything were allowed.
fn view<'a>(tab: Tab, playback: &'a Playback, cover: Option<&'a Bitmap>) -> Spotify<'a> {
    Spotify {
        tab,
        playback,
        live: true,
        plays_here: playback.is_active && playback.status == Status::Playing,
        can_toggle: true,
        can_jump: true,
        target: None,
        cover,
        liked: Some(true),
        position_ms: 91_000,
        volume: playback.volume,
        error: None,
        scroll: 0.0,
    }
}

fn spotify_shots() -> Result<()> {
    let cover = draw_cover(&picture(192, 192), 1.0);
    let cover = cover.as_ref();
    let normal = playback();
    save("playing", None, &View::Spotify(view(Tab::Playing, &normal, cover)))?;
    for (name, id) in [
        ("hover-toggle", player::TOGGLE),
        ("hover-next", player::NEXT),
        ("hover-shuffle", player::SHUFFLE),
        ("hover-seek", player::SEEK),
        ("hover-mute", player::MUTE),
        ("hover-tab", player::TAB + 1),
        ("hover-like", player::LIKE),
    ] {
        save(name, Some(id), &View::Spotify(view(Tab::Playing, &normal, cover)))?;
    }

    let paused = Playback { status: Status::Paused, shuffle: false, repeat: Repeat::All, volume: 20, ..playback() };
    save("paused", None, &View::Spotify(view(Tab::Playing, &paused, cover)))?;
    let elsewhere = Playback { is_active: false, repeat: Repeat::Track, volume: 0, ..playback() };
    save("elsewhere", None, &View::Spotify(view(Tab::Playing, &elsewhere, cover)))?;

    let mut ad = playback();
    ad.available_actions.clear();
    ad.repeat = Repeat::All;
    let refused = |tab| Spotify { can_toggle: false, can_jump: false, ..view(tab, &ad, None) };
    save("nothing-allowed", None, &View::Spotify(refused(Tab::Playing)))?;
    save("queue-nothing-allowed", None, &View::Spotify(refused(Tab::Next)))?;
    save("reconnecting", None, &View::Spotify(Spotify { live: false, ..refused(Tab::Playing) }))?;

    let mut long = Playback { track: track(LONG, LONG, 36_000), ..playback() };
    long.track.album = LONG.into();
    let far = Spotify { position_ms: 35_999_000, ..view(Tab::Playing, &long, None) };
    save("long", None, &View::Spotify(far))?;
    let error = Some("The queue changed. Select the track again, or wait until Spotify has loaded all of it.");
    save("error", None, &View::Spotify(Spotify { error, ..view(Tab::Playing, &normal, cover) }))?;
    save("queue-error", None, &View::Spotify(Spotify { error, ..view(Tab::Next, &normal, cover) }))?;

    save("queue", Some(player::QUEUE + 1), &View::Spotify(view(Tab::Next, &normal, cover)))?;
    let jumping = Spotify { target: Some("Night Ferry"), can_jump: false, ..view(Tab::Next, &normal, cover) };
    save("queue-jumping", Some(player::QUEUE + 1), &View::Spotify(jumping))?;
    let empty = Playback { queue: vec![], ..playback() };
    save("queue-empty", None, &View::Spotify(view(Tab::Next, &empty, cover)))?;
    let many =
        Playback { queue: (0..100).map(|i| track(&format!("Song {i}"), "Somebody", 200 + i)).collect(), ..playback() };
    let end = player::max_scroll(100, false);
    save("queue-middle", None, &View::Spotify(Spotify { scroll: 500.0, ..view(Tab::Next, &many, cover) }))?;
    save("queue-end", None, &View::Spotify(Spotify { scroll: end, ..view(Tab::Next, &many, cover) }))
}

fn playlist_shots() -> Result<()> {
    let list =
        |name: &str, owner: &str, songs| Playlist { id: "a".into(), name: name.into(), owner: owner.into(), songs };
    let mut all = vec![
        list("Rainy Sundays", "somebody", 48),
        list("Late Trains", "somebody", 1),
        list(LONG, LONG, 9999),
        list("Kitchen Radio", "", 212),
    ];
    all.extend((0..30).map(|i| list(&format!("Mixtape {i}"), "somebody", i)));
    let song = |i: u64, title: &str, artist: &str| Listed {
        uri: format!("spotify:track:{i}"),
        title: title.into(),
        artist: artist.into(),
        duration_ms: 180_000 + i * 7_000,
    };
    let mut songs = vec![
        song(0, "Low Season", "Harbor Lights"),
        song(1, "Glass Orchard", "Wren & Field"),
        Listed::default(),
        song(3, LONG, LONG),
        song(4, "Night Ferry", "Harbor Lights"),
    ];
    songs.extend((5..50).map(|i| song(i, &format!("Song {i}"), "The Quiet Engines")));
    let one = || One {
        name: "Rainy Sundays",
        songs: &songs,
        total: Some(212),
        loading: false,
        whole: true,
        starting: None,
        enqueued: None,
    };
    let view = |shown| playlists::View {
        shown,
        can_play: true,
        can_enqueue: true,
        now: "spotify:track:1",
        error: None,
        scroll: 0.0,
    };
    let show = |name: &str, hover, view| save(&format!("playlists-{name}"), hover, &View::Playlists(view));
    show("all", Some(playlists::LIST + 1), view(Shown::All(&all)))?;
    let end = playlists::max_scroll(&Shown::All(&all), false);
    show("all-end", None, playlists::View { scroll: end, ..view(Shown::All(&all)) })?;
    show("signed-out", None, view(Shown::SignedOut))?;
    show("loading", None, view(Shown::Nothing { loading: true }))?;
    let error = Some("The sign-in to Spotify has ended. Sign in again on the Music page.");
    show("error", None, playlists::View { error, ..view(Shown::Nothing { loading: false }) })?;
    show("one", Some(playlists::SONG + 1), view(Shown::One(one())))?;
    let busy = One { starting: Some(4), enqueued: Some(0), ..one() };
    show("one-busy", Some(playlists::ENQUEUE + 1), view(Shown::One(busy)))?;
    let more = || One { loading: true, ..one() };
    let end = playlists::max_scroll(&Shown::One(more()), false);
    show("one-end", None, playlists::View { scroll: end, ..view(Shown::One(more())) })?;
    let long = One { name: LONG, ..one() };
    show("one-no-soloist", None, playlists::View { can_play: false, ..view(Shown::One(long)) })?;
    let empty = || One { songs: &[], total: Some(0), ..one() };
    show("one-empty", None, view(Shown::One(empty())))?;
    let error = Some("Spotify does not say what is in this playlist, but you can still play it.");
    let closed = One { total: None, ..empty() };
    show("one-closed", None, playlists::View { error, ..view(Shown::One(closed)) })
}

fn other_shots() -> Result<()> {
    let wide = draw_cover(&picture(192, 108), 1.0);
    let program = || Program {
        tabs: false,
        title: "How lighthouses are built",
        artist: "A channel about buildings",
        app: "msedge",
        cover: wide.as_ref(),
        playing: true,
        can_previous: false,
        can_next: true,
        spotify: None,
    };
    save("program", None, &View::Program(program()))?;
    let untitled = Program { title: "vlc", artist: "", app: "vlc", cover: None, playing: false, ..program() };
    save("program-untitled", Some(player::TOGGLE), &View::Program(untitled))?;
    save("program-long", None, &View::Program(Program { title: LONG, artist: LONG, app: LONG, ..program() }))?;
    let paused = |title: &str| Track { title: title.into(), artist: "The Keepers".into(), ..Default::default() };
    let (song, long) = (paused("Lighthouse"), paused(LONG));
    save("program-spotify", None, &View::Program(Program { spotify: Some(&song), ..program() }))?;
    save("program-spotify-long", Some(player::RESUME), &View::Program(Program { spotify: Some(&long), ..program() }))?;

    save("program-tabs", None, &View::Program(Program { tabs: true, spotify: Some(&long), ..program() }))?;
    save("idle", None, &View::Idle(Note::about(&Link::On, true, "command-center")))?;

    let why = "Soloist ended by itself. Trying again. Check the API key and the installed version if this goes on.";
    for (name, link, logged_in) in [
        ("note-starting", Link::Starting, false),
        ("note-missing", Link::Missing, false),
        ("note-failed", Link::Failed(why.into()), false),
        ("note-failed-long", Link::Failed(why.repeat(5)), false),
        ("note-signed-out", Link::On, false),
        ("note-idle", Link::On, true),
    ] {
        save(name, None, &View::Note(Note::about(&link, logged_in, "command-center")))?;
    }
    Ok(())
}

fn page_shots() -> Result<()> {
    let info = |link: Link, logged_in, player: &str| Info {
        link,
        logged_in,
        player: player.into(),
        device: "command-center".into(),
        signed_in: SignedIn::Yes,
    };
    let with = |signed_in| Info { signed_in, ..info(Link::On, true, "Spotify, on this PC") };
    let on = || info(Link::On, true, "Spotify, on this PC");
    let path = r"C:\Users\somebody\.local\bin\soloist.exe";
    let typed = |focus, key: &str| {
        let mut form = Form::new(path, ID);
        form.focus = Some(Focus::Key);
        key.chars().for_each(|c| drop(form.input(&Input::Char(c))));
        form.focus = focus;
        form
    };
    let form = |busy, result| {
        let mut form = Form::new(path, ID);
        (form.busy, form.result) = (busy, result);
        form
    };
    let why = "Soloist did not take the key: it is not valid, or it belongs to an account without Premium.";
    for (name, hover, info, form) in [
        ("page", None, on(), Form::new(path, ID)),
        ("page-typing", Some(page::SAVE_KEY), on(), typed(Some(Focus::Key), "an invented key")),
        ("page-path", Some(page::SAVE_PATH), on(), typed(Some(Focus::Path), "")),
        ("page-busy", None, info(Link::Starting, false, "Nothing"), form(true, None)),
        ("page-saved", None, on(), form(false, Some(Ok(())))),
        ("page-refused", None, info(Link::On, false, "msedge"), form(false, Some(Err(why.into())))),
        ("page-signed-out", Some(page::SIGN_IN), with(SignedIn::No(None)), Form::new(path, ID)),
        ("page-waiting", None, with(SignedIn::Waiting), Form::new(path, ID)),
        ("page-not-allowed", None, with(SignedIn::No(Some(why.into()))), Form::new(path, "")),
        ("page-missing", Some(page::RETRY), info(Link::Missing, false, "Nothing"), Form::new("", "")),
        ("page-failed", None, info(Link::Failed(why.repeat(4)), false, LONG), Form::new(&path.repeat(4), "")),
    ] {
        let view = page::View { info, form };
        let (w, h) = Page::OVERLAY;
        // Only the part that belongs to the page is ours, so the frame is left out.
        let path = dir().join(format!("music-{name}.png"));
        shot::png(&path, w, h, hover, shot::DESKTOP, |c| {
            c.panel();
            c.clipped(Page::AREA, |c| page::paint(&view, c));
        })?;
    }
    Ok(())
}
