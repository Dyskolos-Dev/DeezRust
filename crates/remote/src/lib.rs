//! dz-remote: DeezRust controlled from a phone, over the local network.
//!
//! [`Server`] serves a small web app (embedded in the program) and talks to it. The phone gets in
//! by scanning the QR code of a [`Pairing`], shown by the app; it is then remembered until it is
//! removed. The phone only ever gets what is needed to show and drive the playback: nothing of the
//! Deezer session (ARL, track tokens, stream URLs, account) goes over the network.
//!
//! What the phones ask arrives as [`Request`]s on one channel, for the app to carry out; the app
//! gives its [`State`] with [`Server::publish`] whenever something changed.

mod api;
mod server;

pub use api::*;
pub use server::Server;
