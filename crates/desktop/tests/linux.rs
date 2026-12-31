//! The services against a real session bus and a real (virtual) X server, with stand-ins for what
//! a desktop would run there: the panel, the notification service.
//!
//! Each test runs again in a process of its own under `dbus-run-session` or `xvfb-run`, so it
//! never touches the session of whoever runs it; without those programs it is skipped.
#![cfg(target_os = "linux")]

use dz_core::{AlbumRef, ArtistRef, Track};
use dz_desktop::hotkeys::{Bindings, HotkeyAction, Hotkeys};
use dz_desktop::media::{MediaConfig, MediaControls};
use dz_desktop::notify::Notifier;
use dz_desktop::tray::{Tray, TrayLabels};
use dz_desktop::{autostart, event_channel, DesktopEvent, EventReceiver, NowPlaying};
use std::collections::HashMap;
use std::process::Command;
use std::sync::mpsc::{channel, Sender};
use std::time::{Duration, Instant};
use zbus::blocking::{connection::Builder, Connection, Proxy};
use zbus::zvariant::{OwnedValue, Structure, Value};

const INSIDE: &str = "DZ_DESKTOP_TEST";
const BUS: &[&str] = &["dbus-run-session", "--"];
const X11: &[&str] = &[
    "env",
    "-u",
    "WAYLAND_DISPLAY",
    "-u",
    "XDG_SESSION_TYPE",
    "xvfb-run",
    "-a",
];
const WAIT: Duration = Duration::from_secs(5);

/// True in the process to run the test in; the outer one runs that process and returns false.
fn inside(test: &str, session: &[&str]) -> bool {
    if std::env::var(INSIDE).as_deref() == Ok(test) {
        return true;
    }
    let program = session.iter().find(|p| p.contains("-run")).unwrap();
    let known = Command::new("which").arg(program).output();
    if !known.is_ok_and(|o| o.status.success()) {
        eprintln!("{test}: skipped, there is no {program}");
        return false;
    }
    let cache = std::env::temp_dir().join(format!("dz-desktop-{}-{test}", std::process::id()));
    let output = Command::new(session[0])
        .args(&session[1..])
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture", "--include-ignored"])
        .env(INSIDE, test)
        .env("XDG_CACHE_HOME", &cache)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(cache);
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let (out, err) = (text(&output.stdout), text(&output.stderr));
    assert!(output.status.success(), "{out}\n{err}");
    assert!(out.contains("1 passed"), "{test} did not run:\n{out}");
    false
}

fn track(id: u64, title: &str) -> Track {
    Track {
        id,
        title: title.into(),
        artists: vec![ArtistRef {
            name: "Daft Punk".into(),
            ..Default::default()
        }],
        album: AlbumRef {
            title: "Discovery & <more>".into(),
            ..Default::default()
        },
        duration_secs: 200,
        ..Default::default()
    }
}

