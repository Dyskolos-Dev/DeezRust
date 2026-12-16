//! ARL session: sign-in, the gateway and public API transports, token refresh.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dz_core::{AudioQuality, Item, Playlist, Section, Track, User};
use reqwest::cookie::Jar;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::error::{Error, Result};
use crate::json::JsonExt;
use crate::map::gw::UserData;
use crate::map::{gw, quality_rank};

pub(crate) const GW_URL: &str = "https://www.deezer.com/ajax/gw-light.php";
pub(crate) const API_URL: &str = "https://api.deezer.com";
const COOKIE_URL: &str = "https://www.deezer.com";
/// A common desktop browser: the gateway is the web player's API.
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
                          (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// What the app persists to restore a session: the ARL and the content language.
///
/// `Debug` never shows the ARL.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionState {
    pub arl: String,
    /// Two-letter language for localized titles ("en", "fr"…).
    #[serde(default = "default_language")]
    pub language: String,
}

fn default_language() -> String {
    "en".to_owned()
}

impl SessionState {
    pub fn new(arl: impl Into<String>) -> Self {
        SessionState {
            arl: arl.into(),
            language: default_language(),
        }
    }
}

impl fmt::Debug for SessionState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionState")
            .field("arl", &"<redacted>")
            .field("language", &self.language)
            .finish()
    }
}

/// A signed-in Deezer session. Cheap to clone; share it across tasks.
///
/// Every call is async and needs a Tokio runtime. When the gateway answers
/// `VALID_TOKEN_REQUIRED`, the api token is renewed and the call retried once.
#[derive(Clone)]
pub struct Session {
    pub(crate) inner: Arc<Inner>,
}

pub(crate) struct Inner {
    pub(crate) http: reqwest::Client,
    state: SessionState,
    auth: RwLock<UserData>,
    refresh: tokio::sync::Mutex<()>,
    pub(crate) jwt: tokio::sync::Mutex<Option<crate::lyrics::Jwt>>,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let user = self.user();
        f.debug_struct("Session")
            .field("user_id", &user.id)
            .field("user", &user.name)
            .field("language", &self.inner.state.language)
            .finish_non_exhaustive()
    }
}

impl Session {
    /// Sign in with an ARL (the `arl` cookie of a signed-in deezer.com browser session).
    ///
    /// Fails with [`Error::InvalidArl`] when Deezer does not accept it.
    pub async fn from_arl(arl: impl Into<String>) -> Result<Session> {
        Session::from_state(SessionState::new(arl)).await
    }

