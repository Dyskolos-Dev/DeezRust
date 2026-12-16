//! Plays local MP3/FLAC files through dz-player, for manual checks.
//!
//! ```sh
//! cargo run -p dz-player --example play_file -- <file>... [--eq <preset>] [--device <name>]
//!     [--crossfade <secs>] [--gain <track loudness dB>] [--volume <0-100>] [--list-devices]
//! ```
//! While playing, type a command and Enter: `p` pause/resume, `n` next, `b` previous,
//! `s <secs>` seek, `v <0-100>` volume, `e <preset>` EQ preset, `e off`, `d <name>` device
//! (`d` alone: default), `q` quit.
use dz_core::model::Track;
use dz_core::settings::Audio;
use dz_player::{EqPreset, MediaSource, Player, PlayerEvent, SourceError, EQ_PRESETS};
use std::io::BufRead;
use std::path::PathBuf;
use std::sync::Arc;

fn usage() -> ! {
    eprintln!(
        "usage: play_file <file>... [--eq <preset>] [--device <name>] [--crossfade <secs>] \
         [--gain <dB>] [--volume <0-100>] [--list-devices]"
    );
    eprintln!("presets: {}", EQ_PRESETS.map(|p| p.name).join(", "));
    std::process::exit(2)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut files = Vec::new();
    let mut settings = Audio::default();
    let mut gain_db = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--list-devices" => {
                for d in Player::output_devices()? {
                    println!(
                        "{}{}",
                        d.name,
                        if d.is_default { "  (default)" } else { "" }
                    );
                }
                return Ok(());
            }
            "--eq" => {
                let name = args.next().unwrap_or_else(|| usage());
                let preset = EqPreset::by_name(&name).unwrap_or_else(|| usage());
                settings.equalizer = preset.to_settings(true);
            }
            "--device" => settings.output_device = Some(args.next().unwrap_or_else(|| usage())),
            "--crossfade" => {
                settings.crossfade_secs = args
                    .next()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or_else(|| usage())
            }
            "--gain" => gain_db = args.next().and_then(|s| s.parse().ok()),
            "--volume" => {
                settings.volume = args
                    .next()
                    .and_then(|s| s.parse::<f32>().ok())
                    .unwrap_or_else(|| usage())
                    / 100.0
            }
            "-h" | "--help" => usage(),
            _ => files.push(PathBuf::from(arg)),
        }
    }
    if files.is_empty() {
        usage();
    }

    let tracks: Vec<Track> = files
        .iter()
        .enumerate()
        .map(|(i, path)| Track {
            id: i as u64,
            title: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            gain_db,
            readable: true,
            ..Default::default()
        })
        .collect();
    let paths = Arc::new(files);
    let provider = Arc::new(move |track: &Track| -> Result<MediaSource, SourceError> {
        let path = paths.get(track.id as usize).ok_or("unknown track")?;
        Ok(MediaSource::from_file(path)?)
    });

    let player = Player::new(provider, settings.clone())?;
    let events = player.subscribe();
    player.set_queue(tracks, 0);

    // Commands from stdin.
    let control = player.clone();
    std::thread::spawn(move || {
        let mut settings = settings;
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            let (cmd, arg) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
            match cmd {
                "p" => control.toggle(),
                "n" => control.next(),
                "b" => control.previous(),
                "s" => {
                    if let Ok(secs) = arg.parse::<f64>() {
                        control.seek((secs * 1000.0) as u64);
                    }
                }
                "v" => {
                    if let Ok(v) = arg.parse::<f32>() {
                        control.set_volume(v / 100.0);
                    }
                }
                "e" => {
                    if arg == "off" {
                        settings.equalizer.enabled = false;
                    } else if let Some(p) = EqPreset::by_name(arg) {
                        settings.equalizer = p.to_settings(true);
                    } else {
                        println!("unknown preset");
                        continue;
                    }
                    control.set_audio_settings(settings.clone());
                }
                "d" => {
                    settings.output_device = (!arg.is_empty()).then(|| arg.to_string());
                    control.set_audio_settings(settings.clone());
                }
                "q" => std::process::exit(0),
                _ => println!("p | n | b | s <secs> | v <0-100> | e <preset|off> | d [name] | q"),
            }
        }
    });

    let mut ended = false;
    for event in events {
        match event {
            PlayerEvent::TrackChanged { track, index } => {
                println!(
                    "\n▶ {:?}: {}",
                    index,
                    track.map(|t| t.title).unwrap_or_default()
                )
            }
            PlayerEvent::StateChanged(state) => {
                println!("\n[{state:?}]");
                if ended && state == dz_player::PlaybackState::Stopped {
                    break;
                }
            }
            PlayerEvent::Position {
                position_ms,
                duration_ms,
            } => {
                let d = duration_ms.unwrap_or(0);
                print!(
                    "\r{:02}:{:02} / {:02}:{:02}   ",
                    position_ms / 60_000,
                    position_ms / 1000 % 60,
                    d / 60_000,
                    d / 1000 % 60
                );
                use std::io::Write;
                let _ = std::io::stdout().flush();
            }
            PlayerEvent::Error { track, message } => {
                eprintln!("\nerror ({:?}): {message}", track.map(|t| t.title))
            }
            PlayerEvent::EndOfQueue => ended = true,
            PlayerEvent::DeviceChanged { name } => println!("\noutput: {name}"),
            PlayerEvent::VolumeChanged { volume, muted } => {
                println!(
                    "\nvolume {:.0} %{}",
                    volume * 100.0,
                    if muted { " (muted)" } else { "" }
                )
            }
            PlayerEvent::QueueChanged(_) => {}
        }
    }
    Ok(())
}
