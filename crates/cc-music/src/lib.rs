//! What is playing, and the player. Spotify through Soloist first, and otherwise what Windows says is playing. The
//! user's playlists come from Spotify's Web API.
//!
//! While nothing is open it only listens, and tells the other modules what plays. Everything the player, the page and
//! the widget draw is made when they are seen and dropped when they are not.

mod choice;
mod library;
mod output;
// Public for `examples/shots.rs`.
#[doc(hidden)]
pub mod page;
#[doc(hidden)]
pub mod player;
#[doc(hidden)]
pub mod playlists;
mod spotify;
#[doc(hidden)]
pub mod widget;

use cc_core::{
    Action, Bitmap, Button, Canvas, Ctx, Event, Id, Image, Input, Kind, Module, Monitor, Page, PageIcon, PageInput,
    Playing, PxRect, Rect, Result, Section, Surface, System, Widget, WidgetInput, at_cursor, log,
};
use cc_soloist::{Can, Command, Link, Settings, Soloist, State, Status, now_ms};
use cc_sys::{audio, media};
use choice::{Activity, Choice, Source};
use library::{Library, News};
use output::Output;
use page::{Form, Info, Wish};
use player::{Note, Tab};
use spotify::Spotify;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PAGE: &str = "music";
/// The side of `Playing::cover` in pixels.
const SMALL_COVER: u32 = 64;
/// Logical pixels between the player and the edge of the space other bars leave free.
const GAP_X: f32 = 12.0;
const GAP_Y: f32 = 6.0;

/// Timer: the seek bar moves on.
const TICK: u32 = 1;
/// Timer: the seek bar was held still for a moment.
const SEND_SEEK: u32 = 2;
/// Timers: Soloist has had the time to follow the user.
const SEEK_SETTLED: u32 = 3;
const VOLUME_SETTLED: u32 = 4;
const JUMP_SETTLED: u32 = 5;

enum Msg {
    /// From the Soloist with this number.
    Spotify(u32, Box<State>),
    Program(Option<media::State>),
    OutputChanged,
    /// The old Soloist is gone, so a new one can start.
    Stopped,
    KeySaved(std::result::Result<(), String>),
    Library(News),
}

struct Panel {
    surface: Surface,
    monitor: Monitor,
    tab: Tab,
    scroll: f32,
    cover: Cover,
}

/// The current cover as it is drawn, and what it was made from.
#[derive(Default)]
struct Cover(Option<(Arc<Image>, Bitmap)>);

/// The widget on the desktop.
#[derive(Default)]
struct Desk {
    /// Of its monitor. `None` while nobody sees it.
    scale: Option<f32>,
    cover: Cover,
    /// As it was last shown.
    shown: Option<(widget::View, Option<Arc<Image>>)>,
}

struct Music {
    ctx: Ctx,
    settings: fn(&str) -> Settings,
    soloist: Option<Soloist>,
    /// Counts how often Soloist was started, to tell late news from the one before.
    run: u32,
    /// While the old one ends.
    stopping: bool,
    executable: String,
    /// What Soloist is told to call this PC.
    name: String,
    spotify: Spotify,
    media: Option<media::Media>,
    program: Option<media::State>,
    _audio: Option<audio::Audio>,
    choice: Choice,
    library: Library,
    /// What was last broadcast.
    told: Option<Option<Playing>>,
    /// The small cover, and what it was made from.
    small: Option<(Arc<Image>, Arc<Image>)>,
    panel: Option<Panel>,
    desk: Desk,
    form: Form,
    page_open: bool,
}

pub fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
    load_with(ctx, Settings::new)
}

