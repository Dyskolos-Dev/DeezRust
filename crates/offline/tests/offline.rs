mod common;

use std::io::{Read, Seek, SeekFrom};
use std::sync::atomic::Ordering;
use std::time::Duration;

use common::*;
use dz_core::{Album, AudioQuality, Id, Picture, Playlist};
use dz_offline::{CollectionKind, DownloadManager, Error, Event, ItemStatus};
use tokio::sync::broadcast;

const Q: AudioQuality = AudioQuality::Mp3_128;

fn read_all(lib: &dz_offline::Library, id: Id) -> Vec<u8> {
    let mut out = Vec::new();
    lib.open(id).unwrap().read_to_end(&mut out).unwrap();
    out
}

/// Waits (bounded) for an event matching `pred`.
async fn expect_event(rx: &mut broadcast::Receiver<Event>, pred: impl Fn(&Event) -> bool) -> Event {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            match rx.recv().await {
                Ok(ev) if pred(&ev) => return ev,
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(e) => panic!("event channel closed: {e}"),
            }
        }
    })
    .await
    .expect("expected event did not arrive")
}

async fn until(what: &str, mut cond: impl FnMut() -> bool) {
    for _ in 0..400 {
        if cond() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("timed out waiting for: {what}");
}

fn status_of(m: &DownloadManager, id: Id) -> Option<ItemStatus> {
    m.snapshot()
        .items
        .iter()
        .find(|i| i.track.id == id)
        .map(|i| i.status)
}

fn playlist(id: Id, tracks: &[Id]) -> Playlist {
    Playlist {
        id,
        title: format!("Playlist {id}"),
        picture: Picture {
            md5: format!("plmd5{id}"),
            kind: "playlist".into(),
        },
        tracks: tracks.iter().map(|t| track(*t)).collect(),
        ..Playlist::default()
    }
}

#[tokio::test]
async fn download_then_decrypt_round_trip() {
    let env = Env::new();
    let fetcher = FakeFetcher::new();
    let m = env.manager(&fetcher);
    let mut events = m.subscribe();

    m.download_track(track(1), Q).unwrap();
    expect_event(&mut events, |e| {
        matches!(e, Event::TrackDone { track_id: 1, .. })
    })
    .await;
    settle(&m).await;

    let lib = m.library();
    assert!(lib.is_downloaded(1));
    assert!(!lib.is_downloaded(2));
    assert_eq!(read_all(lib, 1), audio_bytes(1, AUDIO_LEN));

    let d = lib.downloaded_track(1).unwrap().unwrap();
    assert_eq!(d.track, track(1));
    assert_eq!(d.quality, Q);
    assert!(d.explicit);
    assert!(
        d.size_bytes > AUDIO_LEN as u64,
        "ciphertext = data + tags + header"
    );
    assert_eq!(
        lib.total_size().unwrap(),
        d.size_bytes + lib_covers_size(lib)
    );

    // The file on disk is not the audio.
    let raw = std::fs::read(&d.file).unwrap();
    let probe = &audio_bytes(1, AUDIO_LEN)[1000..1032];
    assert!(!raw.windows(probe.len()).any(|w| w == probe));
    assert!(std::fs::read_dir(lib.root().join("tmp"))
        .unwrap()
        .next()
        .is_none());
    lib.verify_track(1).unwrap();
}

fn lib_covers_size(lib: &dz_offline::Library) -> u64 {
    std::fs::read_dir(lib.root().join("covers"))
        .unwrap()
        .flatten()
        .map(|e| e.metadata().unwrap().len())
        .sum()
}

#[tokio::test]
async fn covers_are_cached_and_cleaned_up() {
    let env = Env::new();
    let fetcher = FakeFetcher::new();
    let m = env.manager(&fetcher);
    m.download_track(track(1), Q).unwrap();
    m.download_track(track(2), Q).unwrap();
    settle(&m).await;
    let lib = m.library();
    let cover = track(1).album.cover;
    assert_eq!(lib.cover_bytes(&cover).unwrap(), b"jpeg:covermd5");
    assert!(lib.cover_path(&track(1).artists[0].picture).is_some());
    // Same album and artist: fetched once each (give or take two workers racing).
    assert!(fetcher.cover_fetches.load(Ordering::SeqCst) <= 4);

    m.delete_track(1).unwrap();
    assert!(lib.cover_path(&cover).is_some(), "track 2 still uses it");
    m.delete_track(2).unwrap();
    assert!(lib.cover_path(&cover).is_none());
    assert_eq!(lib.total_size().unwrap(), 0);
}

#[tokio::test]
async fn seek_into_the_middle() {
    let env = Env::new();
    let fetcher = FakeFetcher::new();
    let m = env.manager(&fetcher);
    m.download_track(track(7), Q).unwrap();
    settle(&m).await;
    let plain = audio_bytes(7, AUDIO_LEN);

    let mut r = m.library().open(7).unwrap();
    assert_eq!(r.len(), AUDIO_LEN as u64);
    r.seek(SeekFrom::Start(100_000)).unwrap();
    let mut buf = [0u8; 4096];
    r.read_exact(&mut buf).unwrap();
    assert_eq!(&buf[..], &plain[100_000..104_096]);

    // Straddling a 64 KiB chunk boundary, going backwards, then relative to the end.
    r.seek(SeekFrom::Start(65_536 - 10)).unwrap();
    r.read_exact(&mut buf[..20]).unwrap();
    assert_eq!(&buf[..20], &plain[65_526..65_546]);
    r.seek(SeekFrom::Start(5)).unwrap();
    r.read_exact(&mut buf[..8]).unwrap();
    assert_eq!(&buf[..8], &plain[5..13]);
    r.seek(SeekFrom::End(-100)).unwrap();
    let mut tail = Vec::new();
    r.read_to_end(&mut tail).unwrap();
    assert_eq!(tail, &plain[AUDIO_LEN - 100..]);

    // The reader can move to another thread, like the player's decoder thread.
    let handle = std::thread::spawn(move || {
        r.seek(SeekFrom::Start(150_000)).unwrap();
        let mut b = [0u8; 16];
        r.read_exact(&mut b).unwrap();
        b
    });
    assert_eq!(&handle.join().unwrap()[..], &plain[150_000..150_016]);
}

#[tokio::test]
async fn tampered_file_fails_cleanly() {
    let env = Env::new();
    let fetcher = FakeFetcher::new();
    let m = env.manager(&fetcher);
    for id in [1, 2, 3] {
        m.download_track(track(id), Q).unwrap();
    }
    settle(&m).await;
    let lib = m.library();

    // A flipped byte in the middle: earlier data still reads, the damaged chunk errors out.
    let path = lib.downloaded_track(1).unwrap().unwrap().file;
    let mut bytes = std::fs::read(&path).unwrap();
    let at = bytes.len() / 2;
    bytes[at] ^= 0x01;
    std::fs::write(&path, &bytes).unwrap();
    let mut r = lib.open(1).unwrap();
    let mut first = vec![0u8; 1000];
    r.read_exact(&mut first).unwrap();
    assert_eq!(first, audio_bytes(1, AUDIO_LEN)[..1000]);
    let err = r.read_to_end(&mut Vec::new()).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    assert!(matches!(lib.verify_track(1), Err(Error::Corrupt(_))));

    // Truncated file.
    let path = lib.downloaded_track(2).unwrap().unwrap().file;
    let bytes = std::fs::read(&path).unwrap();
    std::fs::write(&path, &bytes[..bytes.len() - 5000]).unwrap();
    let failed = lib.open(2).and_then(|mut r| r.verify());
    assert!(matches!(failed, Err(Error::Corrupt(_))), "{failed:?}");

    // Garbage instead of a header.
    let path = lib.downloaded_track(3).unwrap().unwrap().file;
    std::fs::write(&path, b"this is not an offline file at all, just text").unwrap();
    assert!(matches!(lib.open(3), Err(Error::Corrupt(_))));

    // Unknown track.
    assert!(matches!(lib.open(99), Err(Error::NotDownloaded(99))));
}

#[tokio::test]
async fn interrupted_download_resumes_after_restart() {
    let env = Env::new();
    // Track 1 loses its connection halfway and never recovers; track 2 is fine.
    let stalling = FakeFetcher::new().with(|b| {
        b.stall.insert(1);
    });
    {
        let m = env.manager(&stalling);
        m.download_track(track(2), Q).unwrap();
        m.download_track(track(1), Q).unwrap();
        until("track 1 in flight", || {
            m.snapshot()
                .items
                .iter()
                .any(|i| i.track.id == 1 && i.status == ItemStatus::Downloading && i.bytes > 0)
        })
        .await;
        until("track 2 done", || m.library().is_downloaded(2)).await;
        // The app quits mid-download.
        m.shutdown().await;
        assert!(
            !m.library().is_downloaded(1),
            "a partial download is never visible"
        );
        assert!(std::fs::read_dir(m.library().root().join("tmp"))
            .unwrap()
            .next()
            .is_none());
        assert!(matches!(
            m.download_track(track(3), Q),
            Err(Error::Shutdown)
        ));
    }
    // A crash can also leave debris behind: a half-written file and a file the index never saw.
    let root = env.config().root;
    std::fs::write(root.join("tmp").join("1-99.part"), b"half a file").unwrap();
    std::fs::write(root.join("tracks").join("555.dzo"), b"orphan").unwrap();

    // Restart with a working connection: the queue was persisted and resumes by itself.
    let fetcher = FakeFetcher::new();
    let m = env.manager(&fetcher);
    assert_eq!(
        m.snapshot().items.len(),
        1,
        "track 1 is still queued after the restart"
    );
    settle(&m).await;
    assert_eq!(read_all(m.library(), 1), audio_bytes(1, AUDIO_LEN));
    assert_eq!(read_all(m.library(), 2), audio_bytes(2, AUDIO_LEN));
    assert_eq!(
        fetcher.attempts_of(2),
        0,
        "finished downloads are not repeated"
    );
    assert!(m.snapshot().items.is_empty());
    assert!(!root.join("tracks").join("555.dzo").exists());
    assert!(std::fs::read_dir(root.join("tmp"))
        .unwrap()
        .next()
        .is_none());
}

#[tokio::test]
async fn playlist_sync_adds_and_drops_tracks() {
    let env = Env::new();
    let fetcher = FakeFetcher::new();
    let m = env.manager(&fetcher);
    let lib = m.library().clone();
    let mut events = m.subscribe();

    // Track 3 is also downloaded on its own, so it must survive the playlist.
    m.download_track(track(3), Q).unwrap();
    settle(&m).await;

    let mut v1 = playlist(10, &[1, 2, 3]);
    v1.tracks.push({
        let mut t = track(8);
        t.readable = false;
        t
    });
    let report = m.download_playlist(&v1, Q).unwrap();
    assert_eq!(report.added, vec![1, 2, 3]);
    assert!(report.removed.is_empty());
    assert_eq!(report.queued, 2, "track 3 is already there");
    assert_eq!(report.skipped, 1, "track 8 is not readable");
    expect_event(&mut events, |e| {
        matches!(
            e,
            Event::CollectionDone {
                kind: CollectionKind::Playlist,
                id: 10
            }
        )
    })
    .await;
    settle(&m).await;

    let info = lib
        .collection(CollectionKind::Playlist, 10)
        .unwrap()
        .unwrap();
    assert_eq!(info.track_ids, vec![1, 2, 3]);
    assert!(info.is_complete());
    assert_eq!(info.title, "Playlist 10");
    assert_eq!(lib.playlists().unwrap().len(), 1);
    assert!(lib.albums().unwrap().is_empty());
    assert_eq!(
        lib.collection_tracks(CollectionKind::Playlist, 10)
            .unwrap()
            .len(),
        3
    );

    // The playlist changed upstream: 1 was removed, 4 was added.
    let v2 = playlist(10, &[2, 3, 4]);
    let report = m.sync_playlist(&v2, Q).unwrap();
    assert_eq!(
        (report.added.clone(), report.removed.clone(), report.queued),
        (vec![4], vec![1], 1)
    );
    assert!(
        !lib.is_downloaded(1),
        "dropped from the playlist, so deleted"
    );
    assert!(!lib.root().join("tracks").join("1.dzo").exists());
    settle(&m).await;
    assert_eq!(read_all(&lib, 4), audio_bytes(4, AUDIO_LEN));
    let offline = lib.offline_playlist(10).unwrap().unwrap();
    assert_eq!(
        offline.tracks.iter().map(|t| t.id).collect::<Vec<_>>(),
        vec![2, 3, 4]
    );
    assert_eq!(offline.title, "Playlist 10");

    // Syncing something never downloaded is refused.
    assert!(matches!(
        m.sync_playlist(&playlist(11, &[1]), Q),
        Err(Error::NotFound(_))
    ));

    // Deleting the playlist keeps what was downloaded on its own.
    assert!(m.delete_collection(CollectionKind::Playlist, 10).unwrap());
    assert!(lib.is_downloaded(3));
    assert!(!lib.is_downloaded(2) && !lib.is_downloaded(4));
    assert!(lib
        .collection(CollectionKind::Playlist, 10)
        .unwrap()
        .is_none());
    assert!(!m.delete_collection(CollectionKind::Playlist, 10).unwrap());
}

#[tokio::test]
async fn album_download_reports_progress_and_offline_page() {
    let env = Env::new();
    let fetcher = FakeFetcher::new();
    let m = env.manager(&fetcher);
    let mut events = m.subscribe();
    let album = Album {
        id: 5,
        title: "Album".into(),
        cover: Picture {
            md5: "albummd5".into(),
            kind: "cover".into(),
        },
        tracks: vec![track(1), track(2)],
        ..Album::default()
    };
    m.download_album(&album, Q).unwrap();
    let mut done_counts = Vec::new();
    loop {
        match expect_event(&mut events, |e| {
            matches!(
                e,
                Event::CollectionProgress { .. } | Event::CollectionDone { .. }
            )
        })
        .await
        {
            Event::CollectionProgress { done, total, .. } => {
                assert_eq!(total, 2);
                done_counts.push(done);
            }
            Event::CollectionDone { kind, id } => {
                assert_eq!((kind, id), (CollectionKind::Album, 5));
                break;
            }
            _ => unreachable!(),
        }
    }
    assert_eq!(*done_counts.last().unwrap(), 2);
    assert!(done_counts.windows(2).all(|w| w[0] <= w[1]));
    settle(&m).await;
    let lib = m.library();
    let page = lib.offline_album(5).unwrap().unwrap();
    assert_eq!(page.title, "Album");
    assert_eq!(page.tracks.len(), 2);
    assert!(
        lib.cover_path(&album.cover).is_some(),
        "the album's own cover is cached too"
    );
    assert_eq!(
        lib.albums().unwrap()[0].size_bytes,
        lib.tracks()
            .unwrap()
            .iter()
            .map(|t| t.size_bytes)
            .sum::<u64>()
    );
}

#[tokio::test]
async fn size_limit_refuses_new_downloads() {
    let env = Env::new();
    let fetcher = FakeFetcher::new();
    let mut cfg = env.config();
    cfg.max_size_mb = 1;
    let m = env.manager_for(dz_offline::Library::load(&cfg).unwrap(), &fetcher);

    // Each 10 s track at 128 kbps is estimated at 160 kB: six fit in 1 MB, a seventh does not.
    m.pause_all();
    for id in 1..=6 {
        m.download_track(track(id), Q).unwrap();
    }
    let err = m.download_track(track(7), Q).unwrap_err();
    assert!(matches!(err, Error::LimitReached { .. }), "{err}");
    let message = err.to_string();
    assert!(
        message.contains("full") && message.contains("limit is 1 MB"),
        "{message}"
    );
    assert!(!err.is_retryable());

    // A collection that cannot fit is refused as a whole.
    let before = m.snapshot().items.len();
    assert!(matches!(
        m.download_playlist(&playlist(20, &[11, 12, 13]), Q),
        Err(Error::LimitReached { .. })
    ));
    assert_eq!(m.snapshot().items.len(), before);
    assert!(m
        .library()
        .collection(CollectionKind::Playlist, 20)
        .unwrap()
        .is_none());

    // Making room lets a download in again.
    m.cancel(6).unwrap();
    m.download_track(track(7), Q).unwrap();
}

#[tokio::test]
async fn size_limit_is_enforced_on_the_real_size() {
    let env = Env::new();
    // Tracks claim 1 s (16 kB) but weigh 700 kB: the estimate lets both in, the real size cannot.
    let fetcher = FakeFetcher::new().with(|b| {
        for id in [1, 2] {
            b.len.insert(id, 700_000);
        }
    });
    let mut cfg = env.config();
    cfg.max_size_mb = 1;
    let m = env.manager_for(dz_offline::Library::load(&cfg).unwrap(), &fetcher);
    let mut events = m.subscribe();
    for id in [1, 2] {
        let mut t = track(id);
        t.duration_secs = 1;
        m.download_track(t, Q).unwrap();
    }
    let failed = expect_event(&mut events, |e| matches!(e, Event::TrackFailed { .. })).await;
    let Event::TrackFailed { error, .. } = failed else {
        unreachable!()
    };
    assert!(error.contains("library is full"), "{error}");
    settle(&m).await;
    assert_eq!(m.library().tracks().unwrap().len(), 1);
    assert!(m.library().total_size().unwrap() <= 1024 * 1024);
    let failed = m.snapshot().items;
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].status, ItemStatus::Failed);
    assert_eq!(failed[0].attempts, 1, "a full library is not retried");
}

