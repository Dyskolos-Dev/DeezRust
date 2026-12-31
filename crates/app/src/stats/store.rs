//! The SQLite file of the listening statistics: its schema, what is written to it and what is
//! read back for a period.
//!
//! Times are kept twice: `ts`, Unix seconds, and `local_ts`, the same moment on the clock of
//! the computer when it was recorded (Unix seconds shifted by the UTC offset of that moment).
//! Days, months and hours are counted on `local_ts`, so a play late in the evening stays on
//! its evening wherever the computer travels next.
use super::calendar::{civil_from_days, days_from_civil, weekday, DAY};
use dz_core::{AlbumRef, ArtistRef, Id, Picture, Track};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;

/// Raised whenever the tables change; [`migrate`] brings older files up to it.
pub const SCHEMA_VERSION: i32 = 1;
/// The file, in DeezRust's data folder.
pub const FILE_NAME: &str = "listening-stats.db";

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS plays (
    id INTEGER PRIMARY KEY,
    ts INTEGER NOT NULL,
    local_ts INTEGER NOT NULL,
    track_id INTEGER NOT NULL,
    title TEXT NOT NULL,
    artist_id INTEGER NOT NULL,
    artist_name TEXT NOT NULL,
    artist_picture TEXT NOT NULL,
    album_id INTEGER NOT NULL,
    album_title TEXT NOT NULL,
    cover_md5 TEXT NOT NULL,
    duration INTEGER NOT NULL,
    seconds INTEGER NOT NULL,
    source TEXT NOT NULL,
    offline INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS plays_by_time ON plays (local_ts);
CREATE TABLE IF NOT EXISTS skips (
    id INTEGER PRIMARY KEY,
    ts INTEGER NOT NULL,
    local_ts INTEGER NOT NULL,
    track_id INTEGER NOT NULL,
    seconds INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS skips_by_time ON skips (local_ts);
";

/// One track listened to long enough to count (see [`super::listening::counts`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Play {
    /// When it started, Unix seconds.
    pub ts: i64,
    pub track_id: Id,
    pub title: String,
    pub artist_id: Id,
    pub artist_name: String,
    pub artist_picture: String,
    pub album_id: Id,
    pub album_title: String,
    pub cover_md5: String,
    pub duration_secs: u32,
    /// How much of it was heard, in seconds.
    pub seconds: u32,
    /// Where it was played from: "album", "playlist", "flow", "search"…
    pub source: String,
    /// Played from a download, or without network.
    pub offline: bool,
}

impl Play {
    /// A play of `track` starting at `ts`, with nothing heard yet.
    pub fn of(track: &Track, ts: i64, source: &str, offline: bool) -> Self {
        let artist = track.artists.first();
        Self {
            ts,
            track_id: track.id,
            title: track.title.clone(),
            artist_id: artist.map_or(0, |a| a.id),
            artist_name: artist.map(|a| a.name.clone()).unwrap_or_default(),
            artist_picture: artist.map(|a| a.picture.md5.clone()).unwrap_or_default(),
            album_id: track.album.id,
            album_title: track.album.title.clone(),
            cover_md5: track.album.cover.md5.clone(),
            duration_secs: track.duration_secs,
            seconds: 0,
            source: source.to_owned(),
            offline,
        }
    }
}

/// A track left before it counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Skip {
    pub ts: i64,
    pub track_id: Id,
    pub seconds: u32,
}

/// The span of time the stats page looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Period {
    /// Today and the 6 days before.
    Week,
    /// Today and the 29 days before.
    #[default]
    Month,
    /// Since the 1st of January.
    Year,
    All,
}

impl Period {
    pub const ALL: [Period; 4] = [Period::Week, Period::Month, Period::Year, Period::All];

    /// The first local day of the period (`None`: since the start), `today` included.
    fn first_day(self, today: i64) -> Option<i64> {
        match self {
            Period::Week => Some(today - 6),
            Period::Month => Some(today - 29),
            Period::Year => Some(days_from_civil(civil_from_days(today).0, 1, 1)),
            Period::All => None,
        }
    }

    /// Bars per day (true) or per month.
    pub fn daily(self) -> bool {
        matches!(self, Period::Week | Period::Month)
    }
}