/// For runs on a PC in use, which keep away from the user's own Soloist.
#[doc(hidden)]
pub fn load_with(ctx: &Ctx, settings: fn(&str) -> Settings) -> Result<Box<dyn Module>> {
    let post = ctx.poster();
    let media = media::Media::start(post.callback(Msg::Program)).inspect_err(|e| log!("no media controls: {e}")).ok();
    // The volume changes far more often than the device, and is nothing to wake up for.
    let (output, post) = (Mutex::new(Output::default()), ctx.poster());
    let watch = audio::Audio::start(Arc::new(move |state| {
        if output.lock().unwrap_or_else(|e| e.into_inner()).changed(&state) {
            post.send(Msg::OutputChanged);
        }
    }));
    let executable = ctx.config().music.soloist.clone();
    let mut music = Music {
        ctx: ctx.clone(),
        settings,
        soloist: None,
        run: 0,
        stopping: false,
        form: Form::new(&executable, &ctx.config().music.client_id),
        executable,
        name: String::new(),
        spotify: Spotify::default(),
        media,
        program: None,
        _audio: watch.inspect_err(|e| log!("cannot watch the output device: {e}")).ok(),
        choice: Choice::default(),
        library: Library::default(),
        told: None,
        small: None,
        panel: None,
        desk: Desk::default(),
        page_open: false,
    };
    music.start();
    music.follow_client_id();
    music.show_page();
    music.show_widget();
    Ok(Box::new(music))
}

impl Drop for Music {
    fn drop(&mut self) {
        self.library.give_up();
        self.ctx.broadcast(System::Playing(None));
    }
}

impl Module for Music {
    fn event(&mut self, event: Event) {
        match event {
            Event::Message(m) => {
                if let Ok(m) = m.downcast::<Msg>() {
                    self.message(*m);
                }
            }
            Event::Surface(id, input) => {
                // A player that was just closed may still have events waiting.
                if self.panel.as_ref().is_some_and(|p| p.surface.id() == id) {
                    self.input(input);
                }
            }
            Event::Timer(id) => self.timer(id),
            Event::Page(PAGE, input) => self.page_input(input),
            Event::Widget(PAGE, input) => self.widget_input(input),
            Event::System(System::DisplayChanged) => self.close(),
            Event::System(System::ConfigChanged) => self.follow_config(),
            Event::System(System::Resumed) => {
                if self.spotify.state().link != Link::On {
                    self.retry();
                }
            }
            // A bar that was just loaded has not heard it yet.
            Event::System(System::ModulesChanged) => {
                if let Some(playing) = &self.told {
                    self.ctx.broadcast(System::Playing(playing.clone()));
                }
            }
            _ => {}
        }
    }

    fn action(&mut self, action: Action) -> bool {
        match action {
            Action::Player if self.panel.is_some() => self.close(),
            Action::Player => self.open(),
            Action::PlayPause => self.toggle(),
            Action::NextTrack => self.next(),
            _ => return false,
        }
        true
    }
}

// Soloist, and what is known.
impl Music {
    fn start(&mut self) {
        self.run += 1;
        let run = self.run;
        let on_change = self.ctx.poster().callback(move |state| Msg::Spotify(run, Box::new(state)));
        let settings = (self.settings)(&self.executable);
        self.name = settings.device.clone();
        match Soloist::start(settings, on_change) {
            Ok(soloist) => self.soloist = Some(soloist),
            Err(e) => {
                log!("no Soloist: {e}");
                self.spotify.report(State { link: Link::Failed(e.to_string()), ..Default::default() });
            }
        }
    }

    /// With another path, the Soloist that runs has to go first: there can be only one. That may take a second.
    fn follow_config(&mut self) {
        self.follow_client_id();
        let executable = self.ctx.config().music.soloist.clone();
        if executable == self.executable {
            return;
        }
        self.executable = executable;
        if !self.page_open {
            self.form.reset(&self.executable, self.library.client_id());
        }
        if self.stopping {
            return;
        }
        self.run += 1;
        self.spotify = Spotify::default();
        self.stopping = true;
        let old = self.soloist.take();
        self.ctx.worker(move || {
            let _ends = old;
            Msg::Stopped
        });
        self.changed();
    }

    fn retry(&mut self) {
        match &self.soloist {
            Some(soloist) => soloist.retry(),
            None if !self.stopping => self.start(),
            None => {}
        }
    }

    fn message(&mut self, message: Msg) {
        match message {
            Msg::Spotify(run, state) if run == self.run => {
                self.spotify.report(*state);
                self.changed();
            }
            Msg::Spotify(..) => {}
            Msg::Program(state) => {
                self.program = state;
                self.changed();
            }
            Msg::OutputChanged => {
                if let Some(soloist) = &self.soloist {
                    soloist.output_changed();
                }
            }
            Msg::Stopped => {
                self.stopping = false;
                self.start();
                self.changed();
            }
            Msg::KeySaved(result) => {
                if result.is_ok() {
                    self.retry();
                }
                self.form.busy = false;
                self.form.result = Some(result);
                self.show_page();
            }
            Msg::Library(news) => self.news(news),
        }
    }