#[tokio::test]
async fn failures_retry_with_backoff_then_give_up() {
    let env = Env::new();
    let fetcher = FakeFetcher::new().with(|b| {
        b.fail_times.insert(1, 2); // two network errors, then fine
        b.permanent.insert(2); // removed from Deezer
        b.fail_times.insert(3, 100); // never recovers
    });
    let m = env.manager(&fetcher);
    let mut events = m.subscribe();
    for id in [1, 2, 3] {
        m.download_track(track(id), Q).unwrap();
    }
    settle(&m).await;

    assert_eq!(read_all(m.library(), 1), audio_bytes(1, AUDIO_LEN));
    assert_eq!(fetcher.attempts_of(1), 3);
    assert_eq!(
        fetcher.attempts_of(2),
        1,
        "permanent errors are not retried"
    );
    assert_eq!(fetcher.attempts_of(3), 3, "max_attempts = 3");

    let mut retries = Vec::new();
    let mut failed = Vec::new();
    while let Ok(ev) = events.try_recv() {
        match ev {
            Event::TrackRetrying {
                track_id: 1,
                attempt,
                delay,
                ..
            } => retries.push((attempt, delay)),
            Event::TrackFailed { track_id, error } => failed.push((track_id, error)),
            _ => {}
        }
    }
    assert_eq!(
        retries,
        vec![
            (1, Duration::from_millis(20)),
            (2, Duration::from_millis(40))
        ]
    );
    failed.sort();
    assert_eq!(failed.iter().map(|f| f.0).collect::<Vec<_>>(), vec![2, 3]);
    assert!(failed[0].1.contains("removed"));

    let items = m.snapshot().items;
    assert!(items.iter().all(|i| i.status == ItemStatus::Failed));
    assert_eq!(items.len(), 2);

    // The failed entries survive a restart and can be retried once the cause is gone.
    m.shutdown().await;
    fetcher.with(|b| {
        b.permanent.clear();
        b.fail_times.clear();
    });
    let m = env.manager(&fetcher);
    assert_eq!(m.snapshot().items.len(), 2);
    assert_eq!(m.retry_failed(), 2);
    settle(&m).await;
    assert!(m.library().is_downloaded(2) && m.library().is_downloaded(3));
    assert!(m.snapshot().items.is_empty());
}

