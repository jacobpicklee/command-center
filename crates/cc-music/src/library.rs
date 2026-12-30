//! The user's playlists and liked songs: what is known of them, and asking Spotify for the rest. It is asked only
//! while the player is open, and to sign in.

use crate::page::SignedIn;
use crate::player::Tab;
use crate::playlists::{self, One, Shown};
use crate::{Msg, Music};
use cc_core::log;
use cc_soloist::{Command, Link};
use cc_spotify::{Account, Error, Playlist, Result, SignIn, Song, Songs, Source, Stop};
use std::sync::Arc;
use std::time::Duration;

/// Timer: nobody has signed in for a while.
pub const SIGN_IN_OVER: u32 = 6;

/// Answers. The number tells late ones from those for what is shown now.
pub enum News {
    Kept(u32, Option<Arc<Account>>),
    SignedIn(u32, Result<Arc<Account>>),
    Forgotten,
    Lists(u32, Result<Vec<Playlist>>),
    Songs(u32, Result<Songs>),
    Started(u32, Result<()>),
    /// Whether the song with this address is liked.
    Likes(String, Result<bool>),
    /// It should be liked now, or no longer.
    Liked(String, bool, Result<()>),
}

#[derive(Default)]
pub struct Library {
    client_id: String,
    account: Option<Arc<Account>>,
    /// Counts the accounts.
    run: u32,
    /// The browser is open.
    signing: Option<Stop>,
    /// Why signing in did not work.
    trouble: Option<String>,
    lists: Option<Vec<Playlist>>,
    loading: bool,
    scroll: f32,
    open: Option<Open>,
    /// Counts the lists that were opened.
    opened: u32,
    pub error: Option<String>,
    /// The song it was last asked for, and the answer.
    heart: Option<(String, Option<bool>)>,
}

struct Open {
    source: Source,
    name: String,
    songs: Vec<Song>,
    total: Option<usize>,
    loading: bool,
    /// Asking did not work, so it is not asked again and again.
    failed: bool,
    starting: Option<usize>,
    enqueued: Option<usize>,
    scroll: f32,
}

impl Library {
    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    pub fn signed_in(&self) -> SignedIn {
        match (&self.signing, &self.account) {
            (Some(_), _) => SignedIn::Waiting,
            (None, Some(_)) => SignedIn::Yes,
            (None, None) => SignedIn::No(self.trouble.clone()),
        }
    }

    pub fn heart(&self, uri: &str) -> Option<bool> {
        self.heart.as_ref().filter(|h| h.0 == uri)?.1
    }

    pub fn scroll(&mut self) -> &mut f32 {
        self.open.as_mut().map_or(&mut self.scroll, |open| &mut open.scroll)
    }

