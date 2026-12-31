//! dz-remote: DeezRust controlled from a phone, over the local network.
//!
//! [`Server`] serves a small web app (embedded in the program) and talks to it. The phone gets in
//! by scanning the QR code of a [`Pairing`], shown by the app; it is then remembered until it is
//! removed. The phone only ever gets what is needed to show and drive the playback: nothing of the
//! Deezer session (ARL, track tokens, stream URLs, account) goes over the network.
//!
//! A phone stays paired when the computer gets another address: with [`Server::answer_to_name`],
//! the server also answers to a name of its own (`deezrust-….local`, by multicast DNS), and the web
//! app moves there once it saw that the phone finds it. A phone that does not stays at the address,
//! as if there was no name. The phones are kept in [`Config::devices_file`] and in a copy beside it
//! (`.bak`): a file that cannot be read is never written over, and does not mean that the phones
//! were removed.
//!
//! What the phones ask arrives as [`Request`]s on one channel, for the app to carry out; the app
//! gives its [`State`] with [`Server::publish`] whenever something changed.
//!
//! # What it protects, and what it cannot
//!
//! - Only a paired phone gets an answer other than the static page. The code of the QR works once
//!   and for two minutes; the phone's secret is kept as a hash.
//! - Only private addresses are answered, and requests made by other web sites are refused
//!   (`Host` and `Origin` are checked, which stops DNS rebinding: besides the address itself, only
//!   our own name is accepted, which is random and kept). Everything has a limit: sizes,
//!   connections, rates, idle time. Someone with several addresses on the network can still take
//!   all the connections, and keep the phones out for as long as they go on.
//! - An iPhone gives the icons of its home screen a storage of their own. They come in with a code
//!   of the phone, in the fragment of their address: it works once, for ten minutes, and from the
//!   address of that phone only. An icon without one asks to join, and the person accepts it in the
//!   browser of the phone after comparing a number. The question is only shown at the address it
//!   comes from: nobody else on the network can bother a phone with it.
//! - It is plain HTTP: phones reject the certificate that a computer at home could make itself.
//!   Neither a code nor a secret is ever sent as it is, so that listening to the Wi-Fi does not
//!   give access to the remote. It does show all that the phone shows: what is played, the queue,
//!   the library, the searches, the name of this computer.
//! - Against someone who can *alter* the traffic of the network (a hostile router, ARP spoofing),
//!   plain HTTP cannot do anything. They can give orders in place of a phone that is connected,
//!   or serve a page of their own, which takes the code of a pairing or the secret of the phone:
//!   they then come in as they please, until that phone is removed in DeezRust. The same goes for
//!   who holds this computer's address when the phone opens the web app, there or on another
//!   network, or who answers to its name in its place (multicast DNS believes anyone). The secret
//!   opens the remote and nothing else: what [`Command`] and [`Query`] hold is all that can be done
//!   with it. Hence the advice not to use the remote in a public place.

mod api;
mod assets;
mod crypto;
mod devices;
mod http;
mod joining;
mod limits;
mod name;
mod net;
mod server;
mod session;
mod shared;
mod store;
mod wire;

pub use api::*;
#[doc(hidden)]
pub use assets::draw_pictures;
pub use server::Server;