#[tokio::test]
async fn pause_resume_and_cancel() {
    let env = Env::new();
    let fetcher = FakeFetcher::new().with(|b| b.piece_delay = Duration::from_millis(25));
    let m = env.manager(&fetcher);
    let mut events = m.subscribe();
    let running = |m: &DownloadManager, id| status_of(m, id) == Some(ItemStatus::Downloading);

    // Global pause: the running download goes back to the queue, nothing new starts.
    m.download_track(track(1), Q).unwrap();
    until("1 running", || running(&m, 1)).await;
    m.pause_all();
    assert!(m.is_paused());
    until("1 stopped", || status_of(&m, 1) == Some(ItemStatus::Queued)).await;
    m.download_track(track(2), Q).unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(status_of(&m, 2), Some(ItemStatus::Queued));
    assert!(m.snapshot().paused);
    m.wait_idle().await; // a paused queue counts as idle
    assert!(!m.library().is_downloaded(1));
    m.resume_all();
    settle(&m).await;
    assert!(m.library().is_downloaded(1) && m.library().is_downloaded(2));

    // Pause one running track, let the other finish, then resume it.
    m.download_track(track(3), Q).unwrap();
    until("3 running", || running(&m, 3)).await;
    m.pause(3).unwrap();
    until("3 paused", || status_of(&m, 3) == Some(ItemStatus::Paused)).await;
    expect_event(&mut events, |e| {
        matches!(e, Event::TrackPaused { track_id: 3 })
    })
    .await;
    m.wait_idle().await;
    assert!(!m.library().is_downloaded(3));
    m.resume(3).unwrap();
    settle(&m).await;
    assert_eq!(read_all(m.library(), 3), audio_bytes(3, AUDIO_LEN));

    // Cancel a running track: it leaves the queue and nothing is kept.
    m.download_track(track(4), Q).unwrap();
    until("4 running", || running(&m, 4)).await;
    assert!(m.cancel(4).unwrap());
    expect_event(&mut events, |e| {
        matches!(e, Event::TrackCancelled { track_id: 4 })
    })
    .await;
    settle(&m).await;
    assert!(m.snapshot().items.is_empty());
    assert!(!m.library().is_downloaded(4));
    assert!(std::fs::read_dir(m.library().root().join("tmp"))
        .unwrap()
        .next()
        .is_none());
    assert!(!m.cancel(4).unwrap());

    // Cancel a collection: its queued tracks go, the ones asked for on their own stay.
    m.pause_all();
    m.download_track(track(21), Q).unwrap();
    m.download_playlist(&playlist(30, &[21, 22, 23]), Q)
        .unwrap();
    assert_eq!(
        m.cancel_collection(CollectionKind::Playlist, 30).unwrap(),
        2
    );
    assert_eq!(
        m.snapshot()
            .items
            .iter()
            .map(|i| i.track.id)
            .collect::<Vec<_>>(),
        vec![21]
    );
    assert_eq!(m.cancel_all().unwrap(), 1);
}

