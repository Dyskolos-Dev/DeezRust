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
//!
//! # The guests of a party
//!
//! [`Server::start_party`] makes a code that many phones use, for as long as the party goes on.
//! They come in as guests, never as phones:
//!
//! - What a connection may ask is decided when it opens, by the proof it gave, and by nothing
//!   that it says later. A guest's goes through a reader of its own, which knows four messages
//!   (search, add a track, take back one's own, and a ping) and refuses everything else; it
//!   never reaches the code that reads the orders of a phone. The state a guest gets is built
//!   apart, field by field, from what their page shows: nothing of the library, the playlists,
//!   the favourites, the volume, the account, the phones or this computer's name.
//! - What a guest knows cannot pair a phone, join as an icon or come back as a phone: these look
//!   in [`Config::devices_file`], where no guest ever is, and each proof is signed for one purpose.
//! - The party, its code and its guests are only in memory. Ending it, or dropping the
//!   [`Server`], closes their connections and forgets them all; the next one has another code.
//! - Searches are counted for each guest, for each address and for the whole party; so are the
//!   tracks added. There is a limit to the guests, to those at one address, and to their pages.
//! - Whoever is given the code can come in, and pass it on: it is on a screen. Someone sent away
//!   is out until the end of the party, by who they are and by their address: with another
//!   address, they can come back as somebody else. Ending the party is what shuts everyone out.
//! - Listening to the Wi-Fi shows what the guests see and do: the titles, their names, their
//!   searches. It gives neither the code nor the secret of a guest, unless one has the code
//!   already: a guest who listens while another one comes in can take their place, and add or take
//!   back tracks in their name. Who can alter the traffic can do as above, but gets no more from a
//!   guest than what a guest can do. An owner's phone gets the QR code hidden under its own secret.

mod api;
mod assets;
mod crypto;
mod devices;
mod http;
mod joining;
mod limits;
mod name;
mod net;
mod party;
mod server;
mod session;
mod shared;
mod store;
mod turns;
mod wire;

pub use api::*;
#[doc(hidden)]
pub use assets::draw_pictures;
pub use server::Server;
pub use turns::{Asked, Refused, Turns, WAITING};
