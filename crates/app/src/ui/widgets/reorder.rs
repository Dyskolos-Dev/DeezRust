//! A scrolling list whose rows can be dragged to another place: the queue. A press that hardly
//! moves stays a click on the row; past that, a line shows where the row would land, its title
//! follows the mouse, and the list scrolls near its edges. Escape gives up.
//!
//! The drag lives in the widget's state: the app only hears of the move, once done.
use crate::app::{Element, Message};
use crate::ui::style;
use crate::ui::theme::{alpha, radius, size, space, Pal, SEMIBOLD};
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::text::{self, Paragraph as _, Renderer as _};
use iced::advanced::widget::operation::scrollable::{AbsoluteOffset, Scrollable};
use iced::advanced::widget::{self, tree, Operation, Tree, Widget};
use iced::advanced::{overlay, Clipboard, Shell};
use iced::widget::{column, container, scrollable, Column};
use iced::{
    alignment, border, keyboard, mouse, window, Background, Event, Length, Padding, Point,
    Rectangle, Renderer, Shadow, Size, Theme, Vector,
};
use std::time::Instant;

/// Room between rows.
const GAP: f32 = space::XXS;
/// How far the mouse goes, button down, before it is a drag and no longer a click.
const THRESHOLD: f32 = 6.0;
/// The list scrolls when a row is held this close to its top or bottom, faster and faster.
const EDGE: f32 = 56.0;
/// Pixels a second, at most.
const SPEED: f32 = 1_100.0;
/// Further than this beside the list, dropping changes nothing.
const BESIDE: f32 = 80.0;

type Paragraph = <Renderer as text::Renderer>::Paragraph;

/// A row that can be dragged.
pub struct Row<'a> {
    /// What it stands for: a drag ends by itself when its row is no longer there.
    pub id: u64,
    /// Shown beside the mouse during a drag.
    pub title: String,
    pub content: Element<'a>,
}

/// What a [`Reorder`] holds.
pub struct Content<'a> {
    /// Above the rows, scrolling with them.
    pub before: Vec<Element<'a>>,
    pub rows: Vec<Row<'a>>,
    pub after: Vec<Element<'a>>,
    pub padding: Padding,
    /// The right end of the rows has buttons: a press on this width does not start a drag.
    pub buttons: f32,
    /// The scrollbar only shows under the mouse.
    pub quiet: bool,
}

pub struct Reorder<'a> {
    list: Element<'a>,
    pal: Pal,
    /// How many elements come before the first row.
    before: usize,
    ids: Vec<u64>,
    titles: Vec<String>,
    first: usize,
    buttons: f32,
    on_move: fn(usize, usize) -> Message,
}

/// `first` is the index of the first row in the whole list; `on_move` gets the index a row comes
/// from, and the one it has after the move.
pub fn reorder<'a>(
    pal: Pal,
    content: Content<'a>,
    first: usize,
    on_move: fn(usize, usize) -> Message,
) -> Element<'a> {
    let before = content.before.len();
    let (mut ids, mut titles, mut rows) = (Vec::new(), Vec::new(), Vec::new());
    for row in content.rows {
        ids.push(row.id);
        titles.push(row.title);
        rows.push(row.content);
    }
    let rows: Column<'a, Message> = column(content.before)
        .extend(rows)
        .extend(content.after)
        .spacing(GAP);
    let list = scrollable(container(rows).padding(content.padding))
        .direction(style::slim())
        .height(Length::Fill);
    let list = if content.quiet {
        list.style(style::scroll_quiet(pal))
    } else {
        list.style(style::scroll(pal))
    };
    Element::new(Reorder {
        list: list.into(),
        pal,
        before,
        ids,
        titles,
        first,
        buttons: content.buttons,
        on_move,
    })
}

/// A row held by the mouse.
struct Grab {
    /// Its index in the whole list, and what it stands for.
    index: usize,
    /// Its place among the rows when it was pressed.
    row: usize,
    id: u64,
    from: Point,
    at: Point,
    dragging: bool,
    /// The last frame that scrolled the list.
    scrolled: Option<Instant>,
}