/// What a bar of the listening-time chart covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bucket {
    /// A local day, counted from 1970-01-01.
    Day(i64),
    Month {
        year: i32,
        month: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bar {
    pub bucket: Bucket,
    pub seconds: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TopArtist {
    pub artist: ArtistRef,
    pub plays: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TopAlbum {
    pub album: AlbumRef,
    pub artist: String,
    pub plays: u64,
}

/// Everything the stats page shows for a period.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub period: Period,
    /// Something was ever recorded, in any period.
    pub ever: bool,
    pub plays: u64,
    pub skips: u64,
    /// Time listened, in seconds.
    pub seconds: u64,
    /// Different tracks and artists.
    pub tracks: u64,
    pub artists: u64,
    /// The day listened to the most, and how long.
    pub busiest_day: Option<(i64, u64)>,
    pub top_artists: Vec<TopArtist>,
    /// The most played tracks, ready to play again, and how often each was played.
    pub top_tracks: Vec<Track>,
    pub track_plays: Vec<u64>,
    pub top_albums: Vec<TopAlbum>,
    pub chart: Vec<Bar>,
    /// Seconds listened per weekday (Monday first) and hour of the day.
    pub hours: [[u64; 24]; 7],
}

/// Opens (or creates) the stats file at `path`, its folder too, and brings its tables up to date.
pub fn open(path: &Path) -> rusqlite::Result<Connection> {
    if let Some(dir) = path.parent() {
        // A failure shows as the open's own error just below.
        let _ = std::fs::create_dir_all(dir);
    }
    let conn = Connection::open(path)?;
    // A crash loses at most the last write; readers never wait on the writer.
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.busy_timeout(std::time::Duration::from_secs(2))?;
    migrate(&conn)?;
    Ok(conn)
}

/// A store that lives in memory only (tests, and when the file cannot be opened).
pub fn open_in_memory() -> rusqlite::Result<Connection> {
    let conn = Connection::open_in_memory()?;
    migrate(&conn)?;
    Ok(conn)
}

/// Creates the tables, or upgrades them from an older version. A file from a newer DeezRust is
/// left as it is: its tables only grow.
pub fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    if version(conn)? >= SCHEMA_VERSION {
        return Ok(());
    }
    conn.execute_batch(SCHEMA)?;
    conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    Ok(())
}

/// The schema version of the file.
pub fn version(conn: &Connection) -> rusqlite::Result<i32> {
    conn.pragma_query_value(None, "user_version", |r| r.get(0))
}

/// The UTC offset of the computer's clock right now, in seconds.
pub fn local_offset(conn: &Connection) -> i64 {
    conn.query_row(
        "SELECT CAST(strftime('%s', 'now', 'localtime') AS INTEGER) \
         - CAST(strftime('%s', 'now') AS INTEGER)",
        [],
        |r| r.get(0),
    )
    .unwrap_or(0)
}

fn sql_id(id: Id) -> i64 {
    id as i64
}

/// Records a play whose start was `offset` seconds off UTC; returns its row.
pub fn insert_play(conn: &Connection, play: &Play, offset: i64) -> rusqlite::Result<i64> {
    conn.execute(
        "INSERT INTO plays (ts, local_ts, track_id, title, artist_id, artist_name, \
         artist_picture, album_id, album_title, cover_md5, duration, seconds, source, offline) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            play.ts,
            play.ts + offset,
            sql_id(play.track_id),
            play.title,
            sql_id(play.artist_id),
            play.artist_name,
            play.artist_picture,
            sql_id(play.album_id),
            play.album_title,
            play.cover_md5,
            play.duration_secs,
            play.seconds,
            play.source,
            play.offline,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// How long the last play of `track_id` was heard, now that more of it was. It started at `ts`,
/// or before when the app was closed meanwhile.
pub fn set_seconds(conn: &Connection, track_id: Id, ts: i64, seconds: u32) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE plays SET seconds = MAX(seconds, ?3) WHERE id = \
         (SELECT id FROM plays WHERE track_id = ?1 AND ts <= ?2 ORDER BY ts DESC, id DESC LIMIT 1)",
        params![sql_id(track_id), ts, seconds],
    )?;
    Ok(())
}

pub fn insert_skip(conn: &Connection, skip: &Skip, offset: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO skips (ts, local_ts, track_id, seconds) VALUES (?1, ?2, ?3, ?4)",
        params![
            skip.ts,
            skip.ts + offset,
            sql_id(skip.track_id),
            skip.seconds
        ],
    )?;
    Ok(())
}

/// Forgets everything; the file shrinks back.
pub fn clear(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch("DELETE FROM plays; DELETE FROM skips;")?;
    // Out of a transaction only; not worth failing the clearing for.
    let _ = conn.execute_batch("VACUUM;");
    Ok(())
}

const TOP_ARTISTS: usize = 5;
const TOP_TRACKS: usize = 10;
const TOP_ALBUMS: usize = 5;
/// "Tout" shows at most this many months.
const MAX_MONTHS: i64 = 36;