    pub fn shown(&self) -> Shown<'_> {
        match (&self.account, &self.open, &self.lists) {
            (None, ..) => Shown::SignedOut,
            (_, Some(open), _) => Shown::One(One {
                name: &open.name,
                songs: &open.songs,
                total: open.total,
                loading: open.loading,
                whole: open.source != Source::Liked,
                starting: open.starting,
                enqueued: open.enqueued,
            }),
            (_, _, Some(lists)) => Shown::All(lists),
            _ => Shown::Nothing { loading: self.loading },
        }
    }

    /// Back to all lists. False if they are shown already.
    pub fn back(&mut self) -> bool {
        self.error = None;
        self.open.take().is_some()
    }

    /// The player was closed. The names of the lists are little and stay, the songs do not.
    pub fn close(&mut self) {
        self.back();
        self.scroll = 0.0;
        self.heart = None;
    }

    pub fn give_up(&mut self) {
        if let Some(signing) = self.signing.take() {
            signing.stop();
        }
    }

    /// Everything about the account there was is gone.
    fn change(&mut self, account: Option<Arc<Account>>) {
        *self = Library {
            client_id: std::mem::take(&mut self.client_id),
            run: self.run + 1,
            opened: self.opened + 1,
            account,
            ..Default::default()
        };
    }

    fn failed(&mut self, error: Error) {
        if error == Error::SignedOut {
            self.change(None);
            self.trouble = Some(error.to_string());
        }
        self.error = Some(error.to_string());
    }

    fn songs(&mut self, songs: Result<Songs>) {
        let Some(open) = &mut self.open else { return };
        open.loading = false;
        match songs {
            Ok(more) => {
                // An empty answer is the end, whatever the total says.
                let end = more.songs.is_empty();
                open.songs.extend(more.songs);
                open.songs.truncate(playlists::MOST);
                open.total = Some(if end { open.songs.len() } else { more.total });
            }
            Err(e) => {
                open.failed = true;
                // Spotify keeps the songs of its own playlists to itself.
                let closed = matches!(e, Error::Refused(403 | 404, _)) && open.source != Source::Liked;
                match closed {
                    true => {
                        self.error =
                            Some("Spotify does not say what is in this playlist, but you can still play it.".into())
                    }
                    false => self.failed(e),
                }
            }
        }
    }

    /// Where to go on loading, if that is due.
    fn wants_more(&mut self) -> Option<(Source, usize)> {
        let open = self.open.as_mut()?;
        let loaded = open.songs.len();
        let all = open.total.is_some_and(|total| loaded >= total.min(playlists::MOST));
        if open.loading || open.failed || all || !playlists::near_end(loaded, open.scroll) {
            return None;
        }
        open.loading = true;
        Some((open.source.clone(), loaded))
    }
}

impl Music {
    /// Looks who signed in before.
    pub(crate) fn follow_client_id(&mut self) {
        let client_id = self.ctx.config().music.client_id.clone();
        if client_id == self.library.client_id {
            return;
        }
        self.library.give_up();
        self.library.change(None);
        self.library.client_id = client_id.clone();
        let run = self.library.run;
        self.ctx.worker(move || Msg::Library(News::Kept(run, Account::kept(&client_id).map(Arc::new))));
    }

    pub(crate) fn sign_in(&mut self, client_id: String) {
        self.library.give_up();
        self.library.change(None);
        self.library.client_id = client_id.clone();
        let begun = SignIn::new(&client_id).and_then(|sign_in| Ok((sign_in.url()?, sign_in)));
        let (url, sign_in) = match begun {
            Ok(begun) => begun,
            Err(e) => return self.library.trouble = Some(e.to_string()),
        };
        self.ctx.update_config(|c| c.music.client_id = client_id);
        self.library.signing = Some(sign_in.stop());
        let run = self.library.run;
        self.ctx.worker(move || Msg::Library(News::SignedIn(run, sign_in.finish().map(Arc::new))));
        self.ctx.once(SIGN_IN_OVER, Duration::from_secs(300));
        if let Err(e) = cc_apps::open(&url, "", false) {
            log!("no browser: {e}");
            self.library.give_up();
            self.library.trouble = Some("The browser did not open".into());
        }
    }

    pub(crate) fn sign_out(&mut self) {
        if let Some(account) = self.library.account.take() {
            self.library.change(None);
            self.ctx.worker(move || {
                account.forget();
                Msg::Library(News::Forgotten)
            });
        }
    }

    /// The player was opened, or another tab or song came.
    pub(crate) fn look_at_library(&mut self, fresh: bool) {
        let Some(panel) = &self.panel else { return };
        let playlists = panel.tab == Tab::Playlists;
        let Some(account) = self.library.account.clone() else { return };
        if playlists && !self.library.loading && (fresh || self.library.lists.is_none() && self.library.error.is_none())
        {
            self.library.loading = true;
            let (run, account) = (self.library.run, account.clone());
            self.ctx.worker(move || Msg::Library(News::Lists(run, account.playlists())));
        }
        let uri = self.spotify.state().playback.track.uri.clone();
        let known = self.library.heart.as_ref().is_some_and(|h| h.0 == uri);
        if panel.tab == Tab::Playing && self.showing_spotify() && uri.starts_with("spotify:track:") && !known {
            self.library.heart = Some((uri.clone(), None));
            self.ctx.worker(move || {
                let likes = account.likes(&uri);
                Msg::Library(News::Likes(uri, likes))
            });
        }
    }

