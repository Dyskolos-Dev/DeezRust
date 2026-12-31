//! Dialogs over the main window: pick a playlist, name one, confirm its removal, read what an
//! update brings, confirm putting the look back as it was, pair a phone (in
//! [`crate::ui::pairing`]), the licences of the fonts.
use crate::app::{App, Ctx, Element, Message, TrackSource};
use crate::backend::BackendResult;
use crate::ui::pairing;
use crate::ui::style;
use crate::ui::theme::{radius, size, space, BOLD, SEMIBOLD};
use crate::ui::widgets::buttons::{danger, icon_button, primary, secondary};
use crate::ui::widgets::cover::art;
use crate::ui::widgets::ellipsize;
use crate::ui::widgets::icons::{icon, Icon};
use dz_core::{Id, Playlist, Track};
use iced::widget::{
    button, column, container, mouse_area, opaque, row, scrollable, space as gap, text, text_input,
    Column,
};
use iced::{Alignment, Length};

pub const NAME_INPUT: &str = "playlist-name";
const WIDTH: f32 = 420.0;
const WIDTH_LICENCES: f32 = 540.0;
const INTER: &str = include_str!("../../assets/fonts/Inter-LICENSE.txt");
const LUCIDE: &str = include_str!("../../assets/fonts/Lucide-LICENSE.txt");

#[derive(Debug, Clone)]
pub enum Dialog {
    /// Which playlist should these tracks go to?
    PickPlaylist(Vec<Track>),
    /// A new playlist holding `tracks`, or a new name for the one with this `id`.
    Name {
        id: Option<Id>,
        title: String,
        tracks: Vec<Track>,
        busy: bool,
    },
    Delete {
        id: Id,
        title: String,
        busy: bool,
    },
    /// The release notes of the update on offer.
    UpdateNotes,
    /// Put every setting of the look back as it was at first?
    ResetLook,
    /// Forget every listening statistic?
    ClearStats,
    /// Pair a phone, or turn the remote on first.
    Phone,
    /// The licences of the fonts in the program, whose notice goes where they go.
    Licences,
}

/// What happens to the user's playlists.
#[derive(Debug, Clone)]
pub enum PlaylistMsg {
    /// Ask where to add these tracks.
    Pick(Vec<Track>),
    PickAll(TrackSource),
    /// Ask for the name of a new playlist holding these tracks.
    New(Vec<Track>),
    Rename(Id, String),
    AskDelete(Id, String),
    /// The name field of the dialog.
    Title(String),
    /// The main button of the dialog.
    Submit,
    Close,
    Created(BackendResult<Id>),
    Renamed(Id, String, BackendResult<()>),
    Deleted(Id, BackendResult<()>),
    /// Adds the tracks of the dialog to this playlist.
    AddTo(Id, String),
    Added(String, BackendResult<()>),
    Remove(Id, Box<Track>),
    Removed(Id, BackendResult<()>),
}

fn send(msg: PlaylistMsg) -> Message {
    Message::Playlist(msg)
}