    /// After anything that plays, or could, has changed.
    fn changed(&mut self) {
        let program = match &self.program {
            Some(program) if program.playing => Activity::Playing,
            Some(_) => Activity::Paused,
            None => Activity::Nothing,
        };
        self.choice.update(self.spotify.activity(), program, self.panel.is_some());
        self.tell();
        self.look_at_library(false);
        self.draw();
        if self.page_open {
            self.show_page();
        }
    }

    /// The full cover of what is shown.
    fn cover(&self) -> Option<&Arc<Image>> {
        match self.choice.now()? {
            Source::Spotify => self.spotify.state().cover.as_ref(),
            Source::Program => self.program.as_ref()?.cover.as_ref(),
        }
    }

    /// Tells the other modules what plays, if that is news.
    fn tell(&mut self) {
        let cover = self.cover().cloned();
        if self.small.as_ref().map(|s| &s.0).zip(cover.as_ref()).is_none_or(|(old, new)| !Arc::ptr_eq(old, new)) {
            self.small = cover.and_then(|c| Some((c.clone(), Arc::new(c.square().fit(SMALL_COVER)?))));
        }
        let cover = self.small.as_ref().map(|s| s.1.clone());
        let playing = self.choice.now().and_then(|source| match source {
            Source::Spotify => {
                let track = &self.spotify.state().playback.track;
                let (title, artist) = (track.title.clone(), track.artist.clone());
                Some(Playing { title, artist, playing: self.spotify.plays_here(), cover })
            }
            Source::Program => {
                let media::State { title, artist, playing, .. } = self.program.clone()?;
                Some(Playing { title, artist, playing, cover })
            }
        });
        if self.told.as_ref() != Some(&playing) {
            self.told = Some(playing.clone());
            self.ctx.broadcast(System::Playing(playing));
        }
    }

    fn send(&self, commands: impl IntoIterator<Item = Command>) {
        if let Some(soloist) = &self.soloist {
            commands.into_iter().for_each(|command| soloist.send(command));
        }
    }

    fn toggle(&mut self) {
        match (self.choice.now(), &self.media) {
            (Some(Source::Spotify), _) => self.send(self.spotify.toggle()),
            (Some(Source::Program), Some(media)) => media.toggle(),
            _ => {}
        }
    }

    fn next(&self) {
        match (self.choice.now(), &self.media) {
            (Some(Source::Spotify), _) if self.spotify.can(Can::Next) => self.send([Command::Next]),
            (Some(Source::Program), Some(media)) => media.next(),
            _ => {}
        }
    }
}

// The player.
impl Music {
    fn open(&mut self) {
        let Some(monitor) = at_cursor() else { return };
        match self.ctx.surface(Kind::Panel, place(&monitor, player::HEIGHT), &monitor) {
            Ok(surface) => {
                self.panel = Some(Panel { surface, monitor, tab: Tab::Playing, scroll: 0.0, cover: Cover::default() });
                self.look_at_library(true);
                self.draw();
            }
            Err(e) => log!("no player: {e}"),
        }
    }

    fn close(&mut self) {
        // What the seek bar shows is what the user wanted, also when the player is closed right after.
        self.send_seek();
        self.panel = None;
        self.library.close();
        self.ctx.cancel(TICK);
        self.changed();
    }

    /// The player and the widget. The timer only runs while one of them shows a seek bar that moves.
    fn draw(&mut self) {
        let player_moves = self.draw_panel();
        let widget_moves = self.show_widget();
        match player_moves || widget_moves {
            true => self.ctx.once(TICK, Duration::from_secs(1)),
            false => self.ctx.cancel(TICK),
        }
    }

