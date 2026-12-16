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