#[tokio::test]
async fn library_moves_to_another_folder() {
    let env = Env::new();
    let fetcher = FakeFetcher::new();
    let m = env.manager(&fetcher);
    let lib = m.library().clone();
    m.download_playlist(&playlist(10, &[1, 2]), Q).unwrap();
    settle(&m).await;
    let old = lib.root();

    // Not into itself.
    assert!(matches!(
        m.move_library(old.join("inside")).await,
        Err(Error::InvalidDestination(_))
    ));
    assert!(matches!(
        lib.move_to(old.parent().unwrap()),
        Err(Error::InvalidDestination(_))
    ));
    assert_eq!(read_all(&lib, 1), audio_bytes(1, AUDIO_LEN));

    let new = env.dir.path().join("elsewhere");
    m.move_library(&new).await.unwrap();
    assert_eq!(lib.root(), new);
    assert_eq!(read_all(&lib, 1), audio_bytes(1, AUDIO_LEN));
    assert_eq!(read_all(&lib, 2), audio_bytes(2, AUDIO_LEN));
    assert!(lib.cover_path(&track(1).album.cover).is_some());
    assert_eq!(
        lib.collection(CollectionKind::Playlist, 10)
            .unwrap()
            .unwrap()
            .track_ids,
        vec![1, 2]
    );
    assert!(!old.join("index.sqlite3").exists());
    assert!(std::fs::read_dir(old.join("tracks")).map_or(true, |mut d| d.next().is_none()));

    // New downloads land in the new folder, and a fresh start finds everything there.
    m.download_track(track(3), Q).unwrap();
    settle(&m).await;
    assert!(new.join("tracks").join("3.dzo").exists());
    m.shutdown().await;
    let mut cfg = env.config();
    cfg.root = new;
    let reopened = dz_offline::Library::load(&cfg).unwrap();
    assert_eq!(reopened.tracks().unwrap().len(), 3);
    assert_eq!(read_all(&reopened, 3), audio_bytes(3, AUDIO_LEN));

    // A folder that already holds a library is not overwritten.
    let other = env.dir.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("index.sqlite3"), b"x").unwrap();
    assert!(matches!(
        reopened.move_to(&other),
        Err(Error::InvalidDestination(_))
    ));
}

