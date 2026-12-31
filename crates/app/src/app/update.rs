//! How each [`Message`] changes the [`App`].
use super::*;
use crate::backend::{episode_track, PlayerEvent};
use crate::pages::settings;
use crate::ui::command_palette;
use dz_core::settings::{Appearance, ImportError, StartPage};
use dz_core::Item;
use iced::keyboard::key::Named;
use iced::keyboard::Key;
use iced::widget::operation;
use std::borrow::Cow;

const TOAST_LIFETIME: Duration = Duration::from_secs(4);
const SAVE_DELAY: Duration = Duration::from_millis(600);
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(260);
/// Settings files are a few kilobytes: anything this large is something else.
const MAX_SETTINGS_FILE: u64 = 1 << 20;

fn loaded(l: Loaded) -> Message {
    Message::Loaded(Box::new(l))
}

impl App {
    pub fn update(&mut self, message: Message) -> Task<Message> {
        let task = self.handle(message);
        self.sync_remote();
        task
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::WindowOpened(id) if Some(id) == self.main_window => self.main_opened(id),
            Message::WindowOpened(_) => Task::none(),
            Message::CloseRequested(id) => self.close_requested(id),
            Message::WindowClosed(id) => {
                if Some(id) == self.mini_window {
                    self.mini_window = None;
                    return self.show_main();
                }
                if Some(id) == self.main_window {
                    return self.quit();
                }
                Task::none()
            }
            Message::WindowHandle(hwnd) => {
                if let Some(desktop) = &mut self.desktop {
                    desktop.attach(hwnd, &self.settings.system);
                }
                self.update_desktop();
                self.style_title_bar();
                Task::none()
            }
            Message::MainSize(size) => {
                self.main_size = Some(size);
                Task::none()
            }
            Message::Desktop(event) => self.on_desktop(event),
            Message::SystemTheme(mode) => {
                self.system_dark = !matches!(mode, Mode::Light);
                self.style_title_bar();
                Task::none()
            }
            Message::Key(event) => self.on_key(event),
            Message::Tick(now) => self.on_tick(now),
            Message::MiniDrag => match self.mini_window {
                Some(id) => window::drag(id),
                None => Task::none(),
            },
            Message::ToggleMini => self.toggle_mini(),
            Message::CommandPalette(msg) => self.on_command_palette(msg),

            Message::Backend(event) => self.on_backend(event),
            Message::SessionRestored(result) => {
                self.restoring = false;
                match result {
                    Ok(Some(signed_in)) => return self.signed_in(signed_in),
                    // Lost again: goes on with the downloads.
                    Err(e) if e.kind == ErrorKind::Network && self.account_pending => {}
                    Ok(None) => self.session = Session::LoggedOut(LoginForm::default()),
                    Err(e) if e.kind == ErrorKind::Network => {
                        self.session = Session::Unreachable(e.text);
                    }
                    Err(e) => self.session = Session::LoggedOut(LoginForm::failed(e.text)),
                }
                Task::none()
            }
            Message::RetrySession => {
                if self.restoring || !matches!(self.session, Session::Unreachable(_)) {
                    return Task::none();
                }
                self.restoring = true;
                Task::perform(self.backend.restore_session(), Message::SessionRestored)
            }
            Message::Login(msg) => self.on_login(msg),
            Message::Loaded(l) => self.on_loaded(*l),
            Message::WantPicture(picture, detail) => {
                self.images.want(&self.backend, &picture, detail)
            }
            Message::Picture(key, Ok(image)) if self.accent_awaits(&key.0) => {
                let extract = self.extract_accent(&key.0, &image);
                Task::batch([extract, self.update(Message::Picture(key, Ok(image)))])
            }
            Message::AccentExtracted(md5, color) => self.accent_extracted(md5, color),
            Message::Picture(key, result) => {
                let current = self
                    .playback
                    .track
                    .as_ref()
                    .is_some_and(|t| t.album.cover.md5 == key.0);
                match result {
                    Ok(image) => self.images.insert(key, image),
                    Err(_) => self.images.failed(&key),
                }
                if current {
                    self.refresh_backdrop()
                } else {
                    Task::none()
                }
            }

            Message::Scrolled(y) => {
                self.scroll = y;
                Task::none()
            }
            Message::Navigate(route) => {
                let leave = self.leave_full_screen();
                let page = if self.history.push(route) {
                    self.enter_page()
                } else {
                    Task::none()
                };
                Task::batch([leave, page])
            }
            Message::Back => {
                if self.history.back() {
                    self.enter_page()
                } else {
                    Task::none()
                }
            }
            Message::Forward => {
                if self.history.forward() {
                    self.enter_page()
                } else {
                    Task::none()
                }
            }

            Message::SearchInput(query) => {
                self.search.query = query;
                self.search.generation += 1;
                // Typing in the top bar from any page opens the search page.
                let navigate = if self.history.push(Route::Search) {
                    operation::snap_to(MAIN_SCROLL, operation::RelativeOffset::START)
                } else {
                    Task::none()
                };
                if self.search.query.trim().is_empty() {
                    self.search.results = None;
                    return navigate;
                }
                let generation = self.search.generation;
                Task::batch([
                    navigate,
                    Task::perform(tokio::time::sleep(SEARCH_DEBOUNCE), move |_| {
                        Message::SearchFire(generation)
                    }),
                ])
            }
            Message::SearchFire(generation) => {
                if generation != self.search.generation || self.search.query.trim().is_empty() {
                    return Task::none();
                }
                if self.search.results.is_none() {
                    self.search.results = Some(Loadable::Loading);
                }
                Task::perform(self.backend.search(self.search.query.clone()), move |r| {
                    loaded(Loaded::Search(generation, r))
                })
            }
            Message::SearchTab(tab) => {
                self.search.tab = tab;
                Task::none()
            }

            Message::Player(command) => self.player(command),
            Message::PlayFrom(source, start) => {
                self.playing_from(crate::stats::source_name(&source));
                if source == TrackSource::Queue {
                    return self.player(PlayerCommand::JumpTo(start));
                }
                match self.source_tracks(&source) {
                    Some(tracks) => {
                        let tracks = tracks.into_owned();
                        self.player(PlayerCommand::Play {
                            tracks,
                            start,
                            mix: None,
                        })
                    }
                    None => Task::none(),
                }
            }
            Message::PlayCollection(collection, shuffle) => {
                self.playing_from(crate::stats::collection_name(&collection));
                let mix = match &collection {
                    Collection::Mix(id) => Some(id.clone()),
                    _ => None,
                };
                let future = match collection {
                    Collection::Album(id) => {
                        let f = self.backend.album(id);
                        Box::pin(async move { f.await.map(|a| a.tracks) })
                            as crate::backend::Fut<Vec<Track>>
                    }
                    Collection::Playlist(id) => {
                        let f = self.backend.playlist(id);
                        // In the order its page shows.
                        let by = self.sort_order(SortList::Tracks);
                        Box::pin(async move { f.await.map(|p| sort::sorted(p.tracks, by)) })
                    }
                    Collection::Artist(id) => {
                        let f = self.backend.artist(id);
                        Box::pin(async move { f.await.map(|a| a.top_tracks) })
                    }
                    Collection::Mix(id) => self.backend.mix(id),
                };
                Task::perform(future, move |tracks| Message::CollectionLoaded {
                    tracks,
                    shuffle,
                    mix: mix.clone(),
                })
            }
            Message::CollectionLoaded {
                tracks,
                shuffle,
                mix,
            } => match tracks {
                Ok(tracks) if !tracks.is_empty() => {
                    // Shuffling keeps the first track first: draw it too.
                    let start = if shuffle {
                        random_below(tracks.len())
                    } else {
                        0
                    };
                    Task::batch([
                        self.player(PlayerCommand::SetShuffle(shuffle)),
                        self.player(PlayerCommand::Play { tracks, start, mix }),
                    ])
                }
                Ok(_) => {
                    self.toast(ToastKind::Info, self.i18n.t("toast.nothing_to_play"));
                    Task::none()
                }
                Err(e) => {
                    self.error(e);
                    Task::none()
                }
            },
            Message::EnqueueAll(source) => match self.source_tracks(&source) {
                Some(tracks) => {
                    let tracks = tracks.into_owned();
                    self.player(PlayerCommand::Enqueue(tracks))
                }
                None => Task::none(),
            },
            Message::Sort(list, key) => self.choose_sort(list, key),
            Message::FlipSort(list) => self.flip_sort(list),
            Message::FilterTracks(source, text) => self.filter_tracks(source, text),
            Message::SeekDrag(fraction) => {
                self.playback.seeking =
                    Some((fraction.clamp(0.0, 1.0) * self.playback.duration_ms as f32) as u64);
                Task::none()
            }
            Message::SeekRelease => match self.playback.seeking.take() {
                Some(ms) => {
                    self.playback.position_ms = ms;
                    self.player(PlayerCommand::Seek(ms))
                }
                None => Task::none(),
            },
            Message::Volume(volume) => {
                self.playback.muted_from = None;
                self.set_volume(volume)
            }
            Message::ToggleMute => match self.playback.muted_from.take() {
                Some(previous) => self.set_volume(previous),
                // Already silent (slider at zero, or muted before a restart): make it audible.
                None if self.playback.volume <= 0.001 => self.set_volume(0.5),
                None => {
                    self.playback.muted_from = Some(self.playback.volume);
                    self.set_volume(0.0)
                }
            },
            Message::CycleRepeat => {
                self.player(PlayerCommand::SetRepeat(self.playback.repeat.next()))
            }
            Message::FullScreen(msg) => self.on_full_screen(msg),
            Message::TogglePanel(panel) => {
                self.panel = if self.panel == Some(panel) {
                    None
                } else {
                    Some(panel)
                };
                self.lyric_line = None;
                self.fetch_lyrics()
            }

            Message::ToggleFavourite(track) => {
                let favourite = !self.favourite_ids.contains(&track.id);
                self.set_local_favourite(&track, favourite);
                Task::perform(
                    self.backend.set_favourite(track.clone(), favourite),
                    move |r| Message::FavouriteSaved(track.clone(), favourite, r),
                )
            }
            Message::FavouriteSaved(track, favourite, result) => {
                match result {
                    Ok(()) => self.toast(
                        ToastKind::Success,
                        self.i18n.t(if favourite {
                            "toast.favourite_added"
                        } else {
                            "toast.favourite_removed"
                        }),
                    ),
                    Err(e) => {
                        self.set_local_favourite(&track, !favourite);
                        self.error(e);
                    }
                }
                Task::none()
            }
            Message::ToggleSaved(collection) => match self.library_item(&collection) {
                Some(item) => {
                    let saved = !self.is_saved(&collection);
                    self.set_local_saved(&item, saved);
                    let item = Box::new(item);
                    Task::perform(self.backend.set_saved((*item).clone(), saved), move |r| {
                        Message::LibrarySaved(item.clone(), saved, r)
                    })
                }
                None => Task::none(),
            },
            Message::LibrarySaved(item, saved, result) => {
                match result {
                    Ok(()) => self.toast(
                        ToastKind::Success,
                        self.i18n.t(if saved {
                            "toast.library_added"
                        } else {
                            "toast.library_removed"
                        }),
                    ),
                    Err(e) => {
                        self.set_local_saved(&item, !saved);
                        self.error(e);
                    }
                }
                Task::none()
            }
            Message::Playlist(msg) => self.on_playlist(msg),
            Message::Download(target) => {
                Task::perform(self.backend.download(target), Message::DownloadQueued)
            }
            Message::DownloadCollection(collection) => {
                let target = match collection {
                    Collection::Album(id) => self
                        .albums
                        .get(&id)
                        .and_then(Loadable::get)
                        .map(|a| DownloadTarget::Album(a.clone())),
                    Collection::Playlist(id) => self
                        .playlists
                        .get(&id)
                        .and_then(Loadable::get)
                        .map(|p| DownloadTarget::Playlist(p.clone())),
                    Collection::Artist(_) | Collection::Mix(_) => None,
                };
                match target {
                    Some(target) => self.update(Message::Download(target)),
                    None => Task::none(),
                }
            }
            Message::DownloadQueued(result) => {
                match result {
                    Ok(()) => self.toast(ToastKind::Info, self.i18n.t("toast.download_queued")),
                    Err(e) => self.error(e),
                }
                Task::none()
            }
            Message::ChangeDownload(key, action) => {
                Task::perform(self.backend.change_download(key, action), Message::Done)
            }
            Message::PauseDownloads(paused) => {
                Task::perform(self.backend.pause_downloads(paused), Message::Done)
            }
            Message::CopyLink(link) => {
                self.toast(ToastKind::Success, self.i18n.t("toast.link_copied"));
                iced::clipboard::write(link)
            }
            Message::OpenUrl(url) => {
                if let Err(e) = open::that_detached(&url) {
                    tracing::warn!("could not open {url}: {e}");
                    let text = self.i18n.tf("error.open_url", &[("url", &url)]);
                    self.toast(ToastKind::Error, text);
                }
                Task::none()
            }
            Message::Done(result) => {
                if let Err(e) = result {
                    self.error(e);
                }
                Task::none()
            }

            Message::Toast(kind, text) => {
                self.toast(kind, text);
                Task::none()
            }
            Message::DismissToast(id) => {
                self.toasts.retain(|t| t.id != id);
                Task::none()
            }

            Message::Settings(SettingsMsg::DownloadFolder(folder)) => self.move_library(folder),
            Message::Settings(msg) => self.on_settings(msg),
            Message::ScrollCarousel(id, x) => {
                operation::scroll_by(id, operation::AbsoluteOffset { x, y: 0.0 })
            }
            Message::SettingsSection(section) => {
                self.confirm_clear = false;
                self.settings_section = section;
                operation::snap_to(MAIN_SCROLL, operation::RelativeOffset::START)
            }
            Message::AccentInput(text) => {
                self.accent_input = text;
                match theme::parse_hex(&self.accent_input) {
                    Some(color) => self.on_settings(SettingsMsg::Accent(theme::to_hex(color))),
                    None => Task::none(),
                }
            }
            Message::CheckUpdate => {
                self.update_status = UpdateStatus::Checking;
                Task::perform(
                    self.backend.check_update(self.settings.updates.channel),
                    Message::UpdateChecked,
                )
            }
            Message::UpdateChecked(result) => {
                // Asked for: show what was found even if it was put off before.
                self.update_dismissed = None;
                self.on_update(match result {
                    Ok(status) => status,
                    Err(e) => UpdateStatus::Failed(e.text),
                });
                Task::none()
            }
            Message::DownloadUpdate => {
                self.update_wanted = true;
                Task::perform(self.backend.download_update(), Message::Done)
            }
            Message::InstallUpdate => {
                self.save_now();
                Task::perform(self.backend.install_update(), Message::Done)
            }
            Message::SkipUpdate => {
                self.dialog = None;
                Task::perform(self.backend.skip_update(), Message::Done)
            }
            Message::DismissUpdate => {
                self.update_dismissed = self.update_offer().map(|(v, _)| v.to_owned());
                Task::none()
            }
            Message::ShowLicences => {
                self.dialog = Some(Dialog::Licences);
                Task::none()
            }
            Message::ShowUpdateNotes => {
                self.dialog = Some(Dialog::UpdateNotes);
                Task::none()
            }
            Message::CloseDialog => {
                self.dialog = None;
                Task::none()
            }
            Message::PickFolder => Task::perform(
                async {
                    rfd::AsyncFileDialog::new()
                        .pick_folder()
                        .await
                        .map(|h| h.path().to_path_buf())
                },
                Message::FolderPicked,
            ),
            Message::FolderPicked(folder) => match folder {
                Some(folder) => self.move_library(Some(folder)),
                None => Task::none(),
            },
            Message::LibraryMoved(folder, result) => {
                self.moving_library = false;
                match result {
                    Ok(()) => {
                        self.toast(ToastKind::Success, self.i18n.t("toast.library_moved"));
                        let settings = self.on_settings(SettingsMsg::DownloadFolder(folder));
                        // Before anything goes wrong: the library is no longer where it was.
                        self.save_now();
                        settings
                    }
                    Err(e) => {
                        self.error(e);
                        Task::none()
                    }
                }
            }
            Message::ConfirmClearOffline(ask) => {
                self.confirm_clear = ask;
                Task::none()
            }
            Message::ClearOffline => {
                self.confirm_clear = false;
                Task::perform(
                    self.backend.clear_offline_library(),
                    Message::OfflineCleared,
                )
            }
            Message::OfflineCleared(result) => {
                match result {
                    Ok(()) => {
                        self.library.offline = Loadable::Loaded(OfflineLibrary::default());
                        self.toast(ToastKind::Success, self.i18n.t("toast.offline_cleared"));
                    }
                    Err(e) => self.error(e),
                }
                Task::none()
            }
            Message::AskResetLook => {
                self.dialog = Some(Dialog::ResetLook);
                Task::none()
            }
            Message::ResetLook => {
                self.dialog = None;
                let before = self.settings.clone();
                self.settings.appearance = Appearance::default();
                let task = self.settings_changed(before);
                self.toast(ToastKind::Success, self.i18n.t("toast.look_reset"));
                task
            }
            Message::ExportSettings => {
                let name = format!("{}.json", self.i18n.t("settings.backup.file_name"));
                Task::perform(
                    save_settings_file(self.settings.export(), name),
                    Message::SettingsExported,
                )
            }
            Message::SettingsExported(result) => {
                match result {
                    Ok(true) => self.toast(ToastKind::Success, self.i18n.t("toast.exported")),
                    Ok(false) => {}
                    Err(e) => {
                        let text = self.i18n.tf("toast.export_failed", &[("error", &e)]);
                        self.toast(ToastKind::Error, text);
                    }
                }
                Task::none()
            }
            Message::ImportSettings => {
                Task::perform(read_settings_file(self.i18n), Message::SettingsFileRead)
            }
            Message::SettingsFileRead(None) => Task::none(),
            Message::SettingsFileRead(Some(read)) => self.import_settings(read),

            Message::Stats(msg) => self.on_stats(msg),
            Message::Remote(msg) => self.on_remote(msg),
        }
    }

    /// Takes the settings of an exported file, or says why they cannot be.
    fn import_settings(&mut self, read: Result<String, String>) -> Task<Message> {
        let imported = read.and_then(|json| {
            Settings::import(&json, &self.settings).map_err(|e| import_problem(self.i18n, e))
        });
        match imported {
            Ok(imported) => {
                let before = std::mem::replace(&mut self.settings, imported);
                let task = self.settings_changed(before);
                self.toast(ToastKind::Success, self.i18n.t("toast.imported"));
                task
            }
            Err(problem) => {
                let text = self.i18n.tf("toast.import_failed", &[("error", &problem)]);
                self.toast(ToastKind::Error, text);
                Task::none()
            }
        }
    }

    pub(super) fn player(&mut self, command: PlayerCommand) -> Task<Message> {
        if let PlayerCommand::Play { mix, .. } = &command {
            self.fed_by(mix.as_deref());
        }
        self.remote.player_asked(&command, &self.playback);
        Task::perform(self.backend.player(command), Message::Done)
    }

    /// The tracks a [`TrackSource`] stands for, as currently shown.
    pub fn source_tracks(&self, source: &TrackSource) -> Option<Cow<'_, [Track]>> {
        if let Some(shown) = self.shown_source(source) {
            return Some(shown);
        }
        let library = &self.library;
        let tracks = match source {
            TrackSource::Album(id) => &self.albums.get(id)?.get()?.tracks,
            TrackSource::Playlist(id) => &self.playlists.get(id)?.get()?.tracks,
            TrackSource::ArtistTop(id) => &self.artists.get(id)?.get()?.top_tracks,
            TrackSource::Podcast(id) => {
                let podcast = self.podcasts.get(id)?.get()?;
                let episodes = podcast.episodes.iter();
                return Some(episodes.map(|e| episode_track(e, &podcast.title)).collect());
            }
            TrackSource::Favourites => library.favourites.get()?,
            TrackSource::History => library.history.get()?,
            TrackSource::Offline => &library.offline.get()?.tracks,
            TrackSource::Search => &self.search.results.as_ref()?.get()?.tracks,
            TrackSource::Queue => &self.playback.queue,
            TrackSource::Stats => &self.stats.report.get()?.top_tracks,
        };
        Some(Cow::Borrowed(tracks))
    }

    /// The album, artist or playlist of a page, as the library keeps it.
    fn library_item(&self, collection: &Collection) -> Option<LibraryItem> {
        match collection {
            Collection::Album(id) => {
                let album = self.albums.get(id)?.get()?;
                Some(LibraryItem::Album(Album {
                    tracks: Vec::new(),
                    ..album.clone()
                }))
            }
            Collection::Artist(id) => {
                let artist = self.artists.get(id)?.get()?;
                Some(LibraryItem::Artist(Artist {
                    id: artist.id,
                    name: artist.name.clone(),
                    picture: artist.picture.clone(),
                    fans: artist.fans,
                    ..Artist::default()
                }))
            }
            Collection::Playlist(id) => {
                let playlist = self.playlists.get(id)?.get()?;
                Some(LibraryItem::Playlist(Playlist {
                    tracks: Vec::new(),
                    ..playlist.clone()
                }))
            }
            Collection::Mix(_) => None,
        }
    }

    /// It is in the user's library, as far as we know.
    pub fn is_saved(&self, collection: &Collection) -> bool {
        fn has<T>(list: &Loadable<Vec<T>>, pred: impl Fn(&T) -> bool) -> bool {
            list.get().is_some_and(|l| l.iter().any(pred))
        }
        let library = &self.library;
        match collection {
            Collection::Album(id) => has(&library.albums, |a| a.id == *id),
            Collection::Artist(id) => has(&library.artists, |a| a.id == *id),
            Collection::Playlist(id) => has(&library.playlists, |p| p.id == *id),
            Collection::Mix(_) => false,
        }
    }

    fn set_local_saved(&mut self, item: &LibraryItem, saved: bool) {
        fn set<T: Clone>(
            list: &mut Loadable<Vec<T>>,
            item: &T,
            saved: bool,
            same: impl Fn(&T) -> bool,
        ) {
            if let Loadable::Loaded(list) = list {
                list.retain(|x| !same(x));
                if saved {
                    list.insert(0, item.clone());
                }
            }
        }
        let library = &mut self.library;
        match item {
            LibraryItem::Album(a) => set(&mut library.albums, a, saved, |x| x.id == a.id),
            LibraryItem::Artist(a) => set(&mut library.artists, a, saved, |x| x.id == a.id),
            LibraryItem::Playlist(p) => set(&mut library.playlists, p, saved, |x| x.id == p.id),
        }
    }

    fn fetch_playlists(&self) -> Task<Message> {
        Task::perform(self.backend.library_playlists(), |r| {
            loaded(Loaded::Playlists(r))
        })
    }

    fn on_playlist(&mut self, msg: PlaylistMsg) -> Task<Message> {
        match msg {
            PlaylistMsg::Pick(tracks) => {
                self.dialog = Some(Dialog::PickPlaylist(tracks));
                Task::none()
            }
            PlaylistMsg::PickAll(source) => {
                let tracks = self.source_tracks(&source).map(Cow::into_owned);
                self.dialog = tracks.filter(|t| !t.is_empty()).map(Dialog::PickPlaylist);
                Task::none()
            }
            PlaylistMsg::New(tracks) => self.name_playlist(None, String::new(), tracks),
            PlaylistMsg::Rename(id, title) => self.name_playlist(Some(id), title, Vec::new()),
            PlaylistMsg::AskDelete(id, title) => {
                self.dialog = Some(Dialog::Delete {
                    id,
                    title,
                    busy: false,
                });
                Task::none()
            }
            PlaylistMsg::Title(text) => {
                if let Some(Dialog::Name { title, .. }) = &mut self.dialog {
                    *title = text;
                }
                Task::none()
            }
            PlaylistMsg::Close => {
                self.dialog = None;
                Task::none()
            }
            PlaylistMsg::Submit => match &mut self.dialog {
                Some(Dialog::Name {
                    id,
                    title,
                    tracks,
                    busy,
                }) if !*busy && !title.trim().is_empty() => {
                    *busy = true;
                    let title = title.trim().to_owned();
                    match *id {
                        Some(id) => Task::perform(
                            self.backend.rename_playlist(id, title.clone()),
                            move |r| Message::Playlist(PlaylistMsg::Renamed(id, title.clone(), r)),
                        ),
                        None => Task::perform(
                            self.backend.create_playlist(title, std::mem::take(tracks)),
                            |r| Message::Playlist(PlaylistMsg::Created(r)),
                        ),
                    }
                }
                Some(Dialog::Delete { id, busy, .. }) if !*busy => {
                    *busy = true;
                    let id = *id;
                    Task::perform(self.backend.delete_playlist(id), move |r| {
                        Message::Playlist(PlaylistMsg::Deleted(id, r))
                    })
                }
                _ => Task::none(),
            },
            PlaylistMsg::Created(result) => {
                self.dialog = None;
                match result {
                    Ok(_) => {
                        self.toast(ToastKind::Success, self.i18n.t("toast.playlist_created"));
                        self.fetch_playlists()
                    }
                    Err(e) => {
                        self.error(e);
                        Task::none()
                    }
                }
            }
            PlaylistMsg::Renamed(id, title, result) => {
                self.dialog = None;
                if let Err(e) = result {
                    self.error(e);
                    return Task::none();
                }
                if let Loadable::Loaded(list) = &mut self.library.playlists {
                    for p in list.iter_mut().filter(|p| p.id == id) {
                        p.title.clone_from(&title);
                    }
                }
                if let Some(Loadable::Loaded(p)) = self.playlists.get_mut(&id) {
                    p.title = title;
                }
                Task::none()
            }
            PlaylistMsg::Deleted(id, result) => {
                self.dialog = None;
                if let Err(e) = result {
                    self.error(e);
                    return Task::none();
                }
                self.toast(ToastKind::Success, self.i18n.t("toast.playlist_deleted"));
                self.playlists.remove(&id);
                self.own_playlists.remove(&id);
                if let Loadable::Loaded(list) = &mut self.library.playlists {
                    list.retain(|p| p.id != id);
                }
                if *self.history.current() == Route::Playlist(id) {
                    return self.update(Message::Navigate(Route::Playlists));
                }
                Task::none()
            }
            PlaylistMsg::AddTo(id, title) => {
                let Some(Dialog::PickPlaylist(tracks)) = self.dialog.take() else {
                    return Task::none();
                };
                Task::perform(self.backend.add_to_playlist(id, tracks), move |r| {
                    Message::Playlist(PlaylistMsg::Added(title.clone(), r))
                })
            }
            PlaylistMsg::Added(title, result) => match result {
                Ok(()) => {
                    let text = self
                        .i18n
                        .tf("toast.playlist_added", &[("title", title.as_str())]);
                    self.toast(ToastKind::Success, text);
                    self.fetch_playlists()
                }
                Err(e) => {
                    self.error(e);
                    Task::none()
                }
            },
            PlaylistMsg::Remove(id, track) => {
                if let Some(Loadable::Loaded(p)) = self.playlists.get_mut(&id) {
                    p.tracks.retain(|t| t.id != track.id);
                    p.track_count = p.tracks.len() as u32;
                }
                Task::perform(
                    self.backend.remove_from_playlist(id, vec![*track]),
                    move |r| Message::Playlist(PlaylistMsg::Removed(id, r)),
                )
            }
            PlaylistMsg::Removed(id, result) => {
                match result {
                    Ok(()) => {
                        self.toast(ToastKind::Success, self.i18n.t("toast.playlist_removed"));
                        Task::none()
                    }
                    Err(e) => {
                        self.error(e);
                        // Show it as it really is again.
                        Task::perform(self.backend.playlist(id), move |r| {
                            loaded(Loaded::Playlist(id, r))
                        })
                    }
                }
            }
        }
    }

    fn name_playlist(
        &mut self,
        id: Option<Id>,
        title: String,
        tracks: Vec<Track>,
    ) -> Task<Message> {
        self.dialog = Some(Dialog::Name {
            id,
            title,
            tracks,
            busy: false,
        });
        operation::focus(crate::ui::dialog::NAME_INPUT)
    }

    pub(super) fn set_volume(&mut self, volume: f32) -> Task<Message> {
        let volume = volume.clamp(0.0, 1.0);
        self.playback.volume = volume;
        self.settings.audio.volume = volume;
        self.mark_dirty();
        self.player(PlayerCommand::SetVolume(volume))
    }

    fn set_local_favourite(&mut self, track: &Track, favourite: bool) {
        if favourite {
            self.favourite_ids.insert(track.id);
        } else {
            self.favourite_ids.remove(&track.id);
        }
        if let Loadable::Loaded(tracks) = &mut self.library.favourites {
            tracks.retain(|t| t.id != track.id);
            if favourite {
                tracks.insert(0, track.clone());
            }
        }
    }

    fn toggle_mini(&mut self) -> Task<Message> {
        match self.mini_window {
            Some(mini) => {
                self.mini_window = None;
                Task::batch([window::close(mini), self.show_main()])
            }
            None => {
                let (mini, open) = window::open(self.with_icon(mini_window_settings()));
                self.mini_window = Some(mini);
                let minimize = self.minimize_main();
                Task::batch([open.map(Message::WindowOpened), minimize])
            }
        }
    }

    fn on_key(&mut self, event: keyboard::Event) -> Task<Message> {
        let keyboard::Event::KeyPressed { key, modifiers, .. } = event else {
            return Task::none();
        };
        if !matches!(self.session, Session::LoggedIn(_)) {
            return Task::none();
        }
        // The open palette takes every key; those it has no use for go to its field.
        if self.command_palette.is_open() {
            return match command_palette::key(&key, modifiers) {
                Some(msg) => self.update(Message::CommandPalette(msg)),
                None => Task::none(),
            };
        }
        if self.dialog.is_some() {
            if key == Key::Named(Named::Escape) {
                self.dialog = None;
            }
            return Task::none();
        }
        match key.as_ref() {
            Key::Named(Named::F11) => self.update(Message::FullScreen(FsMsg::Toggle)),
            _ if command_palette::opens(&key, modifiers) => {
                self.update(Message::CommandPalette(PaletteMsg::Toggle))
            }
            Key::Named(Named::Escape) if self.full_screen.is_some() => self.full_screen_escape(),
            Key::Named(Named::Space) if modifiers.is_empty() => {
                self.player(PlayerCommand::TogglePause)
            }
            Key::Character("f") if modifiers.command() && self.filters_tracks() => Task::batch([
                operation::focus(TRACK_FILTER),
                operation::select_all(TRACK_FILTER),
            ]),
            Key::Character("f") if modifiers.command() => {
                let navigate = self.update(Message::Navigate(Route::Search));
                Task::batch([
                    navigate,
                    operation::focus(SEARCH_INPUT),
                    operation::select_all(SEARCH_INPUT),
                ])
            }
            Key::Named(Named::ArrowRight) if modifiers.alt() => self.update(Message::Forward),
            Key::Named(Named::ArrowLeft) if modifiers.alt() => self.update(Message::Back),
            Key::Named(Named::ArrowRight) if modifiers.control() => {
                self.player(PlayerCommand::Next)
            }
            Key::Named(Named::ArrowLeft) if modifiers.control() => {
                self.player(PlayerCommand::Previous)
            }
            _ => Task::none(),
        }
    }

    fn on_tick(&mut self, now: Instant) -> Task<Message> {
        let elapsed = self
            .last_tick
            .map(|last| now.saturating_duration_since(last))
            .unwrap_or_default()
            .min(Duration::from_millis(200));
        self.last_tick = Some(now);
        self.phase = (self.phase + elapsed.as_secs_f32()) % 3600.0;
        if self.flow_queue && self.playback.playing && self.settings.appearance.animations {
            self.flow_drift = crate::ui::brand::flow_drift(self.flow_drift, elapsed.as_secs_f32());
        }
        self.full_screen_tick(now);
        self.command_palette.tick(now);
        self.dynamic_accent.tick(now);
        self.toasts
            .retain(|t| now.saturating_duration_since(t.born) < TOAST_LIFETIME);
        if let Some(changed) = self.settings_dirty {
            if now.saturating_duration_since(changed) >= SAVE_DELAY {
                self.save_now();
            }
        }
        Task::none()
    }

    fn mark_dirty(&mut self) {
        self.settings_dirty = Some(Instant::now());
    }

    /// Writes the settings to disk if they changed.
    pub fn save_now(&mut self) {
        if self.settings_dirty.take().is_none() || !self.persist {
            return;
        }
        if let Err(e) = self.settings.save() {
            let text = self
                .i18n
                .tf("toast.settings_not_saved", &[("error", &e.to_string())]);
            self.toast(ToastKind::Error, text);
        }
    }

    fn on_settings(&mut self, msg: SettingsMsg) -> Task<Message> {
        let before = self.settings.clone();
        settings::apply(&mut self.settings, msg);
        self.settings_changed(before)
    }

    /// Makes what changed since `before` take effect at once, and saves it shortly after.
    fn settings_changed(&mut self, before: Settings) -> Task<Message> {
        self.mark_dirty();
        self.accent_input
            .clone_from(&self.settings.appearance.accent);
        let mut tasks = vec![Task::perform(
            self.backend.apply_settings(self.settings.clone()),
            Message::Done,
        )];
        tasks.push(self.sync_accent());
        if self.settings.audio.output_device != before.audio.output_device {
            tasks.push(self.player(PlayerCommand::SetOutputDevice(
                self.settings.audio.output_device.clone(),
            )));
        }
        if self.settings.remote != before.remote {
            tasks.push(self.apply_remote());
        }
        if self.settings.language != before.language {
            self.i18n = I18n::new(Lang::resolve(self.settings.language));
            self.remote_language();
            // Section titles come from the backend in the account's language: refetch them.
            self.home = Loadable::Loading;
            self.explore = Loadable::Loading;
            self.channels.clear();
            tasks.push(Task::perform(self.backend.home(), |r| {
                loaded(Loaded::Home(r))
            }));
            tasks.push(Task::perform(self.backend.explore(), |r| {
                loaded(Loaded::Explore(r))
            }));
        }
        let (old, new) = (&before.appearance, &self.settings.appearance);
        let (frame, icon) = (
            old.theme != new.theme || old.backdrop != new.backdrop,
            (old.app_icon != new.app_icon).then_some(new.app_icon),
        );
        if frame {
            self.style_title_bar();
        }
        if let Some(icon) = icon {
            let windows = [self.main_window, self.mini_window].into_iter().flatten();
            tasks.extend(windows.map(|id| brand::set_window_icon(id, icon)));
        }
        if let Some(desktop) = &mut self.desktop {
            let problems = desktop.apply(&before, &self.settings, self.i18n);
            for problem in problems {
                self.toast(ToastKind::Error, problem);
            }
            self.update_desktop();
        }
        Task::batch(tasks)
    }

    fn on_login(&mut self, msg: LoginMsg) -> Task<Message> {
        match msg {
            LoginMsg::ArlChanged(arl) => {
                if let Session::LoggedOut(form) = &mut self.session {
                    form.arl = arl;
                    form.error = None;
                }
                Task::none()
            }
            LoginMsg::SubmitArl => {
                let Session::LoggedOut(form) = &mut self.session else {
                    return Task::none();
                };
                if form.busy || form.arl.trim().is_empty() {
                    return Task::none();
                }
                form.busy = true;
                form.error = None;
                Task::perform(
                    self.backend.login_with_arl(form.arl.trim().to_owned()),
                    |r| Message::Login(LoginMsg::Done(r)),
                )
            }
            LoginMsg::WithDeezer => {
                let Session::LoggedOut(form) = &mut self.session else {
                    return Task::none();
                };
                if form.window {
                    return Task::none();
                }
                form.window = true;
                form.error = None;
                Task::perform(self.backend.login_with_browser(), |r| {
                    Message::Login(LoginMsg::WindowDone(r))
                })
            }
            LoginMsg::WindowDone(result) => {
                // Logged in with an ARL meanwhile: that is settled.
                let Session::LoggedOut(form) = &mut self.session else {
                    return Task::none();
                };
                form.window = false;
                match result {
                    Ok(Some(user)) => {
                        let main = self.show_main();
                        return Task::batch([self.logged_in(user), main]);
                    }
                    Ok(None) => {}
                    Err(e) => form.error = Some(e.text),
                }
                Task::none()
            }
            LoginMsg::Done(result) => match result {
                Ok(user) => self.logged_in(user),
                Err(e) => {
                    if let Session::LoggedOut(form) = &mut self.session {
                        form.busy = false;
                        form.error = Some(e.text);
                    }
                    Task::none()
                }
            },
            LoginMsg::Logout => Task::perform(self.backend.logout(), |r| {
                Message::Login(LoginMsg::LoggedOut(r))
            }),
            LoginMsg::LoggedOut(result) => {
                if let Err(e) = result {
                    self.error(e);
                    return Task::none();
                }
                self.signed_out(LoginForm::default());
                Task::none()
            }
        }
    }

    /// Back to the login screen, forgetting what belongs to the account.
    fn signed_out(&mut self, form: LoginForm) {
        self.session = Session::LoggedOut(form);
        self.account_pending = false;
        self.history = History::default();
        self.home = Loadable::Loading;
        self.explore = Loadable::Loading;
        self.channels.clear();
        self.library = Library::default();
        self.playlists.clear();
        self.search = SearchState::default();
        self.panel = None;
        self.dialog = None;
        self.favourite_ids.clear();
        self.own_playlists.clear();
        self.remote.signed_out();
    }

    pub(super) fn logged_in(&mut self, user: User) -> Task<Message> {
        self.session = Session::LoggedIn(user);
        self.history = History::starting_at(self.start_route());
        let account = self.load_account();
        let flow = self.start_flow();
        Task::batch([account, self.enter_page(), flow])
    }

    /// Where DeezRust opens once signed in.
    fn start_route(&self) -> Route {
        match self.settings.appearance.start_page {
            StartPage::Home | StartPage::Flow => Route::Home,
            StartPage::Library => Route::Favourites,
            StartPage::Search => Route::Search,
            StartPage::Downloaded => Route::Downloaded,
            StartPage::Last => self
                .settings
                .last_page
                .as_deref()
                .and_then(Route::from_path)
                .unwrap_or(Route::Home),
        }
    }

    /// Plays Flow when it is the start page; not when DeezRust starts out of sight, nor over
    /// what already plays.
    fn start_flow(&mut self) -> Task<Message> {
        let wanted = self.settings.appearance.start_page == StartPage::Flow;
        // A queue left paused last time gives way; music that plays does not.
        if !wanted || self.quiet_start || self.playback.playing {
            return Task::none();
        }
        let flow = Collection::Mix(dz_deezer::mix::flow_mix().id);
        self.update(Message::PlayCollection(flow, false))
    }

    /// What every page needs to know of the library.
    pub(super) fn load_account(&self) -> Task<Message> {
        let b = &self.backend;
        Task::batch([
            Task::perform(b.favourite_tracks(), |r| loaded(Loaded::Favourites(r))),
            self.fetch_playlists(),
            // Their pages show whether they are in the library.
            Task::perform(b.library_albums(), |r| loaded(Loaded::Albums(r))),
            Task::perform(b.library_artists(), |r| loaded(Loaded::Artists(r))),
        ])
    }

    /// Loads what the current page needs and scrolls it to the top.
    pub(super) fn enter_page(&mut self) -> Task<Message> {
        self.scroll = 0.0;
        self.remember_page();
        let b = self.backend.clone();
        let load = match self.history.current().clone() {
            Route::Home if !matches!(self.home, Loadable::Loaded(_)) => {
                self.home = Loadable::Loading;
                Task::perform(b.home(), |r| loaded(Loaded::Home(r)))
            }
            Route::Explore if !matches!(self.explore, Loadable::Loaded(_)) => {
                self.explore = Loadable::Loading;
                Task::perform(b.explore(), |r| loaded(Loaded::Explore(r)))
            }
            Route::Album(id) if !matches!(self.albums.get(&id), Some(Loadable::Loaded(_))) => {
                self.albums.insert(id, Loadable::Loading);
                Task::perform(b.album(id), move |r| loaded(Loaded::Album(id, r)))
            }
            Route::Artist(id) if !matches!(self.artists.get(&id), Some(Loadable::Loaded(_))) => {
                self.artists.insert(id, Loadable::Loading);
                Task::perform(b.artist(id), move |r| loaded(Loaded::Artist(id, r)))
            }
            // Playlists change: always refresh, keep showing the old copy meanwhile.
            Route::Playlist(id) => {
                self.playlists.entry(id).or_insert(Loadable::Loading);
                Task::perform(b.playlist(id), move |r| loaded(Loaded::Playlist(id, r)))
            }
            Route::Podcast(id) if !matches!(self.podcasts.get(&id), Some(Loadable::Loaded(_))) => {
                self.podcasts.insert(id, Loadable::Loading);
                Task::perform(b.podcast(id), move |r| loaded(Loaded::Podcast(id, r)))
            }
            Route::Favourites => {
                Task::perform(b.favourite_tracks(), |r| loaded(Loaded::Favourites(r)))
            }
            Route::Playlists => {
                Task::perform(b.library_playlists(), |r| loaded(Loaded::Playlists(r)))
            }
            Route::Albums => Task::perform(b.library_albums(), |r| loaded(Loaded::Albums(r))),
            Route::Artists => Task::perform(b.library_artists(), |r| loaded(Loaded::Artists(r))),
            Route::Podcasts => Task::perform(b.library_podcasts(), |r| loaded(Loaded::Podcasts(r))),
            Route::History => Task::perform(b.history(), |r| loaded(Loaded::History(r))),
            Route::Channel { target, .. }
                if !matches!(self.channels.get(&target), Some(Loadable::Loaded(_))) =>
            {
                self.channels.insert(target.clone(), Loadable::Loading);
                Task::perform(b.page(target.clone()), move |r| {
                    loaded(Loaded::Channel(target.clone(), r))
                })
            }
            Route::Downloaded => self.fetch_offline(),
            Route::Search => operation::focus(SEARCH_INPUT),
            Route::Settings => Task::perform(b.output_devices(), |r| loaded(Loaded::Devices(r))),
            Route::Stats => self.load_stats(),
            _ => Task::none(),
        };
        Task::batch([
            load,
            operation::snap_to(MAIN_SCROLL, operation::RelativeOffset::START),
        ])
    }

    /// Keeps the current page for [`StartPage::Last`]; saved only when it is the start page.
    fn remember_page(&mut self) {
        let path = self.history.current().path();
        if self.settings.last_page.as_deref() == Some(path.as_str()) {
            return;
        }
        self.settings.last_page = Some(path);
        if self.settings.appearance.start_page == StartPage::Last {
            self.mark_dirty();
        }
    }

    fn on_loaded(&mut self, l: Loaded) -> Task<Message> {
        let failed = match l {
            Loaded::Home(r) => self.home.refresh(r),
            Loaded::Explore(r) => self.explore.refresh(r),
            Loaded::Channel(target, r) => {
                self.channels.insert(target, Loadable::from_result(r));
                None
            }
            Loaded::Album(id, r) => {
                self.albums.insert(id, Loadable::from_result(r));
                None
            }
            Loaded::Artist(id, r) => {
                self.artists.insert(id, Loadable::from_result(r));
                None
            }
            Loaded::Playlist(id, r) => self
                .playlists
                .entry(id)
                .or_insert(Loadable::Loading)
                .refresh(r),
            Loaded::Podcast(id, r) => {
                self.podcasts.insert(id, Loadable::from_result(r));
                None
            }
            Loaded::Favourites(r) => {
                if let Ok(tracks) = &r {
                    self.favourite_ids = tracks.iter().map(|t| t.id).collect();
                }
                self.library.favourites.refresh(r)
            }
            Loaded::Playlists(r) => {
                if let (Ok(list), Session::LoggedIn(user)) = (&r, &self.session) {
                    let own = |p: &&Playlist| {
                        !p.is_loved_tracks && p.creator.as_ref().is_some_and(|c| c.id == user.id)
                    };
                    self.own_playlists = list.iter().filter(own).map(|p| p.id).collect();
                }
                self.library.playlists.refresh(r)
            }
            Loaded::Albums(r) => self.library.albums.refresh(r),
            Loaded::Artists(r) => self.library.artists.refresh(r),
            Loaded::Podcasts(r) => self.library.podcasts.refresh(r),
            Loaded::History(r) => self.library.history.refresh(r),
            Loaded::Offline(r) => self.library.offline.refresh(r),
            Loaded::Lyrics(id, r) => {
                self.lyrics.insert(id, Loadable::from_result(r));
                self.lyric_line = None;
                return self.follow_lyrics();
            }
            Loaded::Devices(r) => self.devices.refresh(r),
            Loaded::Search(generation, r) => {
                if generation != self.search.generation {
                    return Task::none();
                }
                self.search.results = Some(Loadable::from_result(r));
                None
            }
        };
        if let Some(error) = failed {
            self.error(error);
        }
        Task::none()
    }

    fn on_backend(&mut self, event: BackendEvent) -> Task<Message> {
        match event {
            BackendEvent::Player(event) => {
                let task = self.on_player(event);
                self.update_desktop();
                task
            }
            BackendEvent::Resumed { mix, heard_ms } => {
                self.on_resumed(mix, heard_ms);
                Task::none()
            }
            BackendEvent::Downloads(downloads) => self.on_downloads(downloads),
            BackendEvent::Online(online) => self.on_online(online),
            BackendEvent::SignedOut(reason) => {
                if !matches!(self.session, Session::LoggedIn(_)) {
                    return Task::none();
                }
                self.signed_out(LoginForm::failed(reason));
                // Stops the music too.
                Task::perform(self.backend.logout(), Message::Done)
            }
            BackendEvent::Error(text) => {
                self.toast(ToastKind::Error, text);
                Task::none()
            }
            BackendEvent::Update(status) => {
                self.on_update(status);
                Task::none()
            }
            BackendEvent::Quit => self.quit(),
        }
    }

    fn on_player(&mut self, event: PlayerEvent) -> Task<Message> {
        self.listen(&event);
        match event {
            PlayerEvent::TrackChanged(track) => {
                let changed =
                    track.as_ref().map(|t| t.id) != self.playback.track.as_ref().map(|t| t.id);
                let picture = track
                    .as_ref()
                    // Whole, for the accent colour, even when no view shows it so.
                    .map(|t| {
                        self.images
                            .want(&self.backend, &t.album.cover, Detail::Full)
                    })
                    .unwrap_or_else(Task::none);
                self.playback.track = track.map(|t| *t);
                let picture = Task::batch([picture, self.sync_accent()]);
                if changed {
                    self.lyric_line = None;
                    return Task::batch([picture, self.fetch_lyrics(), self.refresh_backdrop()]);
                }
                picture
            }
            PlayerEvent::Playing(playing) => {
                self.playback.playing = playing;
                Task::none()
            }
            PlayerEvent::Position {
                position_ms,
                duration_ms,
            } => {
                self.playback.position_ms = position_ms;
                self.playback.duration_ms = duration_ms;
                self.follow_lyrics()
            }
            PlayerEvent::Queue { tracks, index } => {
                if self.playback.queue != tracks {
                    self.playback.queue = tracks;
                    self.remote.queue_changed();
                }
                self.playback.index = index;
                self.queue_told()
            }
            PlayerEvent::Volume(volume) => {
                self.playback.volume = volume;
                Task::none()
            }
            PlayerEvent::Shuffle(on) => {
                self.playback.shuffle = on;
                self.remote.shuffle_told();
                Task::none()
            }
            PlayerEvent::Repeat(mode) => {
                self.playback.repeat = mode;
                Task::none()
            }
            PlayerEvent::Error(e) => {
                self.toast(ToastKind::Error, e);
                Task::none()
            }
        }
    }

    /// Fetches the current track's lyrics when the lyrics panel or the full-screen player needs
    /// them.
    pub(super) fn fetch_lyrics(&mut self) -> Task<Message> {
        let Some(track) = &self.playback.track else {
            return Task::none();
        };
        let shown = self.panel == Some(Panel::Lyrics)
            || self
                .full_screen
                .as_ref()
                .is_some_and(|fs| fs.view == FsView::Lyrics);
        if !shown || self.lyrics.contains_key(&track.id) {
            return self.follow_lyrics();
        }
        let id = track.id;
        self.lyrics.insert(id, Loadable::Loading);
        Task::perform(self.backend.lyrics(id), move |r| {
            loaded(Loaded::Lyrics(id, r))
        })
    }

    /// The current track's lyrics, once loaded.
    fn current_lyrics(&self) -> Option<&Lyrics> {
        let track = self.playback.track.as_ref()?;
        self.lyrics.get(&track.id)?.get()?.as_ref()
    }

    /// The synced line playing now.
    pub fn current_lyric_line(&self) -> Option<usize> {
        let lyrics = self.current_lyrics()?;
        let position = self.playback.position_ms;
        lyrics.synced.iter().rposition(|l| l.start_ms <= position)
    }

    /// Scrolls the lyrics panel when the current line changes.
    fn follow_lyrics(&mut self) -> Task<Message> {
        if self.panel != Some(Panel::Lyrics) {
            return Task::none();
        }
        let line = self.current_lyric_line();
        if line == self.lyric_line {
            return Task::none();
        }
        self.lyric_line = line;
        let y = line
            .zip(self.current_lyrics())
            .map(|(l, lyrics)| (crate::pages::lyrics::offset(&lyrics.synced, l) - 140.0).max(0.0))
            .unwrap_or(0.0);
        operation::scroll_to(
            LYRICS_SCROLL,
            operation::AbsoluteOffset {
                x: None,
                y: Some(y),
            },
        )
    }
}