/// The dialog over a dimmed window; a click outside closes it.
pub fn view<'a>(app: &'a App, cx: &Ctx<'a>, dialog: &'a Dialog) -> Element<'a> {
    let pal = cx.pal;
    if matches!(dialog, Dialog::Phone) {
        if let Some(large) = pairing::party::large(app, cx) {
            return large;
        }
    }
    let (title, body) = match dialog {
        Dialog::PickPlaylist(tracks) => {
            (cx.t("playlist.add_title"), add_to_playlist(app, cx, tracks))
        }
        Dialog::UpdateNotes => (cx.t("updates.notes"), update_notes(app, cx)),
        Dialog::Name {
            id, title, busy, ..
        } => {
            let heading = match id {
                Some(_) => cx.t("playlist.rename"),
                None => cx.t("playlist.new"),
            };
            (heading, name(cx, title, id.is_some(), *busy))
        }
        Dialog::Delete { title, busy, .. } => (cx.t("playlist.delete"), delete(cx, title, *busy)),
        Dialog::ResetLook => (cx.t("settings.reset_look"), reset_look(cx)),
        Dialog::ClearStats => (cx.t("settings.privacy.clear"), clear_stats(cx)),
        Dialog::Phone => (pairing::title(app, cx), pairing::view(app, cx)),
        Dialog::Licences => (cx.t("about.licences"), licences(cx)),
    };
    let width = match dialog {
        Dialog::Phone => pairing::width(app),
        Dialog::Licences => WIDTH_LICENCES,
        _ => WIDTH,
    };
    let head = row![
        text(title).size(size::H3).font(BOLD).width(Length::Fill),
        icon_button(pal, Icon::X, 16.0, false, Some(Message::CloseDialog)),
    ]
    .align_y(Alignment::Center);
    let card = container(column![head, body].spacing(space::L))
        .width(width)
        .padding(space::XL)
        .style(style::elevated(pal));
    opaque(
        mouse_area(
            container(opaque(card))
                .center(Length::Fill)
                .style(style::scrim(pal)),
        )
        .on_press(Message::CloseDialog),
    )
}

/// Release notes are Markdown: the marks that only make sense once rendered go.
fn plain(notes: &str) -> String {
    let lines = notes.lines().map(|line| {
        let line = line.trim_end();
        let line = match line.trim_start_matches('#') {
            heading if heading.len() < line.len() => heading.trim_start(),
            _ => line,
        };
        let text = line.trim_start();
        let indent = &line[..line.len() - text.len()];
        match text.strip_prefix("- ").or_else(|| text.strip_prefix("* ")) {
            Some(item) => format!("{indent}• {item}"),
            None => line.to_owned(),
        }
    });
    let text = lines.collect::<Vec<_>>().join("\n");
    text.replace("**", "").replace('`', "").trim().to_owned()
}

fn update_notes<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let (version, notes) = app.update_offer().unwrap_or_default();
    let heading = cx.i18n.tf("updates.current", &[("version", version)]);
    column![
        text(heading).size(size::LEAD).font(SEMIBOLD),
        container(
            scrollable(
                text(plain(notes))
                    .size(size::BODY)
                    .color(cx.pal.muted)
                    .width(Length::Fill)
            )
            .direction(style::slim())
            .style(style::scroll(cx.pal)),
        )
        .max_height(420),
    ]
    .spacing(space::M)
    .into()
}

fn licences<'a>(cx: &Ctx<'a>) -> Element<'a> {
    let font = |title, licence: &'static str| {
        column![
            text(title).size(size::LEAD).font(SEMIBOLD),
            text(licence)
                .size(size::SMALL + 0.5)
                .color(cx.pal.muted)
                .width(Length::Fill),
        ]
        .spacing(space::S)
        .padding(iced::Padding::default().right(space::L))
    };
    let both = column![
        font(cx.t("about.licence_inter"), INTER),
        font(cx.t("about.licence_lucide"), LUCIDE),
    ]
    .spacing(space::XL);
    container(
        scrollable(both)
            .direction(style::slim())
            .style(style::scroll(cx.pal)),
    )
    .max_height(420)
    .into()
}

fn entry<'a>(
    cx: &Ctx<'a>,
    picture: Element<'a>,
    title: String,
    message: PlaylistMsg,
) -> Element<'a> {
    button(
        row![picture, text(title).size(size::BODY).font(SEMIBOLD)]
            .spacing(space::M)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(space::S)
    .style(style::ghost(cx.pal, radius::S))
    .on_press(send(message))
    .into()
}

