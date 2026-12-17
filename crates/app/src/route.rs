//! Pages of the main area, and the back/forward history between them.
use dz_core::Id;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    Home,
    Explore,
    Search,
    Favourites,
    Playlists,
    Albums,
    Artists,
    Podcasts,
    History,
    Downloaded,
    Downloads,
    Settings,
    /// « Mes stats ».
    Stats,
    Album(Id),
    Artist(Id),
    Playlist(Id),
    Podcast(Id),
    /// A page of sections of Deezer (a genre, a mood…).
    Channel {
        target: String,
        title: String,
    },
}

impl Route {
    /// The route as a short text, to remember it between runs (`album/302127`); read back by
    /// [`Route::from_path`].
    pub fn path(&self) -> String {
        let simple = match self {
            Route::Home => "home",
            Route::Explore => "explore",
            Route::Search => "search",
            Route::Favourites => "favourites",
            Route::Playlists => "playlists",
            Route::Albums => "albums",
            Route::Artists => "artists",
            Route::Podcasts => "podcasts",
            Route::History => "history",
            Route::Downloaded => "downloaded",
            Route::Downloads => "downloads",
            Route::Settings => "settings",
            Route::Stats => "stats",
            Route::Album(id) => return format!("album/{id}"),
            Route::Artist(id) => return format!("artist/{id}"),
            Route::Playlist(id) => return format!("playlist/{id}"),
            Route::Podcast(id) => return format!("podcast/{id}"),
            // Deezer's page paths have no '#'.
            Route::Channel { target, title } => return format!("channel/{target}#{title}"),
        };
        simple.to_owned()
    }

    /// The route of a [`Route::path`]; `None` for anything else.
    pub fn from_path(path: &str) -> Option<Route> {
        let simple = match path {
            "home" => Some(Route::Home),
            "explore" => Some(Route::Explore),
            "search" => Some(Route::Search),
            "favourites" => Some(Route::Favourites),
            "playlists" => Some(Route::Playlists),
            "albums" => Some(Route::Albums),
            "artists" => Some(Route::Artists),
            "podcasts" => Some(Route::Podcasts),
            "history" => Some(Route::History),
            "downloaded" => Some(Route::Downloaded),
            "downloads" => Some(Route::Downloads),
            "settings" => Some(Route::Settings),
            "stats" => Some(Route::Stats),
            _ => None,
        };
        if simple.is_some() {
            return simple;
        }
        let (kind, rest) = path.split_once('/')?;
        if kind == "channel" {
            let (target, title) = rest.split_once('#')?;
            return (!target.is_empty()).then(|| Route::Channel {
                target: target.to_owned(),
                title: title.to_owned(),
            });
        }
        let id: Id = rest.parse().ok()?;
        match kind {
            "album" => Some(Route::Album(id)),
            "artist" => Some(Route::Artist(id)),
            "playlist" => Some(Route::Playlist(id)),
            "podcast" => Some(Route::Podcast(id)),
            _ => None,
        }
    }
}

/// Browser-like history: `back` holds where we came from, `forward` where we went back from.
#[derive(Debug, Clone)]
pub struct History {
    back: Vec<Route>,
    current: Route,
    forward: Vec<Route>,
}

impl Default for History {
    fn default() -> Self {
        Self {
            back: Vec::new(),
            current: Route::Home,
            forward: Vec::new(),
        }
    }
}

impl History {
    const LIMIT: usize = 100;

    pub fn starting_at(route: Route) -> Self {
        Self {
            current: route,
            ..Self::default()
        }
    }

    pub fn current(&self) -> &Route {
        &self.current
    }

    /// Go to `route`; returns false when it is already the current page.
    pub fn push(&mut self, route: Route) -> bool {
        if route == self.current {
            return false;
        }
        let previous = std::mem::replace(&mut self.current, route);
        self.back.push(previous);
        if self.back.len() > Self::LIMIT {
            self.back.remove(0);
        }
        self.forward.clear();
        true
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    pub fn back(&mut self) -> bool {
        match self.back.pop() {
            Some(route) => {
                let current = std::mem::replace(&mut self.current, route);
                self.forward.push(current);
                true
            }
            None => false,
        }
    }

    pub fn forward(&mut self) -> bool {
        match self.forward.pop() {
            Some(route) => {
                let current = std::mem::replace(&mut self.current, route);
                self.back.push(current);
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_survive_as_paths() {
        let routes = [
            Route::Home,
            Route::Explore,
            Route::Search,
            Route::Favourites,
            Route::Playlists,
            Route::Albums,
            Route::Artists,
            Route::Podcasts,
            Route::History,
            Route::Downloaded,
            Route::Downloads,
            Route::Settings,
            Route::Stats,
            Route::Album(302_127),
            Route::Artist(27),
            Route::Playlist(1_313_621_735),
            Route::Podcast(4_000),
            Route::Channel {
                target: "channels/jazz".into(),
                title: "Jazz # Blues".into(),
            },
        ];
        for route in routes {
            assert_eq!(
                Route::from_path(&route.path()),
                Some(route.clone()),
                "{route:?}"
            );
        }
        assert_eq!(Route::Album(5).path(), "album/5");
        for junk in [
            "",
            "nowhere",
            "album/",
            "album/x",
            "track/5",
            "channel/#Jazz",
            "album/-1",
        ] {
            assert_eq!(Route::from_path(junk), None, "{junk}");
        }
    }

    #[test]
    fn back_and_forward() {
        let mut h = History::default();
        assert!(!h.can_go_back());
        assert!(h.push(Route::Album(1)));
        assert!(h.push(Route::Artist(2)));
        assert!(!h.push(Route::Artist(2)));
        assert!(h.back());
        assert_eq!(h.current(), &Route::Album(1));
        assert!(h.can_go_forward());
        assert!(h.forward());
        assert_eq!(h.current(), &Route::Artist(2));
        h.back();
        h.push(Route::Search);
        assert!(!h.can_go_forward());
        h.back();
        h.back();
        assert_eq!(h.current(), &Route::Home);
        assert!(!h.back());
    }
}