#[derive(Default)]
struct State {
    grab: Option<Grab>,
    /// Another row took the place of the one that is pressed: letting go is no click on it.
    stale: bool,
    /// How far down the list is scrolled.
    offset: f32,
}

/// Reads how far the list is scrolled, after scrolling it by `by`.
struct Scroll {
    by: f32,
    offset: f32,
}

impl Operation for Scroll {
    /// The rows are of no interest.
    fn traverse(&mut self, _operate: &mut dyn FnMut(&mut dyn Operation)) {}

    fn scrollable(
        &mut self,
        _id: Option<&widget::Id>,
        bounds: Rectangle,
        content: Rectangle,
        translation: Vector,
        state: &mut dyn Scrollable,
    ) {
        self.offset = translation.y;
        if self.by != 0.0 {
            let by = AbsoluteOffset { x: 0.0, y: self.by };
            state.scroll_by(by, bounds, content);
            let end = (content.height - bounds.height).max(0.0);
            self.offset = (self.offset + self.by).clamp(0.0, end);
        }
    }
}

/// Where a row lands (its index among the rows) when it is dropped at the height `y`; the rows
/// are at `rows` (top and height). `from` itself when it stays.
fn landing(rows: &[(f32, f32)], from: usize, y: f32) -> usize {
    let above = rows.iter().filter(|(top, h)| top + h / 2.0 < y).count();
    // Taken out of its place, a row leaves those after it one place up.
    if above > from {
        above - 1
    } else {
        above
    }
}

/// How fast the list scrolls, in pixels a second, for the mouse at `y`.
fn edge_speed(bounds: Rectangle, y: f32) -> f32 {
    let edge = EDGE.min(bounds.height / 4.0);
    let up = (bounds.y + edge - y) / edge;
    let down = (y - (bounds.y + bounds.height - edge)) / edge;
    let push = if up > 0.0 {
        -up.min(1.0)
    } else {
        down.clamp(0.0, 1.0)
    };
    push * push.abs() * SPEED
}

impl Reorder<'_> {
    /// Where the rows are, not scrolled. `layout` is the scrollable's.
    fn rows<'b>(&self, layout: Layout<'b>) -> impl Iterator<Item = Rectangle> + 'b {
        let column = layout.children().next().and_then(|c| c.children().next());
        column
            .into_iter()
            .flat_map(|c| c.children())
            .skip(self.before)
            .take(self.ids.len())
            .map(|row| row.bounds())
    }

    /// Among the rows, the one held and where it would land; `None` when it stays.
    fn target(&self, grab: &Grab, offset: f32, layout: Layout<'_>) -> Option<(usize, usize)> {
        let bounds = layout.bounds();
        let beside = (bounds.x - grab.at.x).max(grab.at.x - bounds.x - bounds.width);
        let from = grab.index.checked_sub(self.first)?;
        if !grab.dragging || beside > BESIDE {
            return None;
        }
        let rows: Vec<_> = self.rows(layout).map(|r| (r.y, r.height)).collect();
        let y = grab.at.y.clamp(bounds.y, bounds.y + bounds.height) + offset;
        let to = landing(&rows, from, y);
        (to != from).then_some((from, to))
    }

    /// The row under the mouse forgets that it is pressed.
    fn let_go(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        viewport: &Rectangle,
    ) {
        self.list.as_widget_mut().update(
            &mut tree.children[0],
            &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            layout,
            mouse::Cursor::Unavailable,
            renderer,
            clipboard,
            &mut Shell::new(&mut Vec::new()),
            viewport,
        );
    }

    fn scroll(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &Renderer, by: f32) -> f32 {
        let mut scroll = Scroll { by, offset: 0.0 };
        self.list
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, &mut scroll);
        scroll.offset
    }
}

