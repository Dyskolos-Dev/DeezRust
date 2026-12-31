//! The party: the guests of dz-remote add tracks to the queue, and do nothing else.
//!
//! The player adds at the end, or right after the track playing: a track of a guest is added at
//! the end, then moved where [`Turns`] wants it. One thing is asked of the player at a time, and
//! what comes next waits until the queue is told again: an index is only good for the queue it
//! was found in. The phones are told once everything is in its place.
use super::*;
use dz_remote::{Added, Asked, GuestRequest, Party, Turns};

/// The dialog of the phones shows one code at a time: the two must not be mistaken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum View {
    /// The code that gives a phone of the user full control.
    #[default]
    Pair,
    /// The code of the guests, and who is there; without a party, what it is.
    Party,
    /// The code of the guests in the whole window, to be scanned from afar.
    Large,
}

/// The code of the guests, as the dialog shows it.
pub struct Poster {
    pub addresses: Vec<Address>,
    /// The one the code leads to.
    pub address: Option<Address>,
    /// It is the user's choice.
    picked: bool,
    /// None without a network.
    pub url: Option<String>,
    pub code: Option<qr_code::Data>,
    number: u64,
    looked: Instant,
}

/// A track of a guest, on its way to its place.
struct Placing {
    guest: String,
    track: Id,
    reply: oneshot::Sender<Added>,
}

/// The owner turned the whole queue over: the guests' tracks come first again.
enum Upheaval {
    /// It was shuffled.
    Shuffled(Vec<Asked>),
    /// Something else was started: their tracks are not in the queue any more.
    Replaced(Vec<(Asked, Track)>),
}

/// The party as the app holds it.
#[derive(Default)]
pub struct Hosting {
    /// None while there is none.
    pub party: Option<Party>,
    pub view: View,
    pub poster: Option<Poster>,
    /// The end of the party is to be confirmed.
    pub ending: bool,
    turns: Turns,
    /// What the guests found, and may add. Theirs only: a guest must not learn, by trying, what
    /// the library of the user holds.
    found: HashMap<Id, Track>,
    placing: Option<Placing>,
    upheaval: Option<Upheaval>,
    /// The player was asked, by us, for a change that it did not tell yet.
    moving: bool,
    /// The command on its way to the player is ours.
    ours: bool,
    /// The same one as long as nothing changed.
    asked: Arc<Vec<(usize, String)>>,
}

impl Hosting {
    /// Something is not in its place yet. It does not last: see [`RemoteMsg::GiveUp`].
    pub(super) fn busy(&self) -> bool {
        self.moving || self.turns.expecting()
    }

    /// Who added which entry of the queue.
    pub(super) fn asked(&mut self) -> Arc<Vec<(usize, String)>> {
        let asked = match self.party {
            Some(_) => self.turns.asked(),
            None => Vec::new(),
        };
        if *self.asked != asked {
            self.asked = Arc::new(asked);
        }
        self.asked.clone()
    }

    /// The party is over, or another one starts. The tracks that were added stay in the queue.
    fn reset(&mut self) {
        let (view, poster) = (self.view, self.poster.take());
        *self = Self {
            view: if view == View::Large {
                View::Party
            } else {
                view
            },
            poster,
            ..Self::default()
        };
    }

    /// The player is asked for `command`, and not by us.
    pub(super) fn player_asked(&mut self, command: &PlayerCommand, playback: &Playback) {
        if self.party.is_none() || self.ours {
            return;
        }
        match command {
            PlayerCommand::MoveInQueue { from, .. } => self.turns.moved(*from),
            PlayerCommand::SetShuffle(_) if self.upheaval.is_none() => {
                self.upheaval = Some(Upheaval::Shuffled(self.turns.list()));
            }
            PlayerCommand::Play { .. } => {
                let mut asked = match self.upheaval.take() {
                    Some(Upheaval::Shuffled(asked)) => asked,
                    // Neither of the two was told yet.
                    replaced @ Some(Upheaval::Replaced(_)) => {
                        self.upheaval = replaced;
                        return;
                    }
                    None => self.turns.list(),
                };
                if let Some(Placing { guest, track, .. }) = &self.placing {
                    if !asked.iter().any(|a| a.track == *track) {
                        asked.push(Asked {
                            guest: guest.clone(),
                            track: *track,
                        });
                    }
                }
                let track = |id| {
                    let queued = playback.queue.iter().find(|t| t.id == id);
                    queued.or_else(|| self.found.get(&id)).cloned()
                };
                let tracks = asked.into_iter();
                let tracks = tracks.filter_map(|a| Some((track(a.track)?, a)).map(|(t, a)| (a, t)));
                self.upheaval = Some(Upheaval::Replaced(tracks.collect()));
            }
            _ => {}
        }
    }