/// A random number below `n`, which is not 0.
/// Asks where to save the settings `json` (as `name` at first), and saves them there: true when
/// written, false when the user gave up.
async fn save_settings_file(json: String, name: String) -> Result<bool, String> {
    let picked = rfd::AsyncFileDialog::new()
        .set_file_name(name)
        .add_filter("JSON", &["json"])
        .save_file()
        .await;
    let Some(file) = picked else {
        return Ok(false);
    };
    file.write(json.as_bytes())
        .await
        .map(|()| true)
        .map_err(|e| e.to_string())
}

/// Asks for a settings file and reads it; `None` when the user gave up.
async fn read_settings_file(i18n: I18n) -> Option<Result<String, String>> {
    let file = rfd::AsyncFileDialog::new()
        .add_filter("JSON", &["json"])
        .pick_file()
        .await?;
    let read = std::fs::metadata(file.path())
        .and_then(|meta| {
            if meta.len() > MAX_SETTINGS_FILE {
                Ok(None)
            } else {
                std::fs::read_to_string(file.path()).map(Some)
            }
        })
        .map_err(|e| e.to_string());
    Some(read.and_then(|text| text.ok_or_else(|| i18n.t("import.not_settings").to_owned())))
}

/// What to tell the user about a settings file that cannot be imported.
fn import_problem(i18n: I18n, error: ImportError) -> String {
    match error {
        ImportError::NotJson(detail) => i18n.tf("import.not_json", &[("detail", &detail)]),
        ImportError::NotSettings => i18n.t("import.not_settings").to_owned(),
        ImportError::TooNew => i18n.t("import.too_new").to_owned(),
        ImportError::Invalid(detail) => i18n.tf("import.invalid", &[("detail", &detail)]),
    }
}

fn random_below(n: usize) -> usize {
    use std::hash::{BuildHasher, Hasher, RandomState};
    let random = RandomState::new().build_hasher().finish();
    (random % n as u64) as usize
}

pub fn item_picture(item: &Item) -> &Picture {
    match item {
        Item::Track(t) => &t.album.cover,
        Item::Album(a) => &a.cover,
        Item::Artist(a) => &a.picture,
        Item::Playlist(p) => &p.picture,
        Item::Podcast(p) => &p.picture,
        Item::Episode(e) => &e.picture,
        Item::Mix(m) => &m.picture,
    }
}
