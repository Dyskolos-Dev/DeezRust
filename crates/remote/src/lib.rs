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
//! - Only private addresses are answered, and requests made by other web sites are refused
//!   (`Host` and `Origin` are checked, which stops DNS rebinding). Everything has a limit: sizes,
//!   connections, rates, idle time. Someone with several addresses on the network can still take
//!   all the connections, and keep the phones out for as long as they go on.
//! - It is plain HTTP: phones reject the certificate that a computer at home could make itself.
//!   Neither a code nor a secret is ever sent as it is, so that listening to the Wi-Fi does not
//!   give access to the remote. It does show all that the phone shows: what is played, the queue,
//!   the library, the searches, the name of this computer.
//! - Against someone who can *alter* the traffic of the network (a hostile router, ARP spoofing),
//!   plain HTTP cannot do anything. They can give orders in place of a phone that is connected,
//!   or serve a page of their own, which takes the code of a pairing or the secret of the phone:
//!   they then come in as they please, until that phone is removed in DeezRust. The same goes for
//!   who holds this computer's address when the phone opens the web app, there or on another
//!   network. The secret opens the remote and nothing else: what [`Command`] and [`Query`] hold is
//!   all that can be done with it. Hence the advice not to use the remote in a public place.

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