    /// Whether the seek bar moves on.
    fn draw_panel(&mut self) -> bool {
        if self.panel.is_none() {
            return false;
        }
        let (cover, device, tabs) = (self.cover().cloned(), self.device(), self.has_tabs());
        let can_play = self.can_start();
        let error = self.library.error.clone().or_else(|| self.spotify.state().error.clone());
        let end = playlists::max_scroll(&self.library.shown(), error.is_some());
        let far = self.library.scroll();
        *far = far.clamp(0.0, end).round();
        let far = *far;
        if self.panel.as_ref().is_some_and(|p| tabs && p.tab == Tab::Playlists) {
            self.load_more();
        }
        let Some(panel) = &mut self.panel else { return false };
        panel.cover.follow(cover, player::COVER, player::COVER_RADIUS, panel.monitor.scale);
        let Panel { surface, monitor, tab, scroll, cover } = panel;
        let cover = cover.bitmap();
        let state = self.spotify.state();
        let playback = &state.playback;
        *scroll = scroll.clamp(0.0, player::max_scroll(playback.queue.len(), state.error.is_some())).round();
        let mut moves = false;
        let tab = if tabs { *tab } else { Tab::Playing };
        let view = match (self.choice.now(), &self.program) {
            _ if tab == Tab::Playlists => player::View::Playlists(playlists::View {
                shown: self.library.shown(),
                can_play,
                can_enqueue: can_play && playback.is_active,
                now: &playback.track.uri,
                error: error.as_deref(),
                scroll: far,
            }),
            (source, _) if source == Some(Source::Spotify) || tab == Tab::Next => {
                moves = tab == Tab::Playing && state.link == Link::On && playback.status == Status::Playing;
                player::View::Spotify(player::Spotify {
                    tab,
                    playback,
                    live: state.link == Link::On,
                    plays_here: self.spotify.plays_here(),
                    can_toggle: self.spotify.can_toggle(),
                    can_jump: self.spotify.can_jump(),
                    target: self.spotify.target(),
                    cover,
                    liked: self.library.heart(&playback.track.uri),
                    position_ms: self.spotify.position(now_ms()),
                    volume: self.spotify.volume(),
                    error: error.as_deref(),
                    scroll: *scroll,
                })
            }
            (Some(Source::Program), Some(program)) => player::View::Program(player::Program {
                tabs,
                title: &program.title,
                artist: &program.artist,
                app: &program.app,
                cover,
                playing: program.playing,
                can_previous: program.can_prev,
                can_next: program.can_next,
                spotify: self.spotify.can_toggle().then_some(&playback.track).filter(|t| !t.title.is_empty()),
            }),
            _ if tabs => player::View::Idle(Note::about(&state.link, true, &device)),
            _ => player::View::Note(Note::about(&state.link, playback.logged_in, &device)),
        };
        surface.set_rect(place(monitor, player::height(&view)));
        surface.draw(|c| player::paint(&view, c));
        moves
    }

    fn timer(&mut self, id: u32) {
        match id {
            TICK => {}
            SEND_SEEK => self.send_seek(),
            SEEK_SETTLED => self.spotify.settle_seek(),
            VOLUME_SETTLED => self.spotify.settle_volume(),
            JUMP_SETTLED => self.spotify.give_up_jump(),
            library::SIGN_IN_OVER => {
                self.library.give_up();
                self.show_page();
            }
            _ => return,
        }
        self.draw();
    }

    /// Whether there is more to see than what plays.
    fn has_tabs(&self) -> bool {
        self.showing_spotify() || self.can_start()
    }

    fn showing_spotify(&self) -> bool {
        self.choice.now() == Some(Source::Spotify)
    }

    fn input(&mut self, input: Input) {
        match input {
            Input::Blur | Input::Key { vk: 0x1B, .. } => return self.close(),
            Input::Key { vk, .. } => self.key(vk),
            Input::Wheel { delta, .. } => self.wheel(delta),
            Input::Down { id: Some(id @ (player::SEEK | player::VOLUME)), button: Button::Left, x, .. }
            | Input::Drag { id: id @ (player::SEEK | player::VOLUME), x, .. } => {
                if let Some(track) = self.panel.as_ref().and_then(|p| p.surface.area(id)) {
                    self.slide(id, track, x);
                }
            }
            Input::Click { id, button: Button::Left, .. } => self.click(id),
            Input::Hover(_) | Input::Down { .. } => {}
            _ => return,
        }
        self.draw();
    }