impl Widget<Message, Theme, Renderer> for Reorder<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.list)]
    }

    fn diff(&self, tree: &mut Tree) {
        // The list changed under the mouse (the track started, it was removed from a phone).
        let state = tree.state.downcast_mut::<State>();
        let pressed = state.grab.as_ref().filter(|g| !g.dragging);
        state.stale |= pressed.is_some_and(|g| self.ids.get(g.row) != Some(&g.id));
        state.grab.take_if(|grab| {
            let row = grab.index.checked_sub(self.first);
            row.and_then(|i| self.ids.get(i)) != Some(&grab.id)
        });
        tree.diff_children(std::slice::from_ref(&self.list));
    }

    fn size(&self) -> Size<Length> {
        self.list.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.list
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.list
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let offset = self.scroll(tree, layout, renderer, 0.0);
        let state = tree.state.downcast_mut::<State>();
        state.offset = offset;
        if std::mem::take(&mut state.stale) {
            self.let_go(tree, layout, renderer, clipboard, viewport);
        }
        let state = tree.state.downcast_mut::<State>();

        // Under a drag, the list hears of no mouse but the wheel.
        let mut below = cursor;
        if let Some(grab) = &mut state.grab {
            if let Event::Mouse(mouse::Event::CursorMoved { .. }) = event {
                if let Some(at) = cursor.land().position() {
                    grab.at = at;
                }
                if !grab.dragging && grab.at.distance(grab.from) > THRESHOLD {
                    grab.dragging = true;
                    // It is not a click any more.
                    self.let_go(tree, layout, renderer, clipboard, viewport);
                }
            }
        }
        let state = tree.state.downcast_mut::<State>();
        if let Some(grab) = &mut state.grab {
            if grab.dragging {
                below = mouse::Cursor::Unavailable;
                match event {
                    Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                        let grab = state.grab.take().expect("held");
                        if let Some((from, to)) = self.target(&grab, offset, layout) {
                            shell.publish((self.on_move)(self.first + from, self.first + to));
                        }
                        shell.capture_event();
                        shell.request_redraw();
                        return;
                    }
                    Event::Keyboard(keyboard::Event::KeyPressed {
                        key: keyboard::Key::Named(keyboard::key::Named::Escape),
                        ..
                    }) => {
                        state.grab = None;
                        shell.capture_event();
                        shell.request_redraw();
                        return;
                    }
                    Event::Mouse(mouse::Event::WheelScrolled { .. }) => {
                        below = cursor;
                        shell.request_redraw();
                    }
                    Event::Mouse(_) => {
                        shell.request_redraw();
                        return;
                    }
                    Event::Window(window::Event::RedrawRequested(now)) => {
                        let since = grab.scrolled.replace(*now);
                        let speed = edge_speed(layout.bounds(), grab.at.y);
                        if speed == 0.0 {
                            grab.scrolled = None;
                        } else {
                            // A late frame does not make the list jump.
                            let secs = since
                                .map_or(0.0, |t| now.duration_since(t).as_secs_f32())
                                .min(0.05);
                            let new = self.scroll(tree, layout, renderer, speed * secs);
                            tree.state.downcast_mut::<State>().offset = new;
                            // Until the end of the list.
                            if since.is_none() || secs == 0.0 || new != offset {
                                shell.request_redraw();
                            }
                        }
                    }
                    _ => {}
                }
            } else if let Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) = event {
                state.grab = None;
            }
        } else if let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = event {
            if let Some(at) = cursor.position_over(layout.bounds()) {
                let inside = at + Vector::new(0.0, offset);
                let row = self.rows(layout).position(|r| r.contains(inside));
                let buttons = self.rows(layout).next().map(|r| r.x + r.width);
                let on_button = buttons.is_some_and(|right| at.x > right - self.buttons);
                state.grab = row.filter(|_| !on_button).map(|i| Grab {
                    index: self.first + i,
                    row: i,
                    id: self.ids[i],
                    from: at,
                    at,
                    dragging: false,
                    scrolled: None,
                });
            }
        }
        self.list.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            below,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State>();
        if state.grab.as_ref().is_some_and(|g| g.dragging) {
            return mouse::Interaction::Grabbing;
        }
        self.list.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let State { grab, offset, .. } = tree.state.downcast_ref::<State>();
        let grab = grab.as_ref().filter(|g| g.dragging);
        let cursor = match grab {
            Some(_) => mouse::Cursor::Unavailable,
            None => cursor,
        };
        self.list.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        let bounds = layout.bounds();
        let (Some(grab), Some(clip)) = (grab, bounds.intersection(viewport)) else {
            return;
        };
        let pal = self.pal;
        // The full-screen player fades: so does this.
        let shown = pal.text.a;
        let quad = |bounds: Rectangle, radius: f32| Quad {
            bounds,
            border: border::rounded(radius),
            ..Quad::default()
        };
        let rows: Vec<_> = self
            .rows(layout)
            .map(|r| r - Vector::new(0.0, *offset))
            .collect();
        renderer.with_layer(clip, |renderer| {
            // The row that leaves steps back.
            if let Some(row) = grab.index.checked_sub(self.first).and_then(|i| rows.get(i)) {
                renderer.fill_quad(quad(*row, radius::S), alpha(pal.surface, 0.62 * shown));
            }
            if let Some((from, to)) = self.target(grab, *offset, layout) {
                let row = rows[to];
                let y = if to > from {
                    row.y + row.height + GAP / 2.0
                } else {
                    row.y - GAP / 2.0
                };
                // Whole at both ends of the list.
                let y = y.clamp(bounds.y + 4.0, bounds.y + bounds.height - 4.0);
                let line = Rectangle::new(
                    Point::new(row.x + 6.0, y - 1.0),
                    Size::new(row.width - 6.0, 2.0),
                );
                renderer.fill_quad(quad(line, 1.0), pal.accent);
                let dot = Rectangle::new(Point::new(row.x, y - 4.0), Size::new(8.0, 8.0));
                renderer.fill_quad(quad(dot, 4.0), pal.accent);
            }
        });
        let title = grab.index.checked_sub(self.first);
        let Some(title) = title.and_then(|i| self.titles.get(i)) else {
            return;
        };
        let title = text::Text {
            content: title.as_str(),
            bounds: Size::new(f32::INFINITY, f32::INFINITY),
            size: size::SMALL.into(),
            line_height: text::LineHeight::default(),
            font: SEMIBOLD,
            align_x: text::Alignment::Left,
            align_y: alignment::Vertical::Top,
            shaping: text::Shaping::Advanced,
            wrapping: text::Wrapping::None,
        };
        let words_size = Paragraph::with_text(title).min_bounds();
        let tag = Size::new(
            (words_size.width + 2.0 * space::M).min(bounds.width - 2.0 * space::S),
            words_size.height + 2.0 * (space::XS + 2.0),
        );
        // Under the mouse, inside the panel.
        let right = bounds.x + bounds.width - space::S - tag.width;
        let bottom = bounds.y + bounds.height - space::XS - tag.height;
        let at = Point::new(
            (grab.at.x + 14.0).min(right).max(bounds.x + space::S),
            (grab.at.y + 14.0).min(bottom).max(bounds.y),
        );
        renderer.with_layer(clip, |renderer| {
            let tag = Rectangle::new(at, tag);
            renderer.fill_quad(
                Quad {
                    border: iced::Border {
                        color: pal.edge,
                        width: 1.0,
                        radius: radius::M.into(),
                    },
                    shadow: Shadow {
                        color: alpha(pal.shade, 0.35 * shown),
                        offset: Vector::new(0.0, 4.0),
                        blur_radius: 14.0,
                    },
                    ..quad(tag, 0.0)
                },
                Background::Color(pal.menu),
            );
            let inside = tag.shrink([0.0, space::M]);
            let words = Point::new(inside.x, tag.y + space::XS + 2.0);
            let title = text::Text {
                bounds: Size::new(words_size.width + 1.0, words_size.height),
                ..title.with_content(title.content.to_owned())
            };
            renderer.fill_text(title, words, pal.text, inside);
        });
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        // The hints of the buttons would be in the way.
        let state = tree.state.downcast_ref::<State>();
        if state.grab.as_ref().is_some_and(|g| g.dragging) {
            return None;
        }
        self.list.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