#[tokio::test]
async fn key_is_kept_across_restarts_and_files_need_it() {
    let env = Env::new();
    let fetcher = FakeFetcher::new();
    {
        let m = env.manager(&fetcher);
        m.download_track(track(1), Q).unwrap();
        settle(&m).await;
        m.shutdown().await;
    }
    let again = env.library();
    assert_eq!(
        read_all(&again, 1),
        audio_bytes(1, AUDIO_LEN),
        "same key after a restart"
    );
    drop(again);

    // Losing the key makes the files unreadable: the library drops them rather than serve junk.
    std::fs::remove_file(env.config().key_path).unwrap();
    let fresh = env.library();
    assert!(fresh.tracks().unwrap().is_empty());
    assert!(!fresh.is_downloaded(1));
    assert!(std::fs::read_dir(fresh.root().join("tracks"))
        .unwrap()
        .next()
        .is_none());
}

#[tokio::test]
async fn quality_actually_served_is_recorded() {
    let env = Env::new();
    let fetcher = FakeFetcher::new(); // serves FLAC requests as MP3 320
    let m = env.manager(&fetcher);
    m.download_track(track(1), AudioQuality::Flac).unwrap();
    settle(&m).await;
    assert_eq!(
        m.library().downloaded_track(1).unwrap().unwrap().quality,
        AudioQuality::Mp3_320
    );
}

