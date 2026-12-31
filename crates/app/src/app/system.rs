//! What surrounds the pages: windows and tray, the desktop, coming back online, updates.
use super::*;
use dz_core::settings::WindowBackdrop;
use dz_desktop::titlebar::{Material, Rgb, TitleBar};

/// How much a volume shortcut changes the volume.
const VOLUME_STEP: f32 = 0.05;

impl App {
    /// Starts what is outside the windows, and listens to it.
    pub(super) fn start_desktop(&mut self, instance: Option<Instance>) -> Task<Message> {
        let (desktop, events, problems) = Desktop::new(&self.settings, self.i18n);
        if let Some(instance) = instance {
            let show = desktop.sender();
            instance.on_launch(move || {
                let _ = show.send(DesktopEvent::ShowWindow);
            });
        }
        resume::when_the_system_ends(self.backend.clone(), desktop.sender());
        self.tray = desktop.has_tray();
        self.desktop = Some(desktop);
        for problem in problems {
            self.toast(ToastKind::Error, problem);
        }
        Task::run(events, Message::Desktop)
    }

    /// Closing the main window leaves DeezRust in the notification area.
    pub(super) fn closes_to_tray(&self) -> bool {
        self.settings.system.close_to_tray && self.tray
    }

    /// Opens the main window, hidden if it must be.
    pub(super) fn open_main(&mut self) -> Task<Message> {
        let settings = self.with_icon(main_window_settings());
        let (main, open) = window::open(window::Settings {
            visible: !self.main_hidden,
            size: self.main_size.unwrap_or(settings.size),
            ..settings
        });
        self.main_window = Some(main);
        open.map(Message::WindowOpened)
    }

    pub(super) fn main_opened(&mut self, id: window::Id) -> Task<Message> {
        let minimize = std::mem::take(&mut self.minimized);
        Task::batch([
            if self.desktop.is_some() {
                window::run(id, native_handle).and_then(|h| Task::done(Message::WindowHandle(h)))
            } else {
                Task::none()
            },
            if minimize {
                window::minimize(id, true)
            } else {
                Task::none()
            },
        ])
    }

    pub(super) fn close_requested(&mut self, id: window::Id) -> Task<Message> {
        if Some(id) != self.main_window {
            return Task::none();
        }
        if !self.closes_to_tray() {
            return self.quit();
        }
        self.main_hidden = true;
        self.save_now();
        if self.hides_by_closing {
            // No longer the main one, or its end would quit.
            self.main_window = None;
            let size = window::size(id).map(Message::MainSize);
            return size.chain(window::close(id));
        }
        window::set_mode(id, window::Mode::Hidden)
    }

    /// Brings the main window back, from wherever it is.
    pub(super) fn show_main(&mut self) -> Task<Message> {
        let Some(main) = self.main_window else {
            if !std::mem::take(&mut self.main_hidden) {
                return Task::none();
            }
            let open = self.open_main();
            return match self.main_window {
                Some(main) => open.chain(raise(main, false)),
                None => open,
            };
        };
        let show = if std::mem::take(&mut self.main_hidden) {
            window::set_mode(main, window::Mode::Windowed)
        } else {
            Task::none()
        };
        show.chain(window::minimize(main, false))
            .chain(window::gain_focus(main))
            .chain(raise(main, true))
    }

    /// Takes the main window out of the way of the mini-player.
    pub(super) fn minimize_main(&self) -> Task<Message> {
        let Some(main) = self.main_window else {
            return Task::none();
        };
        #[cfg(windows)]
        return window::minimize(main, true);
        // On Wayland nothing could bring it back.
        #[cfg(not(windows))]
        window::run(main, |w| crate::wayland::is_wayland(w)).then(move |wayland| {
            if wayland {
                Task::none()
            } else {
                window::minimize(main, true)
            }
        })
    }

    pub(super) fn quit(&mut self) -> Task<Message> {
        self.save_now();
        self.backend.shutdown();
        // Takes the tray icon away and clears Discord.
        self.desktop = None;
        self.remote.stop();
        iced::exit()
    }