    fn key(&mut self, vk: u16) {
        const BACKSPACE: u16 = 0x08;
        const SPACE: u16 = 0x20;
        const PAGE_UP: u16 = 0x21;
        const PAGE_DOWN: u16 = 0x22;
        const LEFT: u16 = 0x25;
        const UP: u16 = 0x26;
        const RIGHT: u16 = 0x27;
        const DOWN: u16 = 0x28;
        match vk {
            SPACE => self.toggle(),
            BACKSPACE => _ = self.library.back(),
            LEFT | RIGHT => {
                let Some(now) = self.panel.as_ref().map(|p| p.tab) else { return };
                if vk == RIGHT {
                    self.turn_to(Tab::ALL[(now as usize + 1).min(2)]);
                } else if now != Tab::Playlists || !self.library.back() {
                    self.turn_to(Tab::ALL[(now as usize).saturating_sub(1)]);
                }
            }
            UP => self.scroll(-player::ROW),
            DOWN => self.scroll(player::ROW),
            PAGE_UP => self.scroll(-4.0 * player::ROW),
            PAGE_DOWN => self.scroll(4.0 * player::ROW),
            _ => {}
        }
    }

    fn turn_to(&mut self, tab: Tab) {
        if let Some(panel) = &mut self.panel
            && panel.tab != tab
        {
            (panel.tab, panel.scroll) = (tab, 0.0);
            self.look_at_library(tab == Tab::Playlists);
        }
    }

    fn scroll(&mut self, by: f32) {
        match &mut self.panel {
            Some(panel) if panel.tab == Tab::Next => panel.scroll += by,
            Some(panel) if panel.tab == Tab::Playlists => *self.library.scroll() += by,
            _ => {}
        }
    }

    /// Down goes to the queue and through it. Up goes back to its top, and from there to what is playing.
    fn wheel(&mut self, delta: f32) {
        let Some(panel) = &self.panel else { return };
        match panel.tab {
            Tab::Playlists => self.scroll(-2.0 * delta * player::ROW),
            _ if !self.showing_spotify() => {}
            Tab::Playing if delta < 0.0 => self.turn_to(Tab::Next),
            Tab::Next if delta > 0.0 && panel.scroll <= 0.0 => self.turn_to(Tab::Playing),
            _ => self.scroll(-delta * player::ROW),
        }
    }

    /// The slider that lies at `track` was pressed at `x`, or dragged there.
    fn slide(&mut self, id: Id, track: Rect, x: f32) {
        let value = Canvas::slider_value(track, x);
        if id == player::VOLUME {
            let command = self.spotify.set_volume((value * 100.0).round() as u8);
            self.set_volume(command);
        } else if self.spotify.seek(value) {
            // Soloist hears about it once the pointer rests: every jump interrupts the music.
            self.ctx.once(SEND_SEEK, Duration::from_millis(150));
        }
    }

    fn send_seek(&mut self) {
        if let Some(command) = self.spotify.send_seek(now_ms()) {
            self.send([command]);
            self.ctx.cancel(SEND_SEEK);
            self.ctx.once(SEEK_SETTLED, Duration::from_millis(1500));
        }
    }

    fn set_volume(&mut self, command: Option<Command>) {
        self.send(command);
        self.ctx.once(VOLUME_SETTLED, Duration::from_secs(1));
    }

    fn click(&mut self, id: Id) {
        const TAB_NEXT: Id = player::TAB + 1;
        const TAB_PLAYLISTS: Id = player::TAB + 2;
        match id {
            player::TAB => return self.turn_to(Tab::Playing),
            TAB_NEXT => return self.turn_to(Tab::Next),
            TAB_PLAYLISTS => return self.turn_to(Tab::Playlists),
            playlists::BACK => _ = self.library.back(),
            playlists::PLAY => return self.play_list(false),
            playlists::SHUFFLE => return self.play_list(true),
            playlists::LIST..playlists::SONG => return self.open_list((id - playlists::LIST) as usize),
            playlists::SONG..playlists::ENQUEUE => return self.play_song((id - playlists::SONG) as usize),
            playlists::ENQUEUE.. => return self.enqueue((id - playlists::ENQUEUE) as usize),
            player::QUEUE.. => return self.jump((id - player::QUEUE) as usize),
            player::TOGGLE => return self.toggle(),
            player::NEXT => return self.next(),
            // The overlay takes the keyboard, and that closes the player.
            player::RESUME => return self.send(self.spotify.toggle()),
            player::SETTINGS => return self.ctx.act(Action::Page(PAGE)),
            _ => {}
        }
        if !self.showing_spotify() {
            if let (player::PREVIOUS, Some(media)) = (id, &self.media) {
                media.prev();
            }
            return;
        }
        match id {
            player::PREVIOUS if self.spotify.can(Can::Previous) => self.send([Command::Previous]),
            player::SHUFFLE => self.send(self.spotify.shuffle()),
            player::REPEAT => self.send(self.spotify.repeat()),
            player::MUTE => {
                let command = self.spotify.mute();
                self.set_volume(command);
            }
            player::LIKE => self.like(),
            _ => {}
        }
    }

