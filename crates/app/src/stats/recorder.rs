//! The stats file is only touched by a thread of its own: the UI never waits on the disk.
//! Notes are sent and forgotten; reads answer through a channel.
use super::listening::Note;
use super::store::{self, Period, Report};
use rusqlite::Connection;
use std::path::PathBuf;
use std::sync::mpsc;
use tokio::sync::oneshot;

type Reply<T> = oneshot::Sender<Result<T, String>>;

enum Command {
    Note(Note),
    Report(Period, Reply<Report>),
    Clear(Reply<()>),
    Csv(Reply<String>),
}

/// A handle to the stats thread; clones talk to the same one. The thread ends with the last.
#[derive(Clone)]
pub struct Recorder {
    tx: mpsc::Sender<Command>,
}

impl std::fmt::Debug for Recorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Recorder")
    }
}

/// Where the stats live.
#[derive(Debug, Clone)]
pub enum Place {
    File(PathBuf),
    Memory,
}

impl Recorder {
    pub fn start(place: Place) -> Self {
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("listening-stats".into())
            .spawn(move || run(&place, &rx));
        if let Err(e) = spawned {
            tracing::warn!("the listening stats cannot start: {e}");
        }
        Self { tx }
    }

    fn send(&self, command: Command) {
        // Gone only when the thread could not start: nothing is recorded then.
        let _ = self.tx.send(command);
    }

    pub fn note(&self, note: Note) {
        self.send(Command::Note(note));
    }

    async fn ask<T>(&self, command: impl FnOnce(Reply<T>) -> Command) -> Result<T, String> {
        let (reply, answer) = oneshot::channel();
        self.send(command(reply));
        answer
            .await
            .unwrap_or_else(|_| Err("the statistics are unavailable".to_owned()))
    }

    pub async fn report(self, period: Period) -> Result<Report, String> {
        self.ask(|reply| Command::Report(period, reply)).await
    }

    pub async fn clear(self) -> Result<(), String> {
        self.ask(Command::Clear).await
    }

    pub async fn csv(self) -> Result<String, String> {
        self.ask(Command::Csv).await
    }
}

fn open(place: &Place) -> Result<Connection, String> {
    let opened = match place {
        Place::File(path) => store::open(path),
        Place::Memory => store::open_in_memory(),
    };
    opened.map_err(|e| e.to_string())
}

/// Unix seconds now.
pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn run(place: &Place, rx: &mpsc::Receiver<Command>) {
    let conn = open(place);
    if let Err(e) = &conn {
        tracing::warn!("the listening stats cannot be opened: {e}");
    }
    for command in rx {
        let conn = match &conn {
            Ok(conn) => conn,
            Err(e) => {
                refuse(command, e);
                continue;
            }
        };
        let text = |e: rusqlite::Error| e.to_string();
        match command {
            Command::Note(note) => {
                let offset = store::local_offset(conn);
                let written = match &note {
                    Note::Play(play) => store::insert_play(conn, play, offset).map(|_| ()),
                    Note::Heard {
                        track_id,
                        ts,
                        seconds,
                    } => store::set_seconds(conn, *track_id, *ts, *seconds),
                    Note::Skip(skip) => store::insert_skip(conn, skip, offset),
                };
                if let Err(e) = written {
                    tracing::warn!("a listening stat was not written: {e}");
                }
            }
            Command::Report(period, reply) => {
                let now_local = unix_now() + store::local_offset(conn);
                let _ = reply.send(store::report(conn, period, now_local).map_err(text));
            }
            Command::Clear(reply) => {
                let _ = reply.send(store::clear(conn).map_err(text));
            }
            Command::Csv(reply) => {
                let _ = reply.send(store::csv(conn).map_err(text));
            }
        }
    }
}

/// Answers with the reason the file could not be opened.
fn refuse(command: Command, error: &str) {
    let error = error.to_owned();
    match command {
        Command::Note(_) => {}
        Command::Report(_, reply) => {
            let _ = reply.send(Err(error));
        }
        Command::Clear(reply) => {
            let _ = reply.send(Err(error));
        }
        Command::Csv(reply) => {
            let _ = reply.send(Err(error));
        }
    }
}
