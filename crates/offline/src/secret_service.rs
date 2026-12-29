//! The keys of the [`Vault`](crate::Vault) in the Secret Service of the session (GNOME Keyring,
//! KWallet…), over D-Bus. Secrets travel encrypted on the bus.
use std::collections::HashMap;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::Duration;

use secret_service::blocking::{Collection, Item, SecretService as Service};
use secret_service::{EncryptionType, Error};

use crate::vault::{Key, KeyId, Keyring, Refusal};

/// A keyring that says nothing for this long, without a prompt, is taken for absent.
const ANSWER: Duration = Duration::from_secs(10);
/// How long a prompt may stay open.
const PROMPT: Duration = Duration::from_secs(5 * 60);

/// What our items are found by.
const APPLICATION: (&str, &str) = ("application", "dev.dyskolos.DeezRust");
const KEY_ID: &str = "key";
/// How the user sees them in Seahorse or KWalletManager.
const LABEL: &str = "DeezRust";
const CONTENT_TYPE: &str = "application/octet-stream";

pub(crate) struct SecretService;

/// Sent just before the user is asked for something: the wait is theirs from there.
struct Prompting;

impl Keyring for SecretService {
    fn get(&self, id: &KeyId, ask: bool) -> Result<Option<Key>, Refusal> {
        let id = hex(id);
        run(ask, move |session| {
            let found = session.find(HashMap::from([APPLICATION, (KEY_ID, id.as_str())]))?;
            Ok(found.map(|(_, key)| key))
        })
    }

    fn any(&self, ask: bool) -> Result<Option<(KeyId, Key)>, Refusal> {
        run(ask, |session| session.find(HashMap::from([APPLICATION])))
    }

    fn add(&self, id: &KeyId, key: &Key, ask: bool) -> Result<(), Refusal> {
        let (id, key) = (hex(id), *key);
        run(ask, move |session| {
            let collection = match session.collection()? {
                Some(collection) => collection,
                // The first keyring of this user: they choose its password.
                None => {
                    session.prompting()?;
                    session.service.create_collection("Default", "default")?
                }
            };
            session.unlock(&collection)?;
            let attributes = HashMap::from([APPLICATION, (KEY_ID, id.as_str())]);
            collection.create_item(LABEL, attributes, &key, false, CONTENT_TYPE)?;
            Ok(())
        })
    }
}

/// One conversation with the service.
struct Session {
    service: Service<'static>,
    ask: bool,
    prompting: Sender<Prompting>,
}

impl Session {
    fn prompting(&self) -> Result<(), Error> {
        if !self.ask {
            return Err(Error::Locked);
        }
        // Nobody waits for the answer any more.
        self.prompting.send(Prompting).map_err(|_| Error::Prompt)
    }

    /// Where new items go; not the "session" collection, which is gone at logout.
    fn collection(&self) -> Result<Option<Collection<'_>>, Error> {
        for alias in ["default", "login"] {
            match self.service.get_collection_by_alias(alias) {
                Err(Error::NoResult) => {}
                found => return found.map(Some),
            }
        }
        Ok(None)
    }

    fn unlock(&self, collection: &Collection<'_>) -> Result<(), Error> {
        if collection.is_locked()? {
            self.prompting()?;
            collection.unlock()?;
        }
        Ok(())
    }

    /// The first usable key with these `attributes`.
    fn find(&self, attributes: HashMap<&str, &str>) -> Result<Option<(KeyId, Key)>, Error> {
        let found = self.service.search_items(attributes.clone())?;
        if let Some(key) = first_key(&found.unlocked)? {
            return Ok(Some(key));
        }
        if !found.locked.is_empty() {
            self.prompting()?;
            self.service
                .unlock_all(&found.locked.iter().collect::<Vec<_>>())?;
        } else {
            // Some keyrings do not say what they hold while they are locked.
            match self.collection()? {
                Some(collection) if collection.is_locked()? => self.unlock(&collection)?,
                _ => return Ok(None),
            }
        }
        first_key(&self.service.search_items(attributes)?.unlocked)
    }
}