    fn jump(&mut self, index: usize) {
        if let Some(command) = self.spotify.jump(index) {
            self.send([command]);
            self.ctx.once(JUMP_SETTLED, Duration::from_secs(3));
        }
    }
}

// The widget.
impl Music {
    fn widget_input(&mut self, input: WidgetInput) {
        match input {
            WidgetInput::Shown { scale } => self.desk = Desk { scale: Some(scale), ..Desk::default() },
            // Shown once more, so that the cover does not stay in what `cc-widgets` holds.
            WidgetInput::Hidden => self.desk = Desk::default(),
            WidgetInput::Input(
                Input::Down { id: Some(player::SEEK), button: Button::Left, x, .. }
                | Input::Drag { id: player::SEEK, x, .. },
            ) => {
                if self.showing_spotify() {
                    let duration = self.spotify.state().playback.track.duration_ms;
                    self.slide(player::SEEK, widget::seek_area(duration), x);
                }
            }
            WidgetInput::Input(Input::Click { id: widget::PLAYER, button: Button::Left, .. }) => {
                self.ctx.act(Action::Player);
            }
            WidgetInput::Input(Input::Click { id, button: Button::Left, .. }) => self.click(id),
            WidgetInput::Input(_) => return,
        }
        self.draw();
    }

    fn widget_view(&self) -> widget::View {
        let state = self.spotify.state();
        let playback = &state.playback;
        match (self.choice.now(), &self.program) {
            (Some(Source::Spotify), _) => widget::View::Song(widget::Song {
                title: playback.track.title.clone(),
                artist: playback.track.artist.clone(),
                from: widget::From::Spotify {
                    // Nothing else is worth drawing it again for.
                    position_ms: self.spotify.position(now_ms()) / 500 * 500,
                    duration_ms: playback.track.duration_ms,
                    can_seek: self.spotify.can(Can::Seek) && playback.track.duration_ms > 0,
                },
                playing: self.spotify.plays_here(),
                can_toggle: self.spotify.can_toggle(),
                can_previous: self.spotify.can(Can::Previous),
                can_next: self.spotify.can(Can::Next),
                error: state.error.clone(),
            }),
            (Some(Source::Program), Some(program)) => widget::View::Song(widget::Song {
                title: program.title.clone(),
                artist: program.artist.clone(),
                from: widget::From::Program(program.app.clone()),
                playing: program.playing,
                can_toggle: true,
                can_previous: program.can_prev,
                can_next: program.can_next,
                error: None,
            }),
            _ => widget::View::Note(Note::about(&state.link, playback.logged_in, &self.device())),
        }
    }

    /// Whether the seek bar moves on. While nobody sees the widget, it only has to be there for `cc-widgets` to find.
    fn show_widget(&mut self) -> bool {
        if self.desk.scale.is_none() && self.desk.shown.is_some() {
            return false;
        }
        let view = self.widget_view();
        let image = self.cover().cloned().filter(|_| self.desk.scale.is_some());
        let same = |old: &Option<Arc<Image>>| old.as_ref().map(Arc::as_ptr) == image.as_ref().map(Arc::as_ptr);
        if !self.desk.shown.as_ref().is_some_and(|(old, cover)| *old == view && same(cover)) {
            let scale = self.desk.scale.unwrap_or(1.0);
            self.desk.cover.follow(image.clone(), widget::COVER, widget::COVER_RADIUS, scale);
            self.desk.shown = Some((view.clone(), image));
            let cover = self.desk.cover.bitmap().cloned();
            self.ctx.show_widget(Widget {
                id: PAGE,
                name: "Spotify",
                about: "what is playing",
                size: widget::SIZE,
                paint: Rc::new(move |c| widget::paint(&view, cover.as_ref(), c)),
            });
        }
        let state = self.spotify.state();
        let moves = state.link == Link::On && state.playback.status == Status::Playing;
        self.desk.scale.is_some() && self.showing_spotify() && moves
    }
}