/// A row that shows `hovered` in place of `rest`, at its right end, while the mouse is over it.
/// `row` keeps that room free, `inset` pixels from its right edge.
pub fn hover_row<'a>(
    row: impl Into<Element<'a>>,
    rest: impl Into<Element<'a>>,
    hovered: impl Into<Element<'a>>,
    inset: f32,
) -> Element<'a> {
    Element::new(HoverRow {
        parts: [row.into(), rest.into(), hovered.into()],
        inset,
        was_over: false,
    })
}

struct HoverRow<'a> {
    /// The row, then what is at its end without the mouse, and with it.
    parts: [Element<'a>; 3],
    inset: f32,
    /// As drawn last.
    was_over: bool,
}

impl Widget<Message, Theme, Renderer> for HoverRow<'_> {
    fn tag(&self) -> tree::Tag {
        struct Tag;
        tree::Tag::of::<Tag>()
    }

    fn children(&self) -> Vec<Tree> {
        self.parts.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.parts);
    }

    fn size(&self) -> Size<Length> {
        self.parts[0].as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let [row, ends @ ..] = &mut self.parts;
        let (row_tree, end_trees) = tree.children.split_first_mut().expect("three parts");
        let row = row.as_widget_mut().layout(row_tree, renderer, limits);
        let room = row.size();
        let limits = layout::Limits::new(Size::ZERO, room);
        let mut nodes = vec![row];
        for (end, tree) in ends.iter_mut().zip(end_trees) {
            let node = end.as_widget_mut().layout(tree, renderer, &limits);
            let size = node.size();
            nodes.push(node.move_to(Point::new(
                room.width - self.inset - size.width,
                (room.height - size.height) / 2.0,
            )));
        }
        layout::Node::with_children(room, nodes)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let parts = self.parts.iter_mut().zip(&mut tree.children);
        for ((part, tree), layout) in parts.zip(layout.children()) {
            part.as_widget_mut()
                .operate(tree, layout, renderer, operation);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let over = cursor.is_over(layout.bounds());
        if let Event::Window(window::Event::RedrawRequested(_)) = event {
            self.was_over = over;
        } else if over != self.was_over {
            shell.request_redraw();
        }
        // The buttons at the end first: what they take is not for the row.
        let parts = self.parts.iter_mut().zip(&mut tree.children);
        for ((part, tree), layout) in parts.zip(layout.children()).rev() {
            part.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
            if shell.is_event_captured() {
                return;
            }
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let parts = self.parts.iter().zip(&tree.children).zip(layout.children());
        parts
            .rev()
            .map(|((part, tree), layout)| {
                part.as_widget()
                    .mouse_interaction(tree, layout, cursor, viewport, renderer)
            })
            .find(|interaction| *interaction != mouse::Interaction::None)
            .unwrap_or_default()
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let over = cursor.is_over(layout.bounds());
        let parts = self.parts.iter().zip(&tree.children).zip(layout.children());
        for (i, ((part, tree), layout)) in parts.enumerate() {
            if i == 0 || (i == 2) == over {
                part.as_widget()
                    .draw(tree, renderer, theme, style, layout, cursor, viewport);
            }
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        overlay::from_children(
            &mut self.parts,
            tree,
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_lands_where_the_line_shows() {
        // Five rows of 50, 2 apart.
        let rows: Vec<_> = (0..5).map(|i| (i as f32 * 52.0, 50.0)).collect();
        // Within its own place, or past the edge of the next one only: it stays.
        for y in [130.0, 80.0, 105.0, 155.0, 180.0] {
            assert_eq!(landing(&rows, 2, y), 2, "{y}");
        }
        assert_eq!(landing(&rows, 2, 182.0), 3);
        assert_eq!(landing(&rows, 2, 76.0), 1);
        assert_eq!(landing(&rows, 2, -40.0), 0);
        assert_eq!(landing(&rows, 2, 900.0), 4);
        assert_eq!(landing(&rows, 0, 900.0), 4);
        assert_eq!(landing(&rows, 4, 0.0), 0);
    }

    #[test]
    fn the_list_scrolls_near_its_edges_only() {
        let bounds = Rectangle::new(Point::new(0.0, 100.0), Size::new(300.0, 600.0));
        assert_eq!(edge_speed(bounds, 400.0), 0.0);
        assert_eq!(edge_speed(bounds, 160.0), 0.0);
        assert!(edge_speed(bounds, 130.0) < 0.0);
        assert!(edge_speed(bounds, 110.0) < edge_speed(bounds, 130.0));
        assert_eq!(edge_speed(bounds, 0.0), -SPEED);
        assert!(edge_speed(bounds, 670.0) > 0.0);
        assert_eq!(edge_speed(bounds, 900.0), SPEED);
    }
}
