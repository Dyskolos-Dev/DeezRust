//! The tray icon as a StatusNotifierItem
//! (<https://www.freedesktop.org/wiki/Specifications/StatusNotifierItem/>), by `ksni`.
//!
//! Whether it can be seen is up to the desktop: KDE, XFCE, Cinnamon... show those items, GNOME
//! only with an extension, and at login the panel may start after DeezRust. So the item always
//! waits for a panel, and [`Tray::is_available`] tells if there is one now.

use super::{
    event_for_menu_id, png_to_rgba, track_label, TrayError, TrayLabels, ICON_SIGNATURE_PNG,
    ID_NEXT, ID_PLAY_PAUSE, ID_PREVIOUS, ID_QUIT, ID_SHOW,
};
use crate::{DesktopEvent, EventSender, DESKTOP_ID};
use dz_core::Track;
use ksni::blocking::TrayMethods;
use ksni::menu::StandardItem;
use ksni::{Icon, MenuItem, OfflineReason, ToolTip};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// The session bus answers in a few milliseconds; a stuck one does not hold the app any longer.
const PATIENCE: Duration = Duration::from_millis(500);

pub struct Tray {
    /// Dropping it ends the thread, which removes the icon.
    tx: Sender<Command>,
    panel: Arc<Panel>,
}

enum Command {
    NowPlaying(Option<Box<Track>>, bool),
    Icon(Vec<Icon>),
    Labels(TrayLabels),
}

impl Tray {
    /// Puts the icon on the session bus; an error when there is none. That it can be seen is
    /// another matter: ask [`Self::is_available`].
    pub fn new(labels: TrayLabels, events: EventSender) -> Result<Self, TrayError> {
        let error = |e: &dyn std::fmt::Display| TrayError::Platform(e.to_string());
        let panel = Arc::new(Panel {
            there: Mutex::new(None),
            events: events.clone(),
        });
        let item = Item {
            labels,
            track: None,
            playing: false,
            icon: decode(ICON_SIGNATURE_PNG)?,
            events,
            panel: panel.clone(),
        };
        let (tx, rx) = mpsc::channel();
        let (ready, started) = mpsc::channel();
        std::thread::Builder::new()
            .name("dz-tray".into())
            .spawn(move || run(item, &ready, &rx))
            .map_err(|e| error(&e))?;
        match started.recv_timeout(PATIENCE) {
            Ok(Err(e)) => Err(error(&e)),
            Ok(Ok(())) => Ok(Self { tx, panel }),
            Err(_) => {
                tracing::warn!("the session bus is slow: no tray icon for now");
                Ok(Self { tx, panel })
            }
        }
    }

    /// Something shows the icon right now, so a window hidden in the tray can be brought back.
    /// [`DesktopEvent::TrayAvailable`] tells when it changes.
    pub fn is_available(&self) -> bool {
        *self.panel.lock() == Some(true)
    }

    /// The current track (`None` = nothing playing) and whether it plays: updates the track
    /// line, the Play/Pause label and the tooltip.
    pub fn set_now_playing(&mut self, track: Option<&Track>, playing: bool) {
        let playing = playing && track.is_some();
        self.send(Command::NowPlaying(track.cloned().map(Box::new), playing));
    }

    /// Swaps the icon for another PNG (an icon variant: [`super::ICON_DARK_PNG`], ...).
    pub fn set_icon_png(&mut self, png: &[u8]) -> Result<(), TrayError> {
        self.send(Command::Icon(decode(png)?));
        Ok(())
    }

    /// New (translated) menu texts.
    pub fn set_labels(&mut self, labels: TrayLabels) {
        self.send(Command::Labels(labels));
    }

    fn send(&self, command: Command) {
        // The thread only ends early when the bus refused the icon; it said so.
        let _ = self.tx.send(command);
    }
}

fn run(item: Item, ready: &Sender<Result<(), ksni::Error>>, rx: &Receiver<Command>) {
    let panel = item.panel.clone();
    // "Assume": without a panel yet, wait for one instead of giving up.
    let handle = match item.assume_sni_available(true).spawn() {
        Ok(handle) => handle,
        Err(e) => {
            if let Err(mpsc::SendError(Err(e))) = ready.send(Err(e)) {
                tracing::warn!("no tray icon: {e}");
            }
            return;
        }
    };
    panel.started();
    let _ = ready.send(Ok(()));
    while let Ok(command) = rx.recv() {
        handle.update(|item| match command {
            Command::NowPlaying(track, playing) => {
                item.track = track;
                item.playing = playing;
            }
            Command::Icon(icon) => item.icon = icon,
            Command::Labels(labels) => item.labels = labels,
        });
    }
    handle.shutdown().wait();
}