fn next(rx: &EventReceiver) -> DesktopEvent {
    rx.recv_timeout(WAIT).expect("an event")
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < WAIT, "still waiting for: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

// ---------------------------------------------------------------------------------------------
// MPRIS
// ---------------------------------------------------------------------------------------------

#[test]
fn playerctl_sees_and_drives_the_player() {
    if !inside("playerctl_sees_and_drives_the_player", BUS) {
        return;
    }
    let (tx, rx) = event_channel();
    let mut media = MediaControls::new(MediaConfig::default(), tx).unwrap();
    let mut song = track(7, "One_More Time");
    song.album.cover.md5 = "abc".into();
    song.album.cover.kind = "cover".into();
    let playing = NowPlaying {
        track: song,
        position_ms: 65_000,
        playing: true,
    };
    media.set_now_playing(&playing);

    let bus = Connection::session().unwrap();
    let name = "org.mpris.MediaPlayer2.deezrust";
    let path = "/org/mpris/MediaPlayer2";
    let proxy = |interface| Proxy::new(&bus, name, path, interface).unwrap();
    until("the player", || {
        // A new one each time: one that reads before the player is on the bus keeps that error.
        let player = proxy("org.mpris.MediaPlayer2.Player");
        let status = player.get_property::<String>("PlaybackStatus");
        status.is_ok_and(|s| s == "Playing")
    });
    let player = proxy("org.mpris.MediaPlayer2.Player");
    let root = proxy("org.mpris.MediaPlayer2");
    let entry: String = root.get_property("DesktopEntry").unwrap();
    assert_eq!(entry, "deezrust");
    root.call_method("Raise", &()).unwrap();
    assert_eq!(next(&rx), DesktopEvent::ShowWindow);
    root.call_method("Quit", &()).unwrap();
    assert_eq!(next(&rx), DesktopEvent::Quit);

    // The very client people use, when it is there.
    let playerctl = |args: &[&str]| {
        let mut command = Command::new("playerctl");
        let output = command.args(["-p", "deezrust"]).args(args).output().ok()?;
        let error = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.success(), "playerctl {args:?}: {error}");
        Some(String::from_utf8(output.stdout).unwrap().trim().to_owned())
    };
    if playerctl(&["status"]).is_some() {
        let format = "{{artist}}|{{title}}|{{album}}|{{mpris:length}}|{{mpris:artUrl}}";
        assert_eq!(
            playerctl(&["metadata", "--format", format]).unwrap(),
            "Daft Punk|One_More Time|Discovery & <more>|200000000|\
             https://e-cdns-images.dzcdn.net/images/cover/abc/512x512-000000-80-0-0.jpg"
        );
        let position: f64 = playerctl(&["position"]).unwrap().parse().unwrap();
        assert!((65.0..75.0).contains(&position), "{position}");
        for (command, event) in [
            ("play", DesktopEvent::Play),
            ("pause", DesktopEvent::Pause),
            ("play-pause", DesktopEvent::TogglePlayPause),
            ("next", DesktopEvent::Next),
            ("previous", DesktopEvent::Previous),
            ("stop", DesktopEvent::Stop),
        ] {
            playerctl(&[command]);
            assert_eq!(next(&rx), event, "playerctl {command}");
        }
        playerctl(&["position", "30"]);
        assert_eq!(next(&rx), DesktopEvent::SeekTo(Duration::from_secs(30)));
        playerctl(&["position", "10+"]);
        assert_eq!(
            next(&rx),
            DesktopEvent::SeekBy {
                forward: true,
                amount: Duration::from_secs(10)
            }
        );
    } else {
        eprintln!("no playerctl: only D-Bus was checked");
    }

    // Changes are signalled, a jump too.
    let mut seeked = player.receive_signal("Seeked").unwrap();
    let mut status = player.receive_property_changed::<String>("PlaybackStatus");
    assert_eq!(status.next().unwrap().get().unwrap(), "Playing");
    media.set_playback(false, 120_000);
    assert_eq!(status.next().unwrap().get().unwrap(), "Paused");
    let to: i64 = seeked.next().unwrap().body().deserialize().unwrap();
    assert_eq!(to, 120_000_000);
    media.clear();
    assert_eq!(status.next().unwrap().get().unwrap(), "Stopped");

    // Turned off and on again in the settings: gone, then back under the same name.
    drop(media);
    let dbus = zbus::blocking::fdo::DBusProxy::new(&bus).unwrap();
    let owned = || dbus.name_has_owner(name.try_into().unwrap()).unwrap();
    until("the player to leave", || !owned());
    let (tx, _rx) = event_channel();
    let _media = MediaControls::new(MediaConfig::default(), tx).unwrap();
    until("the player to come back", owned);
}

// ---------------------------------------------------------------------------------------------
// Tray
// ---------------------------------------------------------------------------------------------

struct Watcher(Sender<String>);

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    fn register_status_notifier_item(&self, service: &str) {
        let _ = self.0.send(service.into());
    }

    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }
}

const WATCHER: &str = "org.kde.StatusNotifierWatcher";

/// The part of a panel that shows tray icons.
fn panel(items: Sender<String>) -> Connection {
    Builder::session()
        .unwrap()
        .serve_at("/StatusNotifierWatcher", Watcher(items))
        .unwrap()
        .name(WATCHER)
        .unwrap()
        .build()
        .unwrap()
}

type Layout = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

/// The menu's entries: id, label, enabled.
fn menu(proxy: &Proxy) -> Vec<(i32, String, bool)> {
    let (_, (_, _, children)): (u32, Layout) = proxy
        .call("GetLayout", &(0i32, -1i32, Vec::<&str>::new()))
        .unwrap();
    let entry = |child: OwnedValue| {
        let entry = Structure::try_from(child).unwrap();
        let (id, properties, _): Layout = entry.try_into().unwrap();
        let text = |name: &str| {
            let value = properties.get(name)?;
            Some(value.downcast_ref::<String>().unwrap())
        };
        let label = text("type").or(text("label")).unwrap_or_default();
        let enabled = properties.get("enabled").map(|v| v.downcast_ref::<bool>());
        (id, label, enabled.is_none_or(|e| e.unwrap()))
    };
    children.into_iter().map(entry).collect()
}