    /// The player tells its queue; `all` when nothing else is asked of it. False when it is not
    /// about what we asked: that is still to come.
    pub(super) fn queue_told(&mut self, playback: &Playback, all: bool) -> bool {
        if self.party.is_none() {
            return true;
        }
        if all && matches!(self.upheaval, Some(Upheaval::Replaced(_))) {
            self.turns = Turns::default();
        }
        let changed = self.tell(playback);
        if self.moving && !changed {
            return false;
        }
        self.moving = false;
        true
    }

    fn tell(&mut self, playback: &Playback) -> bool {
        let queue = playback.queue.iter().map(|t| t.id).collect();
        self.turns.told(queue, playback.index)
    }

    /// The guests' tracks are to be put back once the player told everything.
    pub(super) fn upset(&self) -> bool {
        self.upheaval.is_some()
    }

    /// The player does not answer: things stay as they are. Returns who to tell, and what.
    pub(super) fn give_up(&mut self) -> Option<Answered> {
        self.moving = false;
        self.turns.give_up();
        // It may have told the other list, and not all the rest: what is gone still comes back.
        self.upheaval = match self.upheaval.take() {
            Some(Upheaval::Replaced(mut list)) => {
                list.retain(|(a, _)| self.turns.index(&a.guest, a.track).is_none());
                Some(Upheaval::Replaced(list))
            }
            _ => None,
        };
        self.placed()
    }

    fn placed(&mut self) -> Option<Answered> {
        let Placing {
            guest,
            track,
            reply,
        } = self.placing.take()?;
        let there = self.turns.index(&guest, track).is_some();
        let added = if there { Added::Yes } else { Added::Failed };
        Some(Answered::Added(reply, added))
    }

    pub fn guest_name(&self, id: &str) -> Option<&str> {
        let guests = &self.party.as_ref()?.guests;
        guests.iter().find(|g| g.id == id).map(|g| g.name.as_str())
    }
}

impl Remote {
    /// The code of the guests is there exactly while the dialog shows it.
    pub(super) fn sync_poster(&mut self, shown: bool) {
        let number = self.hosting.party.as_ref().map(|p| p.number);
        let Some(number) = number.filter(|_| shown) else {
            self.hosting.poster = None;
            return;
        };
        let poster = &self.hosting.poster;
        if !poster.as_ref().is_some_and(|p| p.number == number) {
            self.draw_poster(None, false, number, Instant::now());
        }
    }

    fn draw_poster(
        &mut self,
        address: Option<Address>,
        picked: bool,
        number: u64,
        looked: Instant,
    ) {
        let Some(link) = &self.link else {
            return;
        };
        let addresses = link.addresses();
        let address = address.or_else(|| addresses.first().cloned());
        let url = address.as_ref().and_then(|a| link.party_url(a));
        self.hosting.poster = Some(Poster {
            addresses,
            address,
            picked,
            code: url.as_ref().and_then(|url| qr_code::Data::new(url).ok()),
            url,
            number,
            looked,
        });
    }

    pub(super) fn pick_party_address(&mut self, address: Address) {
        if let Some(number) = self.hosting.poster.as_ref().map(|p| p.number) {
            self.draw_poster(Some(address), true, number, Instant::now());
        }
    }