/// `png` as the item wants it: ARGB, big-endian.
fn decode(png: &[u8]) -> Result<Vec<Icon>, TrayError> {
    let (mut data, width, height) =
        png_to_rgba(png).ok_or_else(|| TrayError::Platform("not an RGBA PNG".into()))?;
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.rotate_right(1);
    }
    Ok(vec![Icon {
        width: width as i32,
        height: height as i32,
        data,
    }])
}

/// Who shows the icon.
struct Panel {
    /// `None` until known.
    there: Mutex<Option<bool>>,
    events: EventSender,
}

impl Panel {
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<bool>> {
        self.there.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The icon is registered: somebody took it unless told otherwise meanwhile.
    fn started(&self) {
        let mut there = self.lock();
        if there.is_none() {
            *there = Some(true);
            let _ = self.events.send(DesktopEvent::TrayAvailable(true));
        }
    }

    fn set(&self, now: bool) {
        let before = self.lock().replace(now);
        // Not there at start is no change: `is_available` says it.
        if before.unwrap_or(false) != now {
            let _ = self.events.send(DesktopEvent::TrayAvailable(now));
        }
    }
}

/// What the panel reads.
struct Item {
    labels: TrayLabels,
    track: Option<Box<Track>>,
    playing: bool,
    icon: Vec<Icon>,
    events: EventSender,
    panel: Arc<Panel>,
}

impl Item {
    fn line(&self) -> String {
        track_label(self.track.as_deref(), &self.labels)
    }
}

/// A menu entry; a click sends the event of `id`.
fn entry(id: &'static str, label: &str) -> MenuItem<Item> {
    StandardItem {
        label: literal(label),
        activate: Box::new(move |item: &mut Item| {
            if let Some(event) = event_for_menu_id(id) {
                let _ = item.events.send(event);
            }
        }),
        ..Default::default()
    }
    .into()
}

/// A lone underscore marks the access key in menus.
fn literal(label: &str) -> String {
    label.replace('_', "__")
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        DESKTOP_ID.into()
    }

    fn title(&self) -> String {
        "DeezRust".into()
    }

    // No icon name: it would win over the variant chosen in the settings.
    fn icon_pixmap(&self) -> Vec<Icon> {
        self.icon.clone()
    }

    fn tool_tip(&self) -> ToolTip {
        let description = match self.track {
            Some(_) => crate::dbus::escape_markup(&self.line()),
            None => String::new(),
        };
        ToolTip {
            title: "DeezRust".into(),
            description,
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.events.send(DesktopEvent::ShowWindow);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let labels = &self.labels;
        let track = StandardItem {
            label: literal(&self.line()),
            enabled: false,
            ..Default::default()
        };
        let play_pause = if self.playing {
            &labels.pause
        } else {
            &labels.play
        };
        vec![
            track.into(),
            MenuItem::Separator,
            entry(ID_PLAY_PAUSE, play_pause),
            entry(ID_NEXT, &labels.next),
            entry(ID_PREVIOUS, &labels.previous),
            MenuItem::Separator,
            entry(ID_SHOW, &labels.show_window),
            entry(ID_QUIT, &labels.quit),
        ]
    }

    fn watcher_online(&self) {
        self.panel.set(true);
    }

    fn watcher_offline(&self, reason: OfflineReason) -> bool {
        if let OfflineReason::Error(e) = reason {
            tracing::info!("nothing shows the tray icon for now: {e}");
        }
        self.panel.set(false);
        // Stay: a panel may come (back).
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_are_argb() {
        let icon = &decode(ICON_SIGNATURE_PNG).unwrap()[0];
        assert_eq!((icon.width, icon.height), (32, 32));
        let pixel = (16 * 32 + 3) * 4;
        assert_eq!(
            icon.data[pixel..pixel + 4],
            [255, 0xFF, 0x4F, 0x1F],
            "Rouille"
        );
        assert!(decode(b"not a png").is_err());
    }

    #[test]
    fn only_changes_are_told() {
        let (events, rx) = crate::event_channel();
        let panel = Panel {
            there: Mutex::new(None),
            events,
        };
        panel.set(false);
        panel.started();
        assert_eq!(rx.try_recv().ok(), None, "nobody there at start");
        panel.set(true);
        panel.set(true);
        assert_eq!(rx.try_recv(), Ok(DesktopEvent::TrayAvailable(true)));
        assert!(rx.try_recv().is_err());
        panel.set(false);
        assert_eq!(rx.try_recv(), Ok(DesktopEvent::TrayAvailable(false)));
    }
}