    pub(super) fn on_desktop(&mut self, event: DesktopEvent) -> Task<Message> {
        let playing = self.playback.playing;
        match event {
            DesktopEvent::Play if !playing => self.player(PlayerCommand::TogglePause),
            DesktopEvent::Pause | DesktopEvent::Stop if playing => {
                self.player(PlayerCommand::TogglePause)
            }
            DesktopEvent::TogglePlayPause => self.player(PlayerCommand::TogglePause),
            DesktopEvent::Next => self.player(PlayerCommand::Next),
            DesktopEvent::Previous => self.player(PlayerCommand::Previous),
            DesktopEvent::SeekTo(position) => self.seek_to(position.as_millis() as u64),
            DesktopEvent::SeekBy { forward, amount } => {
                let (now, step) = (self.playback.position_ms, amount.as_millis() as u64);
                self.seek_to(if forward {
                    now.saturating_add(step)
                } else {
                    now.saturating_sub(step)
                })
            }
            DesktopEvent::VolumeUp => self.change_volume(VOLUME_STEP),
            DesktopEvent::VolumeDown => self.change_volume(-VOLUME_STEP),
            DesktopEvent::ShowWindow => self.show_main(),
            DesktopEvent::TrayAvailable(there) => {
                self.tray = there;
                if self.main_hidden && !there {
                    // Nothing else could bring it back.
                    return self.show_main();
                }
                Task::none()
            }
            DesktopEvent::Quit => self.quit(),
            _ => Task::none(),
        }
    }

    fn seek_to(&mut self, ms: u64) -> Task<Message> {
        if self.playback.track.is_none() {
            return Task::none();
        }
        self.player(PlayerCommand::Seek(ms.min(self.playback.duration_ms)))
    }

    fn change_volume(&mut self, by: f32) -> Task<Message> {
        self.playback.muted_from = None;
        self.set_volume(self.playback.volume + by)
    }

    /// Gives the main window's title bar the colours of the theme, or the chosen material when
    /// Windows has it (and learns whether it has).
    pub(super) fn style_title_bar(&mut self) {
        let Some(desktop) = &self.desktop else {
            return;
        };
        let pal = self.pal();
        let rgb = |c: Color| {
            let [r, g, b, _] = c.into_rgba8();
            Rgb(r, g, b)
        };
        let material = match self.settings.appearance.backdrop {
            WindowBackdrop::None => Material::None,
            WindowBackdrop::Mica => Material::Mica,
            WindowBackdrop::Acrylic => Material::Acrylic,
        };
        let bar = TitleBar {
            dark: pal.dark,
            material,
            caption: rgb(pal.bg),
            text: rgb(pal.text),
        };
        if let Some(applied) = desktop.style_title_bar(bar) {
            self.materials = Some(applied.material);
        }
    }

    /// Tells the tray, Discord and Windows what plays.
    pub(super) fn update_desktop(&mut self) {
        if let Some(desktop) = &mut self.desktop {
            desktop.update(&self.playback);
        }
    }

    // ---- network ----

    /// The saved session is open, or Deezer cannot be reached and its account stands in.
    pub(super) fn signed_in(&mut self, signed_in: SignedIn) -> Task<Message> {
        let SignedIn { user, offline } = signed_in;
        let was_offline = std::mem::replace(&mut self.account_pending, offline);
        if offline {
            self.online = false;
            if was_offline {
                return Task::none();
            }
            self.session = Session::LoggedIn(user);
            // What can be listened to now.
            self.history = History::starting_at(Route::Downloaded);
            return self.enter_page();
        }
        if !was_offline {
            return self.logged_in(user);
        }
        // Where the user is does not change.
        self.session = Session::LoggedIn(user);
        let account = self.load_account();
        Task::batch([account, self.reload_page()])
    }