    /// The network may be another one now.
    pub(super) fn tick_poster(&mut self, now: Instant) {
        let (Some(link), Some(poster)) = (&self.link, &mut self.hosting.poster) else {
            return;
        };
        if now.saturating_duration_since(poster.looked) < LOOK_AGAIN {
            return;
        }
        poster.looked = now;
        let addresses = link.addresses();
        if addresses == poster.addresses {
            return;
        }
        let kept = poster.address.take();
        let kept = kept.filter(|a| poster.picked && addresses.contains(a));
        let (picked, number) = (kept.is_some(), poster.number);
        self.draw_poster(kept, picked, number, now);
    }
}

impl App {
    pub(super) fn show_party(&mut self, view: View) -> Task<Message> {
        self.remote.hosting.view = view;
        self.remote.hosting.ending = false;
        self.dialog = Some(Dialog::Phone);
        Task::none()
    }

    pub(super) fn start_party(&mut self) -> Task<Message> {
        let signed_in = matches!(self.session, Session::LoggedIn(_));
        let started = self.remote.link.as_ref().map(|link| {
            // Without an account there is nothing to search.
            signed_in && link.start_party()
        });
        if started == Some(false) {
            self.toast(ToastKind::Error, self.i18n.t("party.start_failed"));
        }
        self.show_party(View::Party)
    }

    pub(super) fn end_party(&mut self) -> Task<Message> {
        self.remote.hosting.ending = false;
        if let Some(link) = &self.remote.link {
            link.end_party();
        }
        // The server says so too: a click on the way must not find a party that is over.
        self.on_party(None)
    }

    /// The party started, changed or ended.
    pub(super) fn on_party(&mut self, party: Option<Party>) -> Task<Message> {
        let Remote {
            hosting, orders, ..
        } = &mut self.remote;
        let number = |party: &Option<Party>| party.as_ref().map(|p| p.number);
        if number(&party) != number(&hosting.party) {
            hosting.reset();
            // Dropped: the guests who wait are told that it failed.
            orders.waiting.retain(|order| match order {
                Order::Phone(..) => true,
                Order::Guest(_) | Order::Clear(_) => false,
            });
        }
        let Some(now) = &party else {
            return self.run_waiting();
        };
        if hosting.party.is_none() {
            hosting.tell(&self.playback);
        }
        // Sent away: what they have waiting goes too.
        let placing = hosting.placing.iter().map(|p| p.guest.clone());
        let asked = hosting.turns.list().into_iter().map(|a| a.guest);
        let gone: HashSet<String> = asked
            .chain(placing)
            .filter(|id| !now.guests.iter().any(|g| g.id == *id))
            .collect();
        orders.waiting.extend(gone.into_iter().map(Order::Clear));
        hosting.party = party;
        self.run_waiting()
    }

    pub(super) fn on_guest(&mut self, request: GuestRequest) -> Task<Message> {
        let party = self.remote.hosting.party.as_ref().map(|p| p.number);
        // Dropped, the request has failed.
        let Some(party) = party.filter(|_| matches!(self.session, Session::LoggedIn(_))) else {
            return Task::none();
        };
        let GuestRequest::Search { text, reply } = request else {
            self.remote.orders.waiting.push_back(Order::Guest(request));
            let run = self.run_waiting();
            return Task::batch([run, self.remote.orders.give_up_if_waiting()]);
        };
        let text: String = text.trim().chars().take(LONGEST_SEARCH).collect();
        if text.is_empty() {
            return Task::none();
        }
        let reply = Slot::new(reply);
        Task::perform(self.backend.search(text), move |r| {
            Message::Remote(RemoteMsg::GuestFound(party, reply.clone(), Box::new(r)))
        })
    }

    /// The tracks that a guest may add. Why a search failed is not for them.
    pub(super) fn guest_found(
        &mut self,
        party: u64,
        reply: &GuestReply,
        found: BackendResult<SearchResults>,
    ) {
        let hosting = &mut self.remote.hosting;
        if hosting.party.as_ref().map(|p| p.number) != Some(party) {
            return;
        }
        let (Ok(found), Some(reply)) = (found, reply.take()) else {
            return;
        };
        let mut seen = HashSet::new();
        let mut tracks = found.tracks;
        tracks.retain(|t| t.readable && !is_episode(t) && seen.insert(t.id));
        if hosting.found.len() + tracks.len() > GIVEN {
            hosting.found.clear();
        }
        // The guest may have left.
        let _ = reply.send(Some(bare_all(&tracks)));
        hosting.found.extend(tracks.into_iter().map(|t| (t.id, t)));
    }

