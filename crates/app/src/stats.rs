//! Local listening statistics: what was listened to, when and for how long, counted and kept on
//! this computer only (an SQLite file in DeezRust's data folder); nothing is sent anywhere.
//!
//! - [`listening`]: tells plays from skips as the player reports its progress.
//! - [`store`]: the file, its schema and what is read back for a period.
//! - [`recorder`]: the thread that alone touches the file.
//! - [`chart`]: the listening-time chart and the hours heatmap of the « Mes stats » page
//!   ([`crate::pages::stats`]).
pub mod calendar;
pub mod chart;
pub mod listening;
mod recorder;
pub mod store;

pub use calendar::{civil_from_days, weekday};
pub use recorder::{unix_now, Place, Recorder};
pub use store::{Bucket, Period, Report};

use crate::app::{App, Collection, Loadable, Message, ToastKind, TrackSource};
use crate::backend::{is_episode, PlayerEvent};
use crate::pages::settings::SettingsSection;
use crate::route::Route;
use crate::ui::dialog::Dialog;
use iced::Task;
use listening::Listening;
use std::path::PathBuf;

/// The stats file: next to the offline library, in the local (not roaming) data folder.
pub fn file() -> PathBuf {
    let offline = dz_core::paths::offline_dir();
    offline
        .parent()
        .map_or_else(|| PathBuf::from(".deezrust"), PathBuf::from)
        .join(store::FILE_NAME)
}

/// What the app keeps of the stats.
#[derive(Debug)]
pub struct Stats {
    pub recorder: Recorder,
    listening: Listening,
    /// Where the tracks playing now were started from.
    pub source: &'static str,
    /// How much was already heard of the next track announced: it was playing when the app closed.
    pub resumed: Option<u64>,
    pub period: Period,
    pub report: Loadable<Report>,
}

impl Stats {
    /// `persist`: in the stats file; otherwise in memory only (tests).
    pub fn new(persist: bool) -> Self {
        let place = if persist {
            Place::File(file())
        } else {
            Place::Memory
        };
        Self {
            recorder: Recorder::start(place),
            listening: Listening::default(),
            source: "other",
            resumed: None,
            period: Period::default(),
            report: Loadable::Loading,
        }
    }
}

#[derive(Debug, Clone)]
pub enum StatsMsg {
    Period(Period),
    Loaded(Period, Result<Box<Report>, String>),
    /// « Effacer mes statistiques »: asks first.
    AskClear,
    Clear,
    Cleared(Result<(), String>),
    /// « Exporter (CSV) ».
    Export,
    /// Written (true), or the user gave up (false).
    Exported(Result<bool, String>),
    /// Opens Réglages › Confidentialité.
    OpenSettings,
}

/// The name a list of tracks goes by in the stats.
pub fn source_name(source: &TrackSource) -> &'static str {
    match source {
        TrackSource::Album(_) => "album",
        TrackSource::Playlist(_) => "playlist",
        TrackSource::ArtistTop(_) => "artist",
        TrackSource::Podcast(_) => "podcast",
        TrackSource::Favourites => "favourites",
        TrackSource::History => "history",
        TrackSource::Offline => "downloads",
        TrackSource::Search => "search",
        TrackSource::Queue => "queue",
        TrackSource::Stats => "stats",
    }
}

/// The name a collection goes by in the stats: Flow apart from the other mixes.
pub fn collection_name(collection: &Collection) -> &'static str {
    match collection {
        Collection::Album(_) => "album",
        Collection::Playlist(_) => "playlist",
        Collection::Artist(_) => "artist",
        Collection::Mix(id) if *id == dz_deezer::mix::flow_mix().id => "flow",
        Collection::Mix(_) => "mix",
    }
}