/// What was listened to during `period`, seen from `now_local` (the computer's clock, as
/// `local_ts`).
pub fn report(conn: &Connection, period: Period, now_local: i64) -> rusqlite::Result<Report> {
    let today = now_local.div_euclid(DAY);
    let from = period.first_day(today).map_or(i64::MIN, |d| d * DAY);
    let to = (today + 1) * DAY;
    let range = params![from, to];
    let within = "local_ts >= ?1 AND local_ts < ?2";

    let (plays, seconds, tracks, artists): (u64, u64, u64, u64) = conn.query_row(
        &format!(
            "SELECT COUNT(*), COALESCE(SUM(seconds), 0), COUNT(DISTINCT track_id), \
             COUNT(DISTINCT artist_id) FROM plays WHERE {within}"
        ),
        range,
        |r| Ok((count(r, 0)?, count(r, 1)?, count(r, 2)?, count(r, 3)?)),
    )?;
    let skips: u64 = conn.query_row(
        &format!("SELECT COUNT(*) FROM skips WHERE {within}"),
        range,
        |r| count(r, 0),
    )?;
    let ever = conn
        .query_row("SELECT 1 FROM plays LIMIT 1", [], |_| Ok(()))
        .optional()?
        .is_some();

    // Seconds per day, oldest first.
    let mut days: Vec<(i64, u64)> = Vec::new();
    {
        let mut stmt = conn.prepare(&format!(
            "SELECT local_ts / {DAY} AS day, SUM(seconds) FROM plays WHERE {within} \
             GROUP BY day ORDER BY day"
        ))?;
        let rows = stmt.query_map(range, |r| Ok((r.get(0)?, count(r, 1)?)))?;
        for row in rows {
            days.push(row?);
        }
    }
    // The most recent of the busiest.
    let busiest_day = days
        .iter()
        .copied()
        .filter(|(_, s)| *s > 0)
        .max_by_key(|(day, s)| (*s, *day));

    let mut hours = [[0u64; 24]; 7];
    {
        let mut stmt = conn.prepare(&format!(
            "SELECT local_ts / {DAY} AS day, (local_ts % {DAY}) / 3600 AS hour, SUM(seconds) \
             FROM plays WHERE {within} GROUP BY day, hour"
        ))?;
        let rows = stmt.query_map(range, |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, count(r, 2)?))
        })?;
        for row in rows {
            let (day, hour, secs) = row?;
            let hour = hour.clamp(0, 23) as usize;
            hours[weekday(day)][hour] += secs;
        }
    }

    let mut top_artists = Vec::new();
    {
        let mut stmt = conn.prepare(&format!(
            "SELECT artist_id, artist_name, artist_picture, COUNT(*) AS n, SUM(seconds) AS s, \
             MAX(id) FROM plays WHERE {within} GROUP BY artist_id \
             ORDER BY n DESC, s DESC, artist_name LIMIT {TOP_ARTISTS}"
        ))?;
        let rows = stmt.query_map(range, |r| {
            Ok(TopArtist {
                artist: ArtistRef {
                    id: r.get::<_, i64>(0)? as Id,
                    name: r.get(1)?,
                    picture: picture(r.get(2)?, "artist"),
                },
                plays: count(r, 3)?,
            })
        })?;
        for row in rows {
            top_artists.push(row?);
        }
    }

    let mut top_tracks = Vec::new();
    let mut track_plays = Vec::new();
    {
        // The other columns come from the latest play (SQLite takes them from the MAX row).
        let mut stmt = conn.prepare(&format!(
            "SELECT track_id, title, artist_id, artist_name, artist_picture, album_id, \
             album_title, cover_md5, duration, COUNT(*) AS n, SUM(seconds) AS s, MAX(id) \
             FROM plays WHERE {within} GROUP BY track_id \
             ORDER BY n DESC, s DESC, title LIMIT {TOP_TRACKS}"
        ))?;
        let rows = stmt.query_map(range, |r| {
            let track = Track {
                id: r.get::<_, i64>(0)? as Id,
                title: r.get(1)?,
                artists: vec![ArtistRef {
                    id: r.get::<_, i64>(2)? as Id,
                    name: r.get(3)?,
                    picture: picture(r.get(4)?, "artist"),
                }],
                album: AlbumRef {
                    id: r.get::<_, i64>(5)? as Id,
                    title: r.get(6)?,
                    cover: picture(r.get(7)?, "cover"),
                },
                duration_secs: r.get(8)?,
                // Deezer gives the rest (its token) when it is played.
                readable: true,
                ..Track::default()
            };
            Ok((track, count(r, 9)?))
        })?;
        for row in rows {
            let (track, n) = row?;
            top_tracks.push(track);
            track_plays.push(n);
        }
    }

    let mut top_albums = Vec::new();
    {
        let mut stmt = conn.prepare(&format!(
            "SELECT album_id, album_title, cover_md5, artist_name, COUNT(*) AS n, \
             SUM(seconds) AS s, MAX(id) FROM plays WHERE {within} AND album_id != 0 \
             GROUP BY album_id ORDER BY n DESC, s DESC, album_title LIMIT {TOP_ALBUMS}"
        ))?;
        let rows = stmt.query_map(range, |r| {
            Ok(TopAlbum {
                album: AlbumRef {
                    id: r.get::<_, i64>(0)? as Id,
                    title: r.get(1)?,
                    cover: picture(r.get(2)?, "cover"),
                },
                artist: r.get(3)?,
                plays: count(r, 4)?,
            })
        })?;
        for row in rows {
            top_albums.push(row?);
        }
    }

    Ok(Report {
        period,
        ever,
        plays,
        skips,
        seconds,
        tracks,
        artists,
        busiest_day,
        top_artists,
        top_tracks,
        track_plays,
        top_albums,
        chart: chart(period, today, &days),
        hours,
    })
}

