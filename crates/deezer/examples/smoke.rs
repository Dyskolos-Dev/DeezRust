//! Manual check against the real Deezer: sign in, search, resolve a media URL, read some
//! decrypted bytes.
//!
//! ```sh
//! DEEZER_ARL=... cargo run -p dz-deezer --example smoke
//! ```
//!
//! The ARL is the `arl` cookie of a signed-in deezer.com browser session. It is never printed.

use std::io::Read;

use dz_core::AudioQuality;
use dz_deezer::Session;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arl = std::env::var("DEEZER_ARL")
        .map_err(|_| "set DEEZER_ARL to the arl cookie of deezer.com")?;
    let session = Session::from_arl(arl).await?;
    let user = session.user();
    println!(
        "signed in as {} (id {}), offer {:?}, country {:?}, max quality {:?}",
        user.name, user.id, user.offer_name, user.country, user.max_quality
    );

    let results = session.search("daft punk").await?;
    println!("\ntop 5 tracks for \"daft punk\":");
    for t in results.tracks.iter().take(5) {
        println!(
            "  {:>10}  {} - {} ({}:{:02}) {:?}",
            t.id,
            t.artist_names(),
            t.title,
            t.duration_secs / 60,
            t.duration_secs % 60,
            t.available_qualities
        );
    }

    let Some(track) = results.tracks.first() else {
        return Err("the search returned no tracks".into());
    };
    let media = session.media_url(track, AudioQuality::Flac).await?;
    println!(
        "\nmedia for {}: {:?} (encrypted: {}, file of track {})",
        track.title, media.quality, media.encrypted, media.track_id
    );

    let stream = session.open_track(track, media.quality).await?;
    println!("stream: {:?}, {:?} bytes", stream.format(), stream.len());
    let head = tokio::task::spawn_blocking(move || -> std::io::Result<Vec<u8>> {
        let mut stream = stream;
        let mut head = vec![0u8; 4];
        stream.read_exact(&mut head)?;
        Ok(head)
    })
    .await??;
    let magic = match &head[..] {
        [b'f', b'L', b'a', b'C'] => "FLAC",
        [b'I', b'D', b'3', _] => "MP3 (ID3)",
        [0xFF, b, ..] if b & 0xE0 == 0xE0 => "MP3 (frame sync)",
        _ => "unknown",
    };
    println!("first bytes {head:02x?}: {magic}");
    Ok(())
}
