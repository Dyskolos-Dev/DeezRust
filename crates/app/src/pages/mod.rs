//! One module per page or panel. Each `view` reads the [`App`] and returns an element.
pub mod album;
pub mod artist;
pub mod downloads;
pub mod home;
pub mod library;
pub mod login;
pub mod lyrics;
pub mod playlist;
pub mod podcast;
pub mod queue;
pub mod search;
pub mod settings;
pub mod stats;

use crate::app::{App, Ctx, Element, Loadable};
use crate::route::Route;
use crate::ui::theme::{size, space, BLACK};
use crate::ui::widgets::icons::{icon, Icon};
use crate::ui::widgets::skeleton;
use iced::widget::{column, container, text};
use iced::{Alignment, Length, Padding};

/// The page for the current route.
pub fn view<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    match app.history.current() {
        Route::Home => home::home(app, cx),
        Route::Explore => home::explore(app, cx),
        Route::Search => search::view(app, cx),
        Route::Favourites => library::favourites(app, cx),
        Route::Playlists => library::playlists(app, cx),
        Route::Albums => library::albums(app, cx),
        Route::Artists => library::artists(app, cx),
        Route::Podcasts => library::podcasts(app, cx),
        Route::History => library::history(app, cx),
        Route::Channel { target, title } => home::channel(app, cx, target, title),
        Route::Downloaded => library::downloaded(app, cx),
        Route::Downloads => downloads::view(app, cx),
        Route::Settings => settings::view(app, cx),
        Route::Stats => stats::view(app, cx),
        Route::Album(id) => loadable(cx, app.albums.get(id), |a| album::view(app, cx, a)),
        Route::Artist(id) => loadable(cx, app.artists.get(id), |a| artist::view(app, cx, a)),
        Route::Playlist(id) => loadable(cx, app.playlists.get(id), |p| playlist::view(app, cx, p)),
        Route::Podcast(id) => loadable(cx, app.podcasts.get(id), |p| podcast::view(cx, p)),
    }
}

/// Skeleton while loading, an error notice on failure, the page once loaded.
pub fn loadable<'a, T>(
    cx: &Ctx<'a>,
    data: Option<&'a Loadable<T>>,
    page: impl FnOnce(&'a T) -> Element<'a>,
) -> Element<'a> {
    match data {
        Some(Loadable::Loaded(value)) => page(value),
        Some(Loadable::Failed(error)) => {
            notice(cx, Icon::CircleAlert, cx.t("error.title"), error.clone())
        }
        Some(Loadable::Loading) | None => skeleton::page(cx),
    }
}

/// A centred icon with a title and a line of explanation (empty states, errors).
pub fn notice<'a>(cx: &Ctx<'a>, glyph: Icon, title: &'a str, body: String) -> Element<'a> {
    container(
        column![
            icon(glyph, 40.0).color(cx.pal.faint),
            text(title).size(size::H3).font(crate::ui::theme::SEMIBOLD),
            text(body)
                .size(size::BODY)
                .color(cx.pal.muted)
                .align_x(Alignment::Center),
        ]
        .spacing(space::M)
        .align_x(Alignment::Center)
        .max_width(420),
    )
    .center_x(Length::Fill)
    .padding(Padding::from([space::XXXL * 2.0, space::XL]))
    .into()
}

/// The big title of simple pages (library, settings, downloads).
pub fn page_title<'a>(title: &'a str) -> Element<'a> {
    text(title).size(size::H1).font(BLACK).into()
}

/// Indents what sits above or beside cover cards, whose artwork is inset by the card's padding.
pub fn inset<'a>(content: impl Into<Element<'a>>) -> Element<'a> {
    container(content)
        .padding([0.0, crate::ui::theme::layout::CARD_PADDING])
        .into()
}

/// Standard page padding; the top leaves room for the floating top bar.
pub fn padded<'a>(content: impl Into<Element<'a>>) -> Element<'a> {
    container(content)
        .width(Length::Fill)
        .padding(Padding {
            top: space::XXXL + space::L + space::S,
            right: space::XXL,
            bottom: space::XL,
            left: space::XXL,
        })
        .into()
}