fn first_key(items: &[Item<'_>]) -> Result<Option<(KeyId, Key)>, Error> {
    for item in items {
        let id = item.get_attributes()?.get(KEY_ID).and_then(|id| unhex(id));
        let key = Key::try_from(item.get_secret()?).ok();
        if let (Some(id), Some(key)) = (id, key) {
            return Ok(Some((id, key)));
        }
    }
    Ok(None)
}

/// Runs `f` on a thread of its own: D-Bus has no time limit, and a service that hangs must not
/// hang DeezRust.
fn run<T: Send + 'static>(
    ask: bool,
    f: impl FnOnce(&Session) -> Result<T, Error> + Send + 'static,
) -> Result<T, Refusal> {
    let (prompting, prompts) = channel();
    let (done, result) = channel();
    let work = move || {
        let service = Service::connect(EncryptionType::Dh)?;
        f(&Session {
            service,
            ask,
            prompting,
        })
    };
    std::thread::Builder::new()
        .name("deezrust-keyring".into())
        .spawn(move || {
            // Without a listener, it came too late.
            let _ = done.send(work().map_err(refusal));
        })
        .map_err(|e| Refusal::Failed(e.to_string()))?;
    let late = || Refusal::Failed("it does not answer".into());
    // Ends at the first prompt, or with the work.
    match prompts.recv_timeout(ANSWER) {
        Ok(Prompting) => match result.recv_timeout(PROMPT) {
            Err(RecvTimeoutError::Timeout) => Err(Refusal::Locked),
            answer => answer.unwrap_or_else(|_| Err(late())),
        },
        Err(RecvTimeoutError::Disconnected) => {
            let answer = result.recv_timeout(ANSWER);
            answer.unwrap_or_else(|_| Err(late()))
        }
        Err(RecvTimeoutError::Timeout) => Err(late()),
    }
}

fn refusal(e: Error) -> Refusal {
    let absent = |e: &zbus::Error| match e {
        zbus::Error::MethodError(name, _, _) => {
            let name = name.as_str();
            name.ends_with(".ServiceUnknown")
                || name.ends_with(".NameHasNoOwner")
                || name.contains(".DBus.Error.Spawn.")
        }
        // No session bus.
        zbus::Error::Address(_) | zbus::Error::InputOutput(_) | zbus::Error::Connection(..) => true,
        _ => false,
    };
    match e {
        Error::Unavailable => Refusal::Absent,
        Error::Locked | Error::Prompt => Refusal::Locked,
        Error::Zbus(e) if absent(&e) => Refusal::Absent,
        e => Refusal::Failed(e.to_string()),
    }
}

fn hex(id: &KeyId) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<KeyId> {
    let digits = s.as_bytes();
    let mut id = KeyId::default();
    if digits.len() != 2 * id.len() {
        return None;
    }
    for (byte, pair) in id.iter_mut().zip(digits.chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_survive_the_keyring() {
        let id: KeyId = std::array::from_fn(|i| (i * 17) as u8);
        assert_eq!(unhex(&hex(&id)), Some(id));
        assert_eq!(unhex("zz"), None);
        assert_eq!(unhex(&"é".repeat(16)), None);
    }

    /// Against the real keyring of a throwaway session. As the test uses the user's keyring, it
    /// only runs on demand:
    /// `dbus-run-session -- sh -c 'printf pw | gnome-keyring-daemon --unlock --components=secrets;
    /// cargo test -p dz-offline -- --ignored real_keyring'`
    #[test]
    #[ignore = "needs a session with an unlocked keyring"]
    fn real_keyring() {
        let (id, key) = ([7; 16], [9; 32]);
        assert_eq!(SecretService.get(&id, false), Ok(None));
        SecretService.add(&id, &key, false).unwrap();
        assert_eq!(SecretService.get(&id, false), Ok(Some(key)));
        assert_eq!(SecretService.any(false), Ok(Some((id, key))));

        let service = Service::connect(EncryptionType::Dh).unwrap();
        service.get_default_collection().unwrap().lock().unwrap();
        assert_eq!(SecretService.get(&id, false), Err(Refusal::Locked));
        assert_eq!(SecretService.any(false), Err(Refusal::Locked));
        assert_eq!(
            SecretService.add(&[8; 16], &key, false),
            Err(Refusal::Locked)
        );
    }

    /// `env -u DBUS_SESSION_BUS_ADDRESS cargo test -p dz-offline -- --ignored no_keyring`, or in a
    /// session without any.
    #[test]
    #[ignore = "needs a session without a keyring"]
    fn no_keyring() {
        assert_eq!(SecretService.any(true), Err(Refusal::Absent));
    }
}