#[test]
fn the_tray_shows_when_a_panel_does() {
    if !inside("the_tray_shows_when_a_panel_does", BUS) {
        return;
    }
    // As on GNOME: a session bus, and nobody to show the icon.
    let (tx, rx) = event_channel();
    let start = Instant::now();
    let mut tray = Tray::new(TrayLabels::default(), tx).unwrap();
    assert!(start.elapsed() < Duration::from_millis(400));
    assert!(!tray.is_available());

    let (items, registered) = channel();
    let first = panel(items);
    assert_eq!(next(&rx), DesktopEvent::TrayAvailable(true));
    assert!(tray.is_available());
    let service = registered.recv_timeout(WAIT).unwrap();

    let bus = Connection::session().unwrap();
    // Panels read a property again when its signal (NewIcon...) says so.
    let item: Proxy = zbus::blocking::proxy::Builder::new(&bus)
        .destination(service.clone())
        .unwrap()
        .path("/StatusNotifierItem")
        .unwrap()
        .interface("org.kde.StatusNotifierItem")
        .unwrap()
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .unwrap();
    let icon = || {
        let icons: Vec<(i32, i32, Vec<u8>)> = item.get_property("IconPixmap").unwrap();
        icons.into_iter().next().unwrap()
    };
    let id: String = item.get_property("Id").unwrap();
    assert_eq!(id, "deezrust");
    let (width, height, signature) = icon();
    assert_eq!((width, height, signature.len()), (32, 32, 32 * 32 * 4));
    item.call_method("Activate", &(0i32, 0i32)).unwrap();
    assert_eq!(next(&rx), DesktopEvent::ShowWindow);

    let entries = Proxy::new(&bus, service, "/MenuBar", "com.canonical.dbusmenu").unwrap();
    let labels = |menu: &[(i32, String, bool)]| {
        let labels: Vec<_> = menu.iter().map(|(_, label, _)| label.clone()).collect();
        labels.join("|")
    };
    let shown = menu(&entries);
    assert_eq!(
        labels(&shown),
        "Nothing playing|separator|Play|Next|Previous|separator|Show DeezRust|Quit"
    );
    assert!(!shown[0].2, "the track line is not a command");
    for (index, event) in [
        (2, DesktopEvent::TogglePlayPause),
        (3, DesktopEvent::Next),
        (4, DesktopEvent::Previous),
        (6, DesktopEvent::ShowWindow),
        (7, DesktopEvent::Quit),
    ] {
        let click = (shown[index].0, "clicked", Value::from(0), 0u32);
        entries.call_method("Event", &click).unwrap();
        assert_eq!(next(&rx), event, "{}", shown[index].1);
    }

    // What plays, the language and the icon variant follow.
    tray.set_now_playing(Some(&track(1, "One_More Time")), true);
    until("the track in the menu", || {
        labels(&menu(&entries)).starts_with("One__More Time — Daft Punk|separator|Pause|")
    });
    tray.set_labels(TrayLabels {
        quit: "Quitter".into(),
        ..Default::default()
    });
    until("the new language", || {
        labels(&menu(&entries)).ends_with("|Quitter")
    });
    tray.set_icon_png(dz_desktop::tray::ICON_DARK_PNG).unwrap();
    until("the new icon", || icon().2 != signature);

    // The panel goes, and comes back.
    drop(first);
    assert_eq!(next(&rx), DesktopEvent::TrayAvailable(false));
    assert!(!tray.is_available());
    let (items, registered) = channel();
    let _second = panel(items);
    assert_eq!(next(&rx), DesktopEvent::TrayAvailable(true));
    registered.recv_timeout(WAIT).unwrap();

    // With a panel there from the start, the answer is known at once.
    let (tx, _rx) = event_channel();
    assert!(Tray::new(TrayLabels::default(), tx).unwrap().is_available());
}

// ---------------------------------------------------------------------------------------------
// Notifications
// ---------------------------------------------------------------------------------------------

#[derive(Debug)]
struct Toast {
    app: String,
    replaces: u32,
    icon: String,
    title: String,
    body: String,
    entry: String,
    image: String,
}

struct Service(Sender<Toast>);

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Service {
    fn get_capabilities(&self) -> Vec<String> {
        vec!["body".into(), "body-markup".into()]
    }

    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app: String,
        replaces: u32,
        icon: String,
        title: String,
        body: String,
        _actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        _timeout: i32,
    ) -> u32 {
        let hint = |name: &str| {
            let hint = hints.get(name).map(|v| v.downcast_ref::<String>().unwrap());
            hint.unwrap_or_default()
        };
        let toast = Toast {
            app,
            replaces,
            icon,
            title,
            body,
            entry: hint("desktop-entry"),
            image: hint("image-path"),
        };
        let _ = self.0.send(toast);
        42
    }
}