    pub(crate) fn news(&mut self, news: News) {
        let library = &mut self.library;
        match news {
            News::Kept(run, account) if run == library.run && library.account.is_none() => library.account = account,
            News::SignedIn(run, result) if run == library.run => {
                self.ctx.cancel(SIGN_IN_OVER);
                library.signing = None;
                match result {
                    Ok(account) => library.change(Some(account)),
                    Err(Error::Cancelled) => {}
                    Err(e) => library.trouble = Some(e.to_string()),
                }
            }
            News::Lists(run, lists) if run == library.run => {
                library.loading = false;
                match lists {
                    Ok(lists) => {
                        library.lists = Some(lists);
                        if library.open.is_none() {
                            library.error = None;
                        }
                    }
                    Err(e) => library.failed(e),
                }
            }
            News::Songs(opened, songs) if opened == library.opened => library.songs(songs),
            News::Started(opened, result) if opened == library.opened => {
                if let Some(open) = &mut library.open {
                    open.starting = None;
                }
                match result {
                    Ok(()) => library.error = None,
                    Err(e) => library.failed(e),
                }
            }
            News::Likes(uri, result) => match result {
                Ok(likes) => {
                    if let Some(heart) = library.heart.as_mut().filter(|h| h.0 == uri && h.1.is_none()) {
                        heart.1 = Some(likes);
                    }
                }
                Err(Error::SignedOut) => library.failed(Error::SignedOut),
                // The player is fine without a heart.
                Err(e) => log!("no heart: {e}"),
            },
            News::Liked(uri, on, Err(e)) => {
                if let Some(heart) = library.heart.as_mut().filter(|h| h.0 == uri) {
                    heart.1 = Some(!on);
                }
                library.failed(e);
            }
            _ => {}
        }
        self.look_at_library(false);
        self.draw();
        self.show_page();
    }

    /// Songs that are about to be seen.
    pub(crate) fn load_more(&mut self) {
        let Some(account) = self.library.account.clone() else { return };
        if let Some((source, from)) = self.library.wants_more() {
            let opened = self.library.opened;
            self.ctx.worker(move || Msg::Library(News::Songs(opened, account.songs(&source, from))));
        }
    }

    /// The row at `index` of all lists: the liked songs first.
    pub(crate) fn open_list(&mut self, index: usize) {
        let library = &mut self.library;
        let (source, name) = match (index.checked_sub(1), &library.lists) {
            (None, _) => (Source::Liked, playlists::liked()),
            (Some(at), Some(lists)) => match lists.get(at) {
                Some(list) => (Source::Playlist(list.id.clone()), list.name.clone()),
                None => return,
            },
            _ => return,
        };
        library.opened += 1;
        library.error = None;
        library.open = Some(Open {
            source,
            name,
            songs: vec![],
            total: None,
            loading: false,
            failed: false,
            starting: None,
            enqueued: None,
            scroll: 0.0,
        });
    }

    pub(crate) fn can_start(&self) -> bool {
        let state = self.spotify.state();
        state.link == Link::On && state.playback.logged_in
    }

    /// The whole list that is open.
    pub(crate) fn play_list(&mut self, shuffle: bool) {
        let playback = &self.spotify.state().playback;
        let activate = (!playback.is_active).then_some(Command::Activate);
        let order = (playback.shuffle != shuffle).then_some(Command::Shuffle(shuffle));
        let Some(open) = &self.library.open else { return };
        match &open.source {
            _ if !self.can_start() => {}
            Source::Playlist(id) => {
                let start = Command::Start(format!("spotify:playlist:{id}"));
                self.send(activate.into_iter().chain(order).chain([start]));
            }
            Source::Liked if shuffle => self.start_songs(None, |account, device| account.shuffle_liked(device)),
            Source::Liked => {
                if let Some(first) = open.songs.iter().position(|s| !s.uri.is_empty()) {
                    self.send(order);
                    self.play_song(first);
                }
            }
        }
    }