/// A count or a sum of seconds (SQLite integers are signed).
fn count(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<u64> {
    Ok(row.get::<_, i64>(index)?.max(0) as u64)
}

fn picture(md5: String, kind: &str) -> Picture {
    Picture {
        md5,
        kind: kind.to_owned(),
    }
}

/// The bars of the period, empty ones included, from the seconds of each day.
fn chart(period: Period, today: i64, days: &[(i64, u64)]) -> Vec<Bar> {
    if let Some(first) = period.first_day(today).filter(|_| period.daily()) {
        return (first..=today)
            .map(|day| Bar {
                bucket: Bucket::Day(day),
                seconds: days.iter().find(|(d, _)| *d == day).map_or(0, |(_, s)| *s),
            })
            .collect();
    }
    let month_index = |day: i64| {
        let (y, m, _) = civil_from_days(day);
        i64::from(y) * 12 + i64::from(m) - 1
    };
    let last = month_index(today);
    let first = match period.first_day(today) {
        Some(day) => month_index(day),
        None => days
            .first()
            .map_or(last, |(day, _)| month_index(*day))
            .max(last - (MAX_MONTHS - 1)),
    };
    (first..=last)
        .map(|index| Bar {
            bucket: Bucket::Month {
                year: index.div_euclid(12) as i32,
                month: (index.rem_euclid(12) + 1) as u32,
            },
            seconds: days
                .iter()
                .filter(|(d, _)| month_index(*d) == index)
                .map(|(_, s)| s)
                .sum(),
        })
        .collect()
}

/// Every play, oldest first, as CSV (RFC 4180, comma separated, a header line).
pub fn csv(conn: &Connection) -> rusqlite::Result<String> {
    let mut out = String::from(
        "played_at_utc,played_at_local,track_id,title,artist_id,artist,album_id,album,\
         cover_md5,seconds_listened,duration,source,offline\r\n",
    );
    let mut stmt = conn.prepare(
        "SELECT ts, local_ts, track_id, title, artist_id, artist_name, album_id, album_title, \
         cover_md5, seconds, duration, source, offline FROM plays ORDER BY ts, id",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        let fields = [
            iso_time(r.get(0)?, true),
            iso_time(r.get(1)?, false),
            r.get::<_, i64>(2)?.to_string(),
            r.get(3)?,
            r.get::<_, i64>(4)?.to_string(),
            r.get(5)?,
            r.get::<_, i64>(6)?.to_string(),
            r.get(7)?,
            r.get(8)?,
            r.get::<_, i64>(9)?.to_string(),
            r.get::<_, i64>(10)?.to_string(),
            r.get(11)?,
            r.get::<_, bool>(12)?.to_string(),
        ];
        let line: Vec<String> = fields.iter().map(|f| csv_field(f)).collect();
        out.push_str(&line.join(","));
        out.push_str("\r\n");
    }
    Ok(out)
}

/// A CSV field, quoted when it has to be.
fn csv_field(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_owned()
    }
}

/// 2026-12-17T09:30:05 (with a Z when `utc`).
fn iso_time(ts: i64, utc: bool) -> String {
    let (y, m, d) = civil_from_days(ts.div_euclid(DAY));
    let secs = ts.rem_euclid(DAY);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}{}",
        secs / 3600,
        (secs / 60) % 60,
        secs % 60,
        if utc { "Z" } else { "" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_fields_are_quoted_when_needed() {
        assert_eq!(csv_field("plain"), "plain");
        assert_eq!(csv_field("a, b"), "\"a, b\"");
        assert_eq!(csv_field("say \"hi\""), "\"say \"\"hi\"\"\"");
    }

    #[test]
    fn times_read_as_iso() {
        assert_eq!(iso_time(0, true), "1970-01-01T00:00:00Z");
        assert_eq!(iso_time(1_781_688_605, false), "2026-06-17T09:30:05");
    }
}
