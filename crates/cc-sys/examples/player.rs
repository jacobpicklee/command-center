//! Tests `media` against a silent media session of our own. Buttons are only pressed while the followed
//! session is that one, so the user's players are left alone.

use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::Duration;

use cc_sys::media;
use windows::Foundation::TypedEventHandler;
use windows::Media::Playback::MediaPlayer;
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls, SystemMediaTransportControlsButton,
    SystemMediaTransportControlsButtonPressedEventArgs,
};
use windows::core::Result;

const ARTIST: &str = "cc-sys test";

/// Services and the session below work from the multithreaded apartment here, so no message loop is needed.
fn settle() {
    sleep(Duration::from_millis(1500));
}

fn name(smtc: &SystemMediaTransportControls, title: &str, artist: &str) -> Result<()> {
    let display = smtc.DisplayUpdater()?;
    display.SetType(MediaPlaybackType::Music)?;
    let music = display.MusicProperties()?;
    music.SetTitle(&title.into())?;
    music.SetArtist(&artist.into())?;
    display.Update()
}

fn main() -> Result<()> {
    let states = Arc::new(Mutex::new(Vec::<Option<media::State>>::new()));
    let pressed = Arc::new(Mutex::new(Vec::new()));
    let seen = states.clone();
    let media = media::Media::start(Arc::new(move |state| {
        println!("media: {state:?}");
        seen.lock().unwrap().push(state);
    }))?;
    let latest = || states.lock().unwrap().last().cloned().flatten();
    settle();

    let player = MediaPlayer::new()?;
    player.CommandManager()?.SetIsEnabled(false)?;
    let smtc = player.SystemMediaTransportControls()?;
    smtc.SetIsEnabled(true)?;
    smtc.SetIsPlayEnabled(true)?;
    smtc.SetIsPauseEnabled(true)?;
    smtc.SetIsNextEnabled(true)?;
    smtc.SetIsPreviousEnabled(false)?;
    let buttons = pressed.clone();
    smtc.ButtonPressed(&TypedEventHandler::<
        SystemMediaTransportControls,
        SystemMediaTransportControlsButtonPressedEventArgs,
    >::new(move |_, args| {
        buttons.lock().unwrap().push(args.ok()?.Button()?);
        Ok(())
    }))?;

    name(&smtc, "First song", ARTIST)?;
    smtc.SetPlaybackStatus(MediaPlaybackStatus::Playing)?;
    settle();
    let ours = || latest().is_some_and(|s| s.artist == ARTIST);
    println!(
        "new session followed: {}",
        latest().is_some_and(|s| s.title == "First song" && s.playing && s.can_next && !s.can_prev)
    );

    name(&smtc, "Second song", ARTIST)?;
    settle();
    println!("track change seen: {}", latest().is_some_and(|s| s.title == "Second song"));

    if ours() {
        media.next();
        media.toggle();
        settle();
        let got = pressed.lock().unwrap().clone();
        println!(
            "next and toggle arrived: {}",
            got == [SystemMediaTransportControlsButton::Next, SystemMediaTransportControlsButton::Pause]
        );
    } else {
        println!("another session is current; buttons not tested");
    }

    smtc.SetPlaybackStatus(MediaPlaybackStatus::Paused)?;
    settle();
    println!("pause seen: {}", ours() && latest().is_some_and(|s| !s.playing));

    name(&smtc, "", ARTIST)?;
    settle();
    println!("untitled player named after its app: {:?}", latest().map(|s| s.title));

    smtc.SetIsEnabled(false)?;
    player.Close()?;
    settle();
    println!("after closing: {:?}", latest());

    // Dropping while the session is still publishing events must be safe.
    let player = MediaPlayer::new()?;
    let smtc = player.SystemMediaTransportControls()?;
    smtc.SetIsEnabled(true)?;
    name(&smtc, "Third song", ARTIST)?;
    drop(media);
    name(&smtc, "Fourth song", ARTIST)?;
    player.Close()?;
    println!("dropped cleanly");
    Ok(())
}