#[tokio::test]
async fn unreadable_tracks_and_repeats() {
    let env = Env::new();
    let fetcher = FakeFetcher::new();
    let m = env.manager(&fetcher);
    let mut t = track(1);
    t.readable = false;
    assert!(matches!(m.download_track(t, Q), Err(Error::Unavailable(1))));

    m.download_track(track(2), Q).unwrap();
    m.download_track(track(2), Q).unwrap(); // already queued: no second download
    settle(&m).await;
    m.download_track(track(2), Q).unwrap(); // already downloaded
    settle(&m).await;
    assert_eq!(fetcher.attempts_of(2), 1);
    assert_eq!(fetcher.fetches.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn concurrency_follows_the_settings() {
    let env = Env::new();
    let fetcher = FakeFetcher::new().with(|b| b.piece_delay = Duration::from_millis(40));
    let m = env.manager(&fetcher); // concurrent = 2
    for id in 1..=5 {
        m.download_track(track(id), Q).unwrap();
    }
    until("two running", || {
        m.snapshot()
            .items
            .iter()
            .filter(|i| i.status == ItemStatus::Downloading)
            .count()
            == 2
    })
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let running = m
        .snapshot()
        .items
        .iter()
        .filter(|i| i.status == ItemStatus::Downloading)
        .count();
    assert_eq!(running, 2);

    m.apply_settings(&dz_core::settings::Downloads {
        concurrent: 4,
        ..Default::default()
    });
    until("four running", || {
        m.snapshot()
            .items
            .iter()
            .filter(|i| i.status == ItemStatus::Downloading)
            .count()
            >= 3
    })
    .await;
    settle(&m).await;
    assert_eq!(m.library().tracks().unwrap().len(), 5);
}