    /// Asks the player for a change of ours, and has what follows wait for it.
    fn arrange(&mut self, command: PlayerCommand) -> Task<Message> {
        self.remote.hosting.ours = true;
        // From now on: `update` tells the phones.
        self.remote.hosting.moving = true;
        let task = self.update(Message::Player(command));
        self.remote.hosting.ours = false;
        Task::batch([task, self.remote.orders.give_up_later()])
    }

    /// The next thing to ask the player so that every track of the guests is where it goes; None
    /// once they all are.
    pub(super) fn settle_guests(&mut self) -> Option<Task<Message>> {
        let Remote {
            hosting, orders, ..
        } = &mut self.remote;
        hosting.party.as_ref()?;
        if hosting.turns.expecting() {
            // The player told about something else first.
            orders.asked = 1;
            return Some(orders.give_up_later());
        }
        match hosting.upheaval.take() {
            Some(Upheaval::Replaced(list)) if !list.is_empty() => {
                let (asked, tracks): (Vec<_>, Vec<_>) = list.into_iter().unzip();
                hosting.turns.expect(asked);
                return Some(self.arrange(PlayerCommand::PlayNext(tracks)));
            }
            Some(Upheaval::Shuffled(before)) => {
                if let Some(&(from, to)) = hosting.turns.gather(&before).first() {
                    hosting.upheaval = Some(Upheaval::Shuffled(before));
                    return Some(self.arrange(PlayerCommand::MoveInQueue { from, to }));
                }
            }
            Some(Upheaval::Replaced(_)) | None => {}
        }
        if let Some(Placing { guest, track, .. }) = &hosting.placing {
            if let Some((from, to)) = hosting.turns.settle(guest, *track) {
                return Some(self.arrange(PlayerCommand::MoveInQueue { from, to }));
            }
        }
        hosting.turns.arrived();
        let placed = hosting.placed();
        orders.ready.extend(placed);
        None
    }

    /// What a guest asked for; nothing else is under way.
    pub(super) fn serve_guest(&mut self, request: GuestRequest) -> Task<Message> {
        let Remote {
            hosting, orders, ..
        } = &mut self.remote;
        match request {
            GuestRequest::Add {
                guest,
                track,
                reply,
            } => {
                let found = hosting.found.get(&track).cloned();
                let refused = match (hosting.guest_name(&guest), found) {
                    (Some(_), Some(found)) => match hosting.turns.check(&guest, track) {
                        Ok(()) => Err(found),
                        Err(why) => Ok(Added::Refused(why)),
                    },
                    // Sent away meanwhile, or not from a search of theirs.
                    _ => Ok(Added::Failed),
                };
                match refused {
                    Ok(why) => {
                        orders.ready.push(Answered::Added(reply, why));
                        Task::none()
                    }
                    Err(found) => {
                        hosting.turns.expect([Asked {
                            guest: guest.clone(),
                            track,
                        }]);
                        hosting.placing = Some(Placing {
                            guest,
                            track,
                            reply,
                        });
                        self.arrange(PlayerCommand::Enqueue(vec![found]))
                    }
                }
            }
            GuestRequest::TakeBack {
                guest,
                track,
                reply,
            } => {
                let Some(index) = hosting.turns.take_back(&guest, track) else {
                    orders.ready.push(Answered::Done(reply, false));
                    return Task::none();
                };
                orders.done.push(Answered::Done(reply, true));
                self.arrange(PlayerCommand::RemoveFromQueue(index))
            }
            GuestRequest::Search { .. } => Task::none(),
        }
    }

    /// Takes out what a guest who was sent away had waiting.
    pub(super) fn clear_guest(&mut self, guest: String) -> Task<Message> {
        let Some(&index) = self.remote.hosting.turns.all_of(&guest).first() else {
            return Task::none();
        };
        // One at a time.
        let orders = &mut self.remote.orders;
        orders.waiting.push_front(Order::Clear(guest));
        self.arrange(PlayerCommand::RemoveFromQueue(index))
    }
}