fn notifications(toasts: Sender<Toast>) -> Connection {
    Builder::session()
        .unwrap()
        .serve_at("/org/freedesktop/Notifications", Service(toasts))
        .unwrap()
        .name("org.freedesktop.Notifications")
        .unwrap()
        .build()
        .unwrap()
}

#[test]
fn a_track_replaces_the_notification_of_the_last() {
    if !inside("a_track_replaces_the_notification_of_the_last", BUS) {
        return;
    }
    let notifier = Notifier::spawn(true, None);
    // Nobody to show this one.
    notifier.track_changed(&track(1, "Lost"));
    std::thread::sleep(Duration::from_millis(300));
    let (tx, toasts) = channel();
    let _service = notifications(tx);
    notifier.track_changed(&track(2, "Aerodynamic"));
    let first = toasts.recv_timeout(WAIT).unwrap();
    assert_eq!(first.title, "Aerodynamic");
    assert_eq!(first.body, "Daft Punk — Discovery &amp; &lt;more&gt;");
    assert_eq!((&*first.app, &*first.entry), ("DeezRust", "deezrust"));
    assert_eq!((first.replaces, &*first.icon), (0, "deezrust"));
    assert!(first.image.ends_with("icon-256.png"), "{}", first.image);
    assert!(std::fs::exists(&first.image).unwrap());
    // Said once; the next one takes its place.
    notifier.track_changed(&track(2, "Aerodynamic"));
    notifier.track_changed(&track(3, "Digital Love"));
    let second = toasts.recv_timeout(WAIT).unwrap();
    assert_eq!((&*second.title, second.replaces), ("Digital Love", 42));
}

/// Needs the network: the cover comes from Deezer.
#[test]
#[ignore = "downloads a cover from Deezer"]
fn the_notification_has_the_cover() {
    if !inside("the_notification_has_the_cover", BUS) {
        return;
    }
    let (tx, toasts) = channel();
    let _service = notifications(tx);
    let mut song = track(1, "One More Time");
    song.album.cover.md5 = "2e018122cb56986277102d2041a592c8".into();
    song.album.cover.kind = "cover".into();
    let notifier = Notifier::spawn(true, None);
    notifier.track_changed(&song);
    let image = toasts.recv_timeout(WAIT).unwrap().image;
    assert!(image.ends_with(".jpg"), "{image}");
    assert!(std::fs::read(image).unwrap().starts_with(&[0xFF, 0xD8]));
}

// ---------------------------------------------------------------------------------------------
// Start at login
// ---------------------------------------------------------------------------------------------