    pub(super) fn on_online(&mut self, online: bool) -> Task<Message> {
        let back = online && !self.online;
        self.online = online;
        if !back {
            return Task::none();
        }
        self.images.retry();
        // These may be downloaded copies, which lack the tracks that were not downloaded.
        let here = &self.downloads.tracks;
        let copy = |tracks: &[Track]| tracks.iter().all(|t| here.contains(&t.id));
        self.albums
            .retain(|_, a| !a.get().is_some_and(|a| copy(&a.tracks)));
        self.playlists
            .retain(|_, p| !p.get().is_some_and(|p| copy(&p.tracks)));
        if self.account_pending {
            return Task::perform(self.backend.restore_session(), Message::SessionRestored);
        }
        self.reload_page()
    }

    /// Loads the current page again if it could not be without network.
    fn reload_page(&mut self) -> Task<Message> {
        let missing = match self.history.current() {
            Route::Album(id) => !self.albums.contains_key(id),
            Route::Playlist(id) => !self.playlists.contains_key(id),
            _ => false,
        };
        if (missing || self.page_is(Status::Failed)) && matches!(self.session, Session::LoggedIn(_))
        {
            return self.enter_page();
        }
        Task::none()
    }

    // ---- downloads ----

    pub(super) fn on_downloads(&mut self, downloads: Downloads) -> Task<Message> {
        let changed = downloads.tracks != self.downloads.tracks;
        self.downloads = downloads;
        if changed && *self.history.current() == Route::Downloaded {
            return self.fetch_offline();
        }
        Task::none()
    }

    pub(super) fn fetch_offline(&self) -> Task<Message> {
        Task::perform(self.backend.offline_library(), |r| {
            Message::Loaded(Box::new(Loaded::Offline(r)))
        })
    }

    /// Moves the offline library; the setting follows once it is done.
    pub(super) fn move_library(&mut self, folder: Option<PathBuf>) -> Task<Message> {
        if self.moving_library || folder == self.settings.downloads.folder {
            return Task::none();
        }
        self.moving_library = true;
        Task::perform(
            self.backend.move_offline_library(folder.clone()),
            move |r| Message::LibraryMoved(folder.clone(), r),
        )
    }

    // ---- updates ----

    pub(super) fn on_update(&mut self, status: UpdateStatus) {
        if !matches!(status, UpdateStatus::Downloading { .. }) {
            self.update_wanted = false;
        }
        self.update_status = status;
    }

    /// The update on offer: its version and release notes.
    pub fn update_offer(&self) -> Option<(&str, &str)> {
        match &self.update_status {
            UpdateStatus::Available { version, notes } | UpdateStatus::Ready { version, notes } => {
                Some((version, notes))
            }
            _ => None,
        }
    }

    /// Opens the page of the version on offer, for who installs it by hand.
    pub fn open_release(&self) -> Message {
        let releases = format!("{}/releases", crate::ui::brand::REPO_URL);
        Message::OpenUrl(match self.update_offer() {
            Some((version, _)) => format!("{releases}/tag/v{version}"),
            None => releases,
        })
    }
}

/// Brings a window to the front where asking for the focus is not enough.
#[cfg(windows)]
fn raise(_id: window::Id, _or_ask: bool) -> Task<Message> {
    Task::none()
}

/// On Wayland: with what the launcher gave the start that asks for it, or (`or_ask`) as a window
/// that wants attention.
#[cfg(not(windows))]
fn raise(id: window::Id, or_ask: bool) -> Task<Message> {
    let token = crate::instance::take_token();
    let raised = window::run(id, move |w| {
        if !crate::wayland::is_wayland(w) {
            return true;
        }
        let Some(token) = token else {
            return !or_ask;
        };
        let activated = crate::wayland::activate(w, token);
        activated
            .map_err(|e| tracing::warn!("the window does not come to the front: {e}"))
            .is_ok()
    });
    raised.then(move |raised| {
        if raised {
            Task::none()
        } else {
            window::request_user_attention(id, Some(window::UserAttention::Informational))
        }
    })
}

/// The window for Windows' media controls.
#[cfg(windows)]
fn native_handle(window: &dyn window::Window) -> Option<isize> {
    use window::raw_window_handle::RawWindowHandle;
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

#[cfg(not(windows))]
fn native_handle(_window: &dyn window::Window) -> Option<isize> {
    None
}
