//! dz-remote: DeezRust controlled from a phone, over the local network.
//!
//! [`Server`] serves a small web app (embedded in the program) and talks to it. The phone gets in
//! by scanning the QR code of a [`Pairing`], shown by the app; it is then remembered until it is
//! removed. The phone only ever gets what is needed to show and drive the playback: nothing of the
//! Deezer session (ARL, track tokens, stream URLs, account) goes over the network.
//!
//! What the phones ask arrives as [`Request`]s on one channel, for the app to carry out; the app
//! gives its [`State`] with [`Server::publish`] whenever something changed.
//!
//! # What it protects, and what it cannot
//!
//! - Only a paired phone gets an answer other than the static page. The code of the QR works once
//!   and for two minutes; the phone's secret is kept as a hash.
//! - Only private addresses are listened to, and requests made by other web sites are refused
//!   (`Host` and `Origin` are checked, which stops DNS rebinding). Everything has a limit: sizes,
//!   connections, rates, idle time.
//! - It is plain HTTP: phones reject the certificate that a computer at home could make itself.
//!   Neither the code nor the secret is ever sent as it is, so that listening to the Wi-Fi does
//!   not give access to the remote. It does show what is played and what is searched for.
//! - Against someone who can *alter* the traffic of the network (a hostile router, ARP spoofing),
//!   plain HTTP cannot do anything: they could serve a page of their own and take the secret. That
//!   secret opens the remote and nothing else: what [`Command`] and [`Query`] hold is all that can
//!   be done with it. Hence the advice not to turn the remote on in a public place.

mod api;
mod assets;
mod crypto;
mod devices;
mod http;
mod limits;
mod net;
mod server;
mod session;
mod shared;
mod wire;

pub use api::*;
#[doc(hidden)]
pub use assets::draw_pictures;
pub use server::Server;