#[test]
fn the_desktop_starts_the_autostart_entry() {
    use std::os::unix::fs::PermissionsExt;

    if !inside("the_desktop_starts_the_autostart_entry", BUS) {
        return;
    }
    let dir = std::env::temp_dir().join(format!("dz-autostart-{}", std::process::id()));
    let config = dir.join("config");
    std::env::set_var("XDG_CONFIG_HOME", &config);
    // An AppImage with what needs escaping in its path; but `%`, for GLib looks for the program
    // before it reads `%%`. This test is what the AppImage has mounted.
    let image = dir.join(r#"Deez "$HOME" `é` \n.AppImage"#);
    std::fs::create_dir_all(&dir).unwrap();
    let script = format!("#!/bin/sh\necho \"$@\" > '{}/started'\n", dir.display());
    std::fs::write(&image, script).unwrap();
    std::fs::set_permissions(&image, PermissionsExt::from_mode(0o755)).unwrap();
    std::env::set_var("APPIMAGE", &image);
    std::env::set_var("APPDIR", std::env::current_exe().unwrap().parent().unwrap());

    assert!(!autostart::is_enabled());
    autostart::set_enabled(false).unwrap();
    autostart::set_enabled(true).unwrap();
    assert!(autostart::is_enabled());
    let entry = config.join("autostart/deezrust.desktop");
    match Command::new("gio").arg("launch").arg(&entry).output() {
        Ok(output) => {
            assert!(output.status.success(), "{output:?}");
            let started = || std::fs::read_to_string(dir.join("started"));
            until("the entry to start", || {
                started().is_ok_and(|args| args == "--minimized\n")
            });
        }
        Err(_) => eprintln!("no gio: the entry was not started"),
    }
    autostart::set_enabled(false).unwrap();
    assert!(!autostart::is_enabled() && !entry.exists());
    let _ = std::fs::remove_dir_all(dir);
}

// ---------------------------------------------------------------------------------------------
// No session bus
// ---------------------------------------------------------------------------------------------

#[test]
fn a_missing_or_stuck_bus_holds_nothing() {
    if !inside("a_missing_or_stuck_bus_holds_nothing", BUS) {
        return;
    }
    let start_all = || {
        let (tx, _rx) = event_channel();
        let start = Instant::now();
        let tray = Tray::new(TrayLabels::default(), tx.clone());
        let mut media = MediaControls::new(MediaConfig::default(), tx).unwrap();
        let notifier = Notifier::spawn(true, None);
        media.set_now_playing(&NowPlaying {
            track: track(1, "Lost"),
            position_ms: 0,
            playing: true,
        });
        notifier.track_changed(&track(1, "Lost"));
        drop((media, notifier));
        (tray, start.elapsed())
    };
    std::env::set_var("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nowhere");
    let (tray, took) = start_all();
    assert!(tray.is_err());
    assert!(took < Duration::from_millis(200), "{took:?}");

    // Accepts connections, never answers.
    let socket = std::env::temp_dir().join(format!("dz-stuck-{}", std::process::id()));
    let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let address = format!("unix:path={}", socket.display());
    std::env::set_var("DBUS_SESSION_BUS_ADDRESS", address);
    let (tray, took) = start_all();
    let _ = std::fs::remove_file(socket);
    assert!(!tray.unwrap().is_available());
    assert!(took < Duration::from_millis(900), "{took:?}");
}

// ---------------------------------------------------------------------------------------------
// Global shortcuts
// ---------------------------------------------------------------------------------------------

#[test]
fn shortcuts_work_on_x11() {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::{ConnectionExt as _, GrabMode, ModMask};
    use x11rb::protocol::xtest::ConnectionExt as _;

    if !inside("shortcuts_work_on_x11", X11) {
        return;
    }
    let (x11, screen) = x11rb::connect(None).unwrap();
    let root = x11.setup().roots[screen].root;
    let setup = x11.setup();
    let (min, max) = (setup.min_keycode, setup.max_keycode);
    let mapping = x11.get_keyboard_mapping(min, max - min + 1).unwrap();
    let mapping = mapping.reply().unwrap();
    let per_key = usize::from(mapping.keysyms_per_keycode);
    let code = |keysym: u32| {
        let mut keys = mapping.keysyms.chunks(per_key);
        min + keys.position(|k| k.contains(&keysym)).unwrap() as u8
    };
    let (ctrl, alt) = (code(0xffe3), code(0xffe9));
    let (space, right, left) = (code(0x20), code(0xff53), code(0xff51));
    let press = |key: u8| {
        for (kind, key) in [(2, ctrl), (2, alt), (2, key), (3, key), (3, alt), (3, ctrl)] {
            x11.xtest_fake_input(kind, key, 0, root, 0, 0, 0).unwrap();
        }
        x11.flush().unwrap();
    };
    // Another application has Ctrl+Alt+Left.
    let mods = ModMask::CONTROL | ModMask::M1;
    let (now, later) = (GrabMode::ASYNC, GrabMode::ASYNC);
    let grab = x11.grab_key(false, root, mods, left, now, later).unwrap();
    grab.check().unwrap();

    let (tx, rx) = event_channel();
    let (mut hotkeys, failures) = Hotkeys::new(Bindings::default(), true, tx).unwrap();
    let failed: Vec<_> = failures.iter().map(|f| f.action).collect();
    assert_eq!(failed, [HotkeyAction::Previous], "{failures:?}");
    press(space);
    assert_eq!(next(&rx), DesktopEvent::TogglePlayPause);
    press(right);
    assert_eq!(next(&rx), DesktopEvent::Next);
    assert!(hotkeys.set_enabled(false).is_empty());
    press(space);
    let quiet = rx.recv_timeout(Duration::from_millis(300));
    assert!(quiet.is_err(), "off, and yet: {quiet:?}");
    assert_eq!(hotkeys.set_enabled(true).len(), 1);
    press(space);
    assert_eq!(next(&rx), DesktopEvent::TogglePlayPause);

    // No X server where DISPLAY says: they all failed, none pretends to work.
    hotkeys.set_enabled(false);
    std::env::set_var("DISPLAY", ":7777");
    let failures = hotkeys.set_enabled(true);
    assert_eq!(failures.len(), HotkeyAction::ALL.len());
    assert!(failures[0].reason.contains("X server"), "{failures:?}");
}