impl App {
    /// The player reported something: follows the track for the stats (before the playback
    /// state changes).
    pub fn listen(&mut self, event: &PlayerEvent) {
        if !self.settings.privacy.record_stats {
            self.stats.listening.forget();
            return;
        }
        let now = unix_now();
        let resumed = match event {
            PlayerEvent::TrackChanged(Some(_)) => self.stats.resumed.take(),
            _ => None,
        };
        let listening = &mut self.stats.listening;
        let offline = |id| !self.online || self.downloads.tracks.contains(&id);
        let notes = match event {
            // The same track announced again goes on.
            PlayerEvent::TrackChanged(Some(track)) if listening.track_id() == Some(track.id) => {
                Vec::new()
            }
            PlayerEvent::TrackChanged(Some(track)) if !is_episode(track) => {
                let notes = listening.start(track, self.stats.source, offline(track.id), now);
                listening.goes_on(resumed.unwrap_or(0));
                notes
            }
            PlayerEvent::TrackChanged(_) => listening.finish(),
            PlayerEvent::Playing(playing) => {
                listening.playing(*playing);
                if let Some(id) = listening.track_id().filter(|_| *playing) {
                    listening.begins(offline(id), now);
                }
                Vec::new()
            }
            PlayerEvent::Position {
                position_ms,
                duration_ms,
            } => listening.position(*position_ms, *duration_ms, now),
            _ => Vec::new(),
        };
        for note in notes {
            self.stats.recorder.note(note);
        }
    }

    /// Tracks are about to play from `source` (a name of [`source_name`] or
    /// [`collection_name`]).
    pub fn playing_from(&mut self, source: &'static str) {
        // Moving in the queue keeps where it came from.
        if source != "queue" {
            self.stats.source = source;
        }
    }

    /// Reads the report of the chosen period; what is shown stays meanwhile.
    pub fn load_stats(&mut self) -> Task<Message> {
        if self.stats.report.is_failed() {
            self.stats.report = Loadable::Loading;
        }
        let period = self.stats.period;
        Task::perform(self.stats.recorder.clone().report(period), move |r| {
            Message::Stats(StatsMsg::Loaded(period, r.map(Box::new)))
        })
    }

    pub fn on_stats(&mut self, msg: StatsMsg) -> Task<Message> {
        match msg {
            StatsMsg::Period(period) => {
                self.stats.period = period;
                self.load_stats()
            }
            StatsMsg::Loaded(period, result) => {
                if period == self.stats.period {
                    self.stats.report = match result {
                        Ok(report) => Loadable::Loaded(*report),
                        Err(e) => Loadable::Failed(e),
                    };
                }
                Task::none()
            }
            StatsMsg::AskClear => {
                self.dialog = Some(Dialog::ClearStats);
                Task::none()
            }
            StatsMsg::Clear => {
                self.dialog = None;
                self.stats.listening.forget();
                Task::perform(self.stats.recorder.clone().clear(), |r| {
                    Message::Stats(StatsMsg::Cleared(r))
                })
            }
            StatsMsg::Cleared(result) => match result {
                Ok(()) => {
                    self.toast(ToastKind::Success, self.i18n.t("stats.cleared"));
                    self.load_stats()
                }
                Err(e) => {
                    let text = self.i18n.tf("stats.clear_failed", &[("error", &e)]);
                    self.toast(ToastKind::Error, text);
                    Task::none()
                }
            },
            StatsMsg::Export => {
                let name = format!("{}.csv", self.i18n.t("stats.export.file_name"));
                Task::perform(export_csv(self.stats.recorder.clone(), name), |r| {
                    Message::Stats(StatsMsg::Exported(r))
                })
            }
            StatsMsg::Exported(result) => {
                match result {
                    Ok(true) => self.toast(ToastKind::Success, self.i18n.t("stats.exported")),
                    Ok(false) => {}
                    Err(e) => {
                        let text = self.i18n.tf("toast.export_failed", &[("error", &e)]);
                        self.toast(ToastKind::Error, text);
                    }
                }
                Task::none()
            }
            StatsMsg::OpenSettings => {
                self.settings_section = SettingsSection::Privacy;
                self.update(Message::Navigate(Route::Settings))
            }
        }
    }
}

/// Asks where to save the plays as CSV, and writes them there: true when written, false when
/// the user gave up.
async fn export_csv(recorder: Recorder, name: String) -> Result<bool, String> {
    let picked = rfd::AsyncFileDialog::new()
        .set_file_name(name)
        .add_filter("CSV", &["csv"])
        .save_file()
        .await;
    let Some(file) = picked else {
        return Ok(false);
    };
    let csv = recorder.csv().await?;
    // The mark tells spreadsheets the file is UTF-8 (accents).
    let bytes = format!("\u{feff}{csv}");
    file.write(bytes.as_bytes())
        .await
        .map(|()| true)
        .map_err(|e| e.to_string())
}