impl Cover {
    fn bitmap(&self) -> Option<&Bitmap> {
        self.0.as_ref().map(|c| &c.1)
    }

    /// Makes the cover as large as it is drawn, unless that was done already.
    fn follow(&mut self, cover: Option<Arc<Image>>, side: f32, radius: f32, scale: f32) {
        if let (Some(new), Some((old, _))) = (&cover, &self.0)
            && Arc::ptr_eq(new, old)
        {
            return;
        }
        self.0 = cover.and_then(|image| {
            let bitmap = draw_cover(&image, side, radius, scale)?;
            Some((image, bitmap))
        });
    }
}

/// `side` and `radius` are logical pixels.
#[doc(hidden)]
pub fn draw_cover(image: &Image, side: f32, radius: f32, scale: f32) -> Option<Bitmap> {
    let mut image = image.square().fit((side * scale).round() as u32)?;
    image.round(radius * scale);
    Bitmap::new(&image).ok()
}

// The page in the overlay.
impl Music {
    /// What Spotify calls this PC.
    fn device(&self) -> String {
        let name = &self.spotify.state().playback.device_name;
        if name.is_empty() { self.name.clone() } else { name.clone() }
    }

    fn show_page(&self) {
        let state = self.spotify.state();
        let player = match (self.choice.now(), &self.program) {
            (Some(Source::Program), Some(program)) => program.app.clone(),
            (Some(Source::Spotify), _) if !state.playback.is_active && state.playback.status == Status::Playing => {
                "Spotify, on another device".into()
            }
            (Some(Source::Spotify), _) if self.spotify.plays_here() => "Spotify, on this PC".into(),
            (Some(Source::Spotify), _) => "Spotify, paused".into(),
            _ => "Nothing".into(),
        };
        let info = Info {
            link: state.link.clone(),
            logged_in: state.playback.logged_in,
            player,
            device: self.device(),
            signed_in: self.library.signed_in(),
        };
        let view = page::View { info, form: self.form.clone() };
        self.ctx.show_page(Page {
            id: PAGE,
            section: Section::Program,
            title: "Music".into(),
            icon: PageIcon::Glyph('\u{f001}'),
            mark: None,
            keeps_esc: false,
            paint: Rc::new(move |c| page::paint(&view, c)),
        });
    }

    fn page_input(&mut self, input: PageInput) {
        match input {
            PageInput::Opened => self.page_open = true,
            PageInput::Closed => {
                self.page_open = false;
                self.form.reset(&self.executable, self.library.client_id());
            }
            PageInput::Input(input) => match self.form.input(&input) {
                Some(Wish::Path(path)) if path != self.executable => {
                    self.ctx.update_config(|c| c.music.soloist = path);
                }
                Some(Wish::Path(_) | Wish::Retry) => self.retry(),
                Some(Wish::SignIn(client_id)) => self.sign_in(client_id),
                Some(Wish::SignOut) => self.sign_out(),
                Some(Wish::GiveUp) => self.library.give_up(),
                Some(Wish::Key(key)) => {
                    let settings = (self.settings)(&self.executable);
                    self.ctx.worker(move || Msg::KeySaved(cc_soloist::set_up_key(&settings, &key)));
                }
                None => {}
            },
        }
        self.show_page();
    }
}

/// At the left, under the pill that shows what is playing.
fn place(monitor: &Monitor, height: f32) -> PxRect {
    let px = |v: f32| (v * monitor.scale).round() as i32;
    let (work, w, h) = (monitor.work, px(player::WIDTH), px(height));
    PxRect::new(work.x + px(GAP_X), work.y + px(GAP_Y), w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_player_hangs_under_the_left_of_the_bar() {
        let rect = PxRect::new(-1080, 0, 1080, 1920);
        let work = PxRect::new(-1080, 46, 1080, 1826);
        let mut monitor = Monitor { handle: 0, rect, work, scale: 1.0, primary: false };
        assert_eq!(place(&monitor, 306.0), PxRect::new(-1068, 52, 372, 306));
        monitor.scale = 1.5;
        assert_eq!(place(&monitor, 306.0), PxRect::new(-1062, 55, 558, 459));
    }
}