fn add_to_playlist<'a>(app: &'a App, cx: &Ctx<'a>, tracks: &[Track]) -> Element<'a> {
    let new = entry(
        cx,
        container(icon(Icon::Plus, 20.0).color(cx.pal.accent))
            .center(40)
            .style(style::filled(cx.pal.card, radius::S))
            .into(),
        cx.t("playlist.new").to_owned(),
        PlaylistMsg::New(tracks.to_vec()),
    );
    let own = |p: &&Playlist| app.own_playlists.contains(&p.id);
    let playlists = app.library.playlists.get().into_iter().flatten();
    let entries = playlists.filter(own).map(|p| {
        entry(
            cx,
            art(cx, &p.picture, 40.0, radius::S),
            ellipsize(&p.title, 40),
            PlaylistMsg::AddTo(p.id, p.title.clone()),
        )
    });
    let list = Column::with_children(std::iter::once(new).chain(entries)).spacing(space::XXS);
    container(
        scrollable(list)
            .direction(style::slim())
            .style(style::scroll(cx.pal)),
    )
    .max_height(420)
    .into()
}

/// Cancel (with `cancel`), then the dialog's `main` button, on the right.
fn buttons<'a>(cx: &Ctx<'a>, cancel: Message, main: Element<'a>) -> Element<'a> {
    let cancel = secondary(cx.pal, None, cx.t("action.cancel"), Some(cancel));
    row![gap().width(Length::Fill), cancel, main]
        .spacing(space::S)
        .into()
}

fn name<'a>(cx: &Ctx<'a>, title: &'a str, rename: bool, busy: bool) -> Element<'a> {
    let submit = (!busy && !title.trim().is_empty()).then(|| send(PlaylistMsg::Submit));
    let field = text_input(cx.t("playlist.name"), title)
        .id(NAME_INPUT)
        .on_input(|s| send(PlaylistMsg::Title(s)))
        .on_submit_maybe(submit.clone())
        .padding([space::M, space::L])
        .size(size::BODY)
        .style(style::field(cx.pal));
    let label = if rename {
        cx.t("action.save")
    } else {
        cx.t("action.create")
    };
    column![
        field,
        buttons(
            cx,
            send(PlaylistMsg::Close),
            primary(cx.pal, None, label, submit).into()
        )
    ]
    .spacing(space::L)
    .into()
}

fn delete<'a>(cx: &Ctx<'a>, title: &str, busy: bool) -> Element<'a> {
    let question = cx.i18n.tf("playlist.delete_confirm", &[("title", title)]);
    let confirm = danger(
        cx.pal,
        Some(Icon::Trash2),
        cx.t("action.delete"),
        (!busy).then(|| send(PlaylistMsg::Submit)),
    );
    column![
        text(question).size(size::BODY).color(cx.pal.muted),
        buttons(cx, send(PlaylistMsg::Close), confirm.into())
    ]
    .spacing(space::L)
    .into()
}

fn reset_look<'a>(cx: &Ctx<'a>) -> Element<'a> {
    let confirm = danger(
        cx.pal,
        Some(Icon::RotateCcw),
        cx.t("settings.reset_look.confirm"),
        Some(Message::ResetLook),
    );
    column![
        text(cx.t("settings.reset_look.question"))
            .size(size::BODY)
            .color(cx.pal.muted),
        buttons(cx, Message::CloseDialog, confirm.into())
    ]
    .spacing(space::L)
    .into()
}

fn clear_stats<'a>(cx: &Ctx<'a>) -> Element<'a> {
    let confirm = danger(
        cx.pal,
        Some(Icon::Trash2),
        cx.t("settings.privacy.clear_button"),
        Some(Message::Stats(crate::stats::StatsMsg::Clear)),
    );
    column![
        text(cx.t("settings.privacy.clear_question"))
            .size(size::BODY)
            .color(cx.pal.muted),
        buttons(cx, Message::CloseDialog, confirm.into())
    ]
    .spacing(space::L)
    .into()
}

#[cfg(test)]
mod tests {
    #[test]
    fn notes_read_without_their_markdown() {
        let notes = "## New\n- **Lyrics** in `mini`\n  * nested\n\n#1 in charts\n";
        let expected = "New\n• Lyrics in mini\n  • nested\n\n1 in charts";
        assert_eq!(super::plain(notes), expected);
    }
}