    /// Restore a session the app persisted (see [`Session::state`]).
    pub async fn from_state(state: SessionState) -> Result<Session> {
        let arl = state.arl.trim().to_owned();
        if arl.is_empty() || !arl.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(Error::InvalidArl);
        }
        let jar = Arc::new(Jar::default());
        let url: reqwest::Url = COOKIE_URL.parse().expect("static URL");
        jar.add_cookie_str(
            &format!("arl={arl}; Domain=.deezer.com; Path=/; Secure; HttpOnly"),
            &url,
        );
        let mut headers = reqwest::header::HeaderMap::new();
        if let Ok(lang) = reqwest::header::HeaderValue::from_str(&state.language) {
            headers.insert(reqwest::header::ACCEPT_LANGUAGE, lang);
        }
        let http = reqwest::Client::builder()
            .cookie_provider(jar)
            .user_agent(USER_AGENT)
            .default_headers(headers)
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(REQUEST_TIMEOUT)
            .build()?;
        let state = SessionState { arl, ..state };
        let data = fetch_user_data(&http).await?;
        tracing::info!(user_id = data.user.id, max_quality = ?data.user.max_quality, "signed in to Deezer");
        Ok(Session {
            inner: Arc::new(Inner {
                http,
                state,
                auth: RwLock::new(data),
                refresh: tokio::sync::Mutex::new(()),
                jwt: tokio::sync::Mutex::new(None),
            }),
        })
    }

    /// The ARL this session signed in with, for the app to store.
    pub fn arl(&self) -> &str {
        &self.inner.state.arl
    }

    /// What to persist to restore this session later with [`Session::from_state`].
    pub fn state(&self) -> SessionState {
        self.inner.state.clone()
    }

    pub fn language(&self) -> &str {
        &self.inner.state.language
    }

    /// The signed-in account.
    pub fn user(&self) -> User {
        self.auth().user.clone()
    }

    /// The account's country (two letters), when Deezer gave it.
    pub fn country(&self) -> Option<String> {
        self.auth().user.country.clone()
    }

    /// Qualities the subscription allows, best first.
    pub fn allowed_qualities(&self) -> Vec<AudioQuality> {
        self.auth().allowed.clone()
    }

    /// Fetch the account data again (new api and license tokens, changed subscription).
    pub async fn refresh(&self) -> Result<()> {
        let _guard = self.inner.refresh.lock().await;
        let data = fetch_user_data(&self.inner.http).await?;
        *self.inner.auth.write().unwrap_or_else(|e| e.into_inner()) = data;
        Ok(())
    }

    fn auth(&self) -> std::sync::RwLockReadGuard<'_, UserData> {
        self.inner.auth.read().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn license_token(&self) -> Option<String> {
        self.auth().license_token.clone()
    }

    fn api_token(&self) -> String {
        self.auth().api_token.clone()
    }

    pub(crate) fn http(&self) -> &reqwest::Client {
        &self.inner.http
    }

    /// Renew the api token, unless another task already did since `failed` was used.
    async fn refresh_token(&self, failed: &str) -> Result<()> {
        let _guard = self.inner.refresh.lock().await;
        if self.api_token() != failed {
            return Ok(());
        }
        tracing::debug!("renewing the Deezer api token");
        let data = fetch_user_data(&self.inner.http).await?;
        *self.inner.auth.write().unwrap_or_else(|e| e.into_inner()) = data;
        Ok(())
    }

    /// Call a gateway method; returns its `results`.
    pub(crate) async fn gw(&self, method: &str, params: Value) -> Result<Value> {
        self.gw_with_input(method, params, None).await
    }

    /// Call a gateway method with a `gateway_input` query parameter (`page.get`).
    pub(crate) async fn gw_with_input(
        &self,
        method: &str,
        params: Value,
        gateway_input: Option<&str>,
    ) -> Result<Value> {
        let mut renewed = false;
        let mut attempt = 0;
        loop {
            let token = self.api_token();
            match gw_request(&self.inner.http, method, &params, gateway_input, &token).await {
                Ok(results) => return Ok(results),
                Err(e) if is_token_error(&e) => {
                    if renewed {
                        return Err(Error::SessionExpired);
                    }
                    renewed = true;
                    self.refresh_token(&token).await?;
                }
                Err(e) if e.is_transient() && attempt < 2 => {
                    attempt += 1;
                    tracing::debug!(method, attempt, error = %e, "retrying gateway call");
                    tokio::time::sleep(Duration::from_millis(500 * attempt)).await;
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// GET on the public API (`path` without the host, e.g. `chart/0`).
    pub(crate) async fn api(&self, path: &str, query: &[(&str, String)]) -> Result<Value> {
        let url = format!("{API_URL}/{}", path.trim_start_matches('/'));
        let mut attempt = 0;
        loop {
            let result = async {
                let resp = self
                    .inner
                    .http
                    .get(&url)
                    .query(query)
                    .timeout(REQUEST_TIMEOUT)
                    .send()
                    .await?;
                let status = resp.status();
                if status.is_server_error() || status.as_u16() == 429 {
                    return Err(Error::Status {
                        status: status.as_u16(),
                        endpoint: "api.deezer.com",
                    });
                }
                let v: Value = resp.json().await?;
                match api_error(&v) {
                    Some(e) => Err(e),
                    None => Ok(v),
                }
            }
            .await;
            match result {
                Err(e) if e.is_transient() && attempt < 3 => {
                    attempt += 1;
                    tracing::debug!(path, attempt, error = %e, "retrying public API call");
                    tokio::time::sleep(Duration::from_millis(700 * attempt)).await;
                }
                other => return other,
            }
        }
    }

    // ---- account-aware post-processing of mapped objects ----

    /// Restrict a track's formats to what the account may stream.
    pub(crate) fn fit_track(&self, t: &mut Track) {
        let max = quality_rank(self.auth().user.max_quality);
        t.available_qualities.retain(|q| quality_rank(*q) <= max);
    }

    pub(crate) fn fit_tracks(&self, tracks: &mut [Track]) {
        for t in tracks {
            self.fit_track(t);
        }
    }

    pub(crate) fn fit_playlist(&self, p: &mut Playlist) {
        if self.auth().user.loved_tracks_playlist == Some(p.id) {
            p.is_loved_tracks = true;
        }
        self.fit_tracks(&mut p.tracks);
    }

    pub(crate) fn fit_item(&self, item: &mut Item) {
        match item {
            Item::Track(t) => self.fit_track(t),
            Item::Album(a) => self.fit_tracks(&mut a.tracks),
            Item::Artist(a) => self.fit_tracks(&mut a.top_tracks),
            Item::Playlist(p) => self.fit_playlist(p),
            Item::Podcast(_) | Item::Episode(_) | Item::Mix(_) => {}
        }
    }

    pub(crate) fn fit_sections(&self, sections: &mut [Section]) {
        for s in sections {
            for item in &mut s.items {
                self.fit_item(item);
            }
        }
    }

    pub(crate) fn user_id(&self) -> u64 {
        self.auth().user.id
    }
}

/// `deezer.getUserData`, with no api token yet (`"null"`).
async fn fetch_user_data(http: &reqwest::Client) -> Result<UserData> {
    let results = gw_request(http, "deezer.getUserData", &json!({}), None, "null").await?;
    gw::user_data(&results).ok_or(Error::InvalidArl)
}

/// A per-request id, as the web player sends (`cid`).
fn cid() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or_default();
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    (nanos
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(n)
        % 1_000_000_000)
        .to_string()
}

async fn gw_request(
    http: &reqwest::Client,
    method: &str,
    params: &Value,
    gateway_input: Option<&str>,
    api_token: &str,
) -> Result<Value> {
    let mut query = vec![
        ("method", method.to_owned()),
        ("input", "3".to_owned()),
        ("api_version", "1.0".to_owned()),
        ("api_token", api_token.to_owned()),
        ("cid", cid()),
    ];
    if let Some(input) = gateway_input {
        query.push(("gateway_input", input.to_owned()));
    }
    let resp = http
        .post(GW_URL)
        .query(&query)
        .json(params)
        .timeout(REQUEST_TIMEOUT)
        .send()
        .await?;
    let status = resp.status();
    if !status.is_success() {
        return Err(Error::Status {
            status: status.as_u16(),
            endpoint: "gw-light",
        });
    }
    let mut v: Value = resp.json().await?;
    if let Some(e) = gw_error(&v) {
        return Err(e);
    }
    Ok(v.get_mut("results").map(Value::take).unwrap_or(Value::Null))
}

/// The error of a gateway answer, if any. `error` is `[]` or `{}` on success.
pub(crate) fn gw_error(v: &Value) -> Option<Error> {
    let (code, message) = match v.get("error")? {
        Value::Object(map) => {
            let (code, msg) = map.iter().next()?;
            let message = msg
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| msg.to_string());
            (code.clone(), message)
        }
        Value::Array(list) if !list.is_empty() => {
            ("ERROR".to_owned(), Value::Array(list.clone()).to_string())
        }
        _ => return None,
    };
    Some(match code.as_str() {
        "NEED_USER_AUTH_REQUIRED" => Error::SessionExpired,
        "DATA_ERROR" => Error::NotFound,
        _ => Error::Gateway { code, message },
    })
}

pub(crate) fn is_token_error(e: &Error) -> bool {
    match e {
        Error::Gateway { code, message } => {
            code == "VALID_TOKEN_REQUIRED"
                || (code == "GATEWAY_ERROR"
                    && message.to_ascii_lowercase().contains("invalid api token"))
        }
        _ => false,
    }
}

/// The error of a public API answer: `{"error": {"type", "message", "code"}}`.
pub(crate) fn api_error(v: &Value) -> Option<Error> {
    let e = v.field("error").filter(|e| e.is_object())?;
    let code = e.i64_of("code").unwrap_or_default();
    if code == 800 {
        return Some(Error::NotFound);
    }
    Some(Error::Api {
        code,
        kind: e.str_of("type").unwrap_or_default(),
        message: e.str_of("message").unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::fixture;

    #[test]
    fn gateway_errors() {
        assert!(gw_error(&json!({"error": [], "results": {}})).is_none());
        assert!(gw_error(&json!({"error": {}, "results": {}})).is_none());
        let e = gw_error(&fixture("gw_error_token.json")).unwrap();
        assert!(is_token_error(&e), "{e:?}");
        let e = gw_error(&json!({"error": {"GATEWAY_ERROR": "invalid api token"}})).unwrap();
        assert!(is_token_error(&e));
        assert!(matches!(
            gw_error(&json!({"error": {"DATA_ERROR": "song"}})),
            Some(Error::NotFound)
        ));
        assert!(matches!(
            gw_error(&json!({"error": {"NEED_USER_AUTH_REQUIRED": "Need user auth"}})),
            Some(Error::SessionExpired)
        ));
        let e = gw_error(&json!({"error": {"REQUEST_ERROR": {"x": 1}}})).unwrap();
        assert!(matches!(e, Error::Gateway { ref code, .. } if code == "REQUEST_ERROR"));
        assert!(!is_token_error(&e));
    }

    #[test]
    fn public_api_errors() {
        assert!(api_error(&json!({"data": []})).is_none());
        assert!(matches!(
            api_error(
                &json!({"error": {"type": "DataException", "message": "no data", "code": 800}})
            ),
            Some(Error::NotFound)
        ));
        let quota = api_error(
            &json!({"error": {"type": "Exception", "message": "Quota limit exceeded", "code": 4}}),
        )
        .unwrap();
        assert!(quota.is_transient());
    }

    #[test]
    fn state_debug_hides_arl() {
        let s = SessionState::new("supersecretarl");
        let dbg = format!("{s:?}");
        assert!(!dbg.contains("supersecretarl"));
        let json = serde_json::to_string(&s).unwrap();
        let back: SessionState = serde_json::from_str(&json).unwrap();
        assert_eq!(back, s);
        let old: SessionState = serde_json::from_str(r#"{"arl":"x"}"#).unwrap();
        assert_eq!(old.language, "en");
    }

    #[test]
    fn cid_is_numeric() {
        let a = cid();
        assert!(a.parse::<u64>().unwrap() < 1_000_000_000);
    }

    #[tokio::test]
    async fn malformed_arl_is_rejected_before_any_request() {
        assert!(matches!(
            Session::from_arl("").await,
            Err(Error::InvalidArl)
        ));
        assert!(matches!(
            Session::from_arl("abc; Domain=evil").await,
            Err(Error::InvalidArl)
        ));
    }
}