    /// The list that is open, from this song on.
    pub(crate) fn play_song(&mut self, index: usize) {
        let Some(open) = &self.library.open else { return };
        let Some(song) = open.songs.get(index).filter(|s| !s.uri.is_empty() && self.can_start()).cloned() else {
            return;
        };
        let source = open.source.clone();
        self.start_songs(Some(index), move |account, device| account.play(device, &source, index, &song));
    }

    /// Asks Spotify to let Soloist play something. One at a time.
    fn start_songs(&mut self, index: Option<usize>, play: impl FnOnce(&Account, &str) -> Result<()> + Send + 'static) {
        let device = self.device();
        let library = &mut self.library;
        let (Some(open), Some(account)) = (&mut library.open, library.account.clone()) else { return };
        if open.starting.is_some() {
            return;
        }
        open.starting = index;
        let opened = library.opened;
        self.ctx.worker(move || Msg::Library(News::Started(opened, play(&account, &device))));
    }

    pub(crate) fn enqueue(&mut self, index: usize) {
        let Some(open) = &mut self.library.open else { return };
        let Some(song) = open.songs.get(index).filter(|s| !s.uri.is_empty()) else { return };
        let command = Command::Enqueue(song.uri.clone());
        open.enqueued = Some(index);
        self.send([command]);
    }

    /// The heart shows it at once, and goes back if Spotify refuses.
    pub(crate) fn like(&mut self) {
        let uri = &self.spotify.state().playback.track.uri;
        let library = &mut self.library;
        let (Some((of, Some(likes))), Some(account)) = (&mut library.heart, library.account.clone()) else { return };
        if of != uri {
            return;
        }
        *likes = !*likes;
        let (uri, on) = (of.clone(), *likes);
        self.ctx.worker(move || {
            let result = account.like(&uri, on);
            Msg::Library(News::Liked(uri, on, result))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opened(source: Source) -> Library {
        let open = Open {
            source,
            name: "One".into(),
            songs: vec![],
            total: None,
            loading: false,
            failed: false,
            starting: None,
            enqueued: None,
            scroll: 0.0,
        };
        Library { open: Some(open), ..Default::default() }
    }

    fn page(count: usize, total: usize) -> Result<Songs> {
        Ok(Songs { songs: vec![Song::default(); count], total })
    }

    #[test]
    fn songs_are_loaded_as_they_are_scrolled_to() {
        let mut library = opened(Source::Liked);
        assert_eq!(library.wants_more(), Some((Source::Liked, 0)));
        assert_eq!(library.wants_more(), None, "on its way");
        library.songs(page(50, 70));
        assert_eq!(library.wants_more(), None, "far enough");
        *library.scroll() = 1500.0;
        assert_eq!(library.wants_more(), Some((Source::Liked, 50)));
        library.songs(page(20, 70));
        assert_eq!(library.wants_more(), None, "that is all");
    }

    #[test]
    fn a_wrong_total_does_not_ask_for_ever() {
        let mut library = opened(Source::Liked);
        library.wants_more();
        library.songs(page(3, 10));
        assert_eq!(library.wants_more(), Some((Source::Liked, 3)));
        library.songs(page(0, 10));
        assert_eq!(library.wants_more(), None);
    }

    #[test]
    fn a_list_that_cannot_be_read_is_asked_for_once() {
        let mut library = opened(Source::Playlist("a".into()));
        library.wants_more();
        library.songs(Err(Error::Refused(404, String::new())));
        assert!(library.error.as_ref().is_some_and(|e| e.contains("this playlist")));
        assert_eq!(library.wants_more(), None);
        assert!(library.back() && library.error.is_none() && !library.back());
    }

    #[test]
    fn an_ended_sign_in_says_so_on_the_page() {
        let mut library = opened(Source::Liked);
        library.client_id = "id".into();
        library.failed(Error::SignedOut);
        assert!(library.open.is_none() && library.client_id() == "id");
        assert!(matches!(library.signed_in(), SignedIn::No(Some(_))));
    }
}
