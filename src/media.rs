//! What is playing, in whichever app, and the buttons for it.

use crate::{pixels::Image, shell};
use std::{sync::mpsc::{channel, Receiver, Sender}, time::{Duration, Instant}};
use windows::{
    core::Result,
    Foundation::TypedEventHandler,
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as State,
    },
    Storage::Streams::{DataReader, InputStreamOptions},
    Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED},
};

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub back: bool,
    pub next: bool,
    /// The app it plays in, as Windows identifies it.
    pub app: String,
    /// Where it was at `at`, and how long it is. No length for live streams.
    pub position: Duration,
    pub length: Duration,
    pub at: Instant,
}

impl Track {
    pub fn now(&self) -> Duration {
        let on = if self.playing { self.at.elapsed() } else { Duration::ZERO };
        (self.position + on).min(self.length)
    }

    pub fn same_song(&self, o: &Track) -> bool {
        self.title == o.title && self.artist == o.artist && self.app == o.app
    }
}

pub enum News {
    /// What is on now, if anything.
    Track(Option<Track>),
    /// The picture that goes with it.
    Cover(Option<Image>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Button {
    Back,
    Play,
    Next,
}

enum Event {
    Look,
    Press(Button),
}

pub struct Player(Sender<Event>);

impl Player {
    pub fn press(&self, b: Button) {
        let _ = self.0.send(Event::Press(b));
    }
}

/// `tell` is called from another thread, and only when something is different.
pub fn watch(tell: impl Fn(News) + Send + 'static) -> Player {
    let (tx, rx) = channel();
    let player = Player(tx.clone());
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let _ = run(&tx, &rx, tell);
    });
    player
}

fn nudge<S: windows::core::RuntimeType + 'static, A: windows::core::RuntimeType + 'static>(tx: &Sender<Event>) -> TypedEventHandler<S, A> {
    let tx = tx.clone();
    TypedEventHandler::new(move |_, _| {
        let _ = tx.send(Event::Look);
        Ok(())
    })
}

/// The events of one session, for as long as this is kept.
struct Ear(Session, [i64; 3]);

impl Ear {
    fn on(s: &Session, tx: &Sender<Event>) -> Result<Self> {
        Ok(Ear(
            s.clone(),
            [
                s.MediaPropertiesChanged(&nudge(tx))?,
                s.PlaybackInfoChanged(&nudge(tx))?,
                s.TimelinePropertiesChanged(&nudge(tx))?,
            ],
        ))
    }
}

impl Drop for Ear {
    fn drop(&mut self) {
        let _ = self.0.RemoveMediaPropertiesChanged(self.1[0]);
        let _ = self.0.RemovePlaybackInfoChanged(self.1[1]);
        let _ = self.0.RemoveTimelinePropertiesChanged(self.1[2]);
    }
}

fn read(s: &Session) -> Result<Track> {
    let (about, info) = (s.TryGetMediaPropertiesAsync()?.join()?, s.GetPlaybackInfo()?);
    let can = info.Controls()?;
    let line = s.GetTimelineProperties()?;
    let span = |t: windows::Foundation::TimeSpan| Duration::from_micros((t.Duration / 10).max(0) as u64);
    let (start, end) = (span(line.StartTime()?), span(line.EndTime()?));
    Ok(Track {
        title: about.Title()?.to_string(),
        artist: about.Artist()?.to_string(),
        playing: info.PlaybackStatus()? == State::Playing,
        back: can.IsPreviousEnabled()?,
        next: can.IsNextEnabled()?,
        app: s.SourceAppUserModelId()?.to_string(),
        position: span(line.Position()?).saturating_sub(start),
        length: end.saturating_sub(start),
        at: Instant::now(),
    })
}

fn cover(s: &Session) -> Option<Image> {
    let stream = s.TryGetMediaPropertiesAsync().ok()?.join().ok()?.Thumbnail().ok()?.OpenReadAsync().ok()?.join().ok()?;
    let size = u32::try_from(stream.Size().ok()?).ok().filter(|s| (1..8 << 20).contains(s))?;
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    reader.SetInputStreamOptions(InputStreamOptions::None).ok()?;
    let got = reader.LoadAsync(size).ok()?.join().ok()?;
    let mut data = vec![0; got as usize];
    reader.ReadBytes(&mut data).ok()?;
    shell::picture_from(&data)
}

fn run(tx: &Sender<Event>, rx: &Receiver<Event>, tell: impl Fn(News)) -> Result<()> {
    let all = Manager::RequestAsync()?.join()?;
    all.CurrentSessionChanged(&nudge(tx))?;
    let mut ear: Option<Ear> = None;
    let mut last: Option<Track> = None;
    let mut covered: Option<Track> = None;
    let mut tries = 0;
    loop {
        let session = all.GetCurrentSession().ok();
        let same = match (&session, &ear) {
            (Some(s), Some(e)) => *s == e.0,
            (None, None) => true,
            _ => false,
        };
        if !same {
            ear = session.as_ref().and_then(|s| Ear::on(s, tx).ok());
        }
        let now = session.as_ref().and_then(|s| read(s).ok()).filter(|t| !t.title.is_empty());
        let news = match (&now, &last) {
            (Some(a), Some(b)) => {
                // The clock runs by itself. Only jumps are worth telling.
                let jumped = a.now().abs_diff(b.now()) > Duration::from_millis(1500);
                !a.same_song(b) || a.playing != b.playing || a.length != b.length || a.next != b.next || a.back != b.back || jumped
            }
            (None, None) => false,
            _ => true,
        };
        if news {
            tell(News::Track(now.clone()));
            last = now.clone();
        }
        // The picture tends to come a little after the title.
        let new_song = match (&now, &covered) {
            (Some(a), Some(b)) => !a.same_song(b),
            (a, b) => a.is_some() != b.is_some(),
        };
        if new_song {
            covered = now.clone();
            tries = 0;
        }
        if now.is_some() && tries < 6 {
            match session.as_ref().and_then(cover) {
                Some(c) => {
                    tell(News::Cover(Some(c)));
                    tries = 6;
                }
                None => {
                    if tries == 0 {
                        tell(News::Cover(None));
                    }
                    tries += 1;
                }
            }
        }
        let wait = if now.is_some() && tries < 6 { Duration::from_millis(500) } else { Duration::from_secs(3600) };
        let mut event = match rx.recv_timeout(wait) {
            Ok(e) => Some(e),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
            Err(_) => return Ok(()),
        };
        while let Some(e) = event {
            if let (Event::Press(b), Some(s)) = (e, &session) {
                let _ = match b {
                    Button::Back => s.TrySkipPreviousAsync(),
                    Button::Play => s.TryTogglePlayPauseAsync(),
                    Button::Next => s.TrySkipNextAsync(),
                };
            }
            event = rx.try_recv().ok();
        }
    }
}
