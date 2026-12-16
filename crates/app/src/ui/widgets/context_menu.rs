//! A context menu: wraps some content and opens a floating menu at the cursor on right click
//! (or left click, for "⋯" buttons and quick pickers). The menu is built lazily, only while
//! open, and closes on a click outside, on Escape, or once one of its items is clicked.
use crate::app::{Ctx, Element, Message};
use crate::ui::style;
use crate::ui::theme::{size, space, BOLD, FONT, SEMIBOLD};
use crate::ui::widgets::icons::{icon, Icon};
use iced::advanced::layout::{self, Layout};
use iced::advanced::overlay;
use iced::advanced::renderer;
use iced::advanced::widget::{self, tree, Tree, Widget};
use iced::advanced::{Clipboard, Shell};
use iced::widget::{button, column, container, row, rule, text};
use iced::{
    keyboard, mouse, Alignment, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Right,
    Left,
}

pub struct ContextMenu<'a> {
    content: Element<'a>,
    make_menu: Box<dyn Fn() -> Element<'a> + 'a>,
    menu: Option<Element<'a>>,
    trigger: Trigger,
}

#[derive(Default)]
struct State {
    open_at: Option<Point>,
    menu_tree: Option<Tree>,
}

/// Opens `menu()` on right click over `content`.
pub fn context_menu<'a>(
    content: impl Into<Element<'a>>,
    menu: impl Fn() -> Element<'a> + 'a,
) -> ContextMenu<'a> {
    ContextMenu {
        content: content.into(),
        make_menu: Box::new(menu),
        menu: None,
        trigger: Trigger::Right,
    }
}

/// Opens `menu()` on left click over `content` (which must not be a button itself).
pub fn dropdown<'a>(
    content: impl Into<Element<'a>>,
    menu: impl Fn() -> Element<'a> + 'a,
) -> ContextMenu<'a> {
    ContextMenu {
        trigger: Trigger::Left,
        ..context_menu(content, menu)
    }
}

impl<'a> Widget<Message, Theme, Renderer> for ContextMenu<'a> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        self.content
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
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        if shell.is_event_captured() {
            return;
        }
        let wanted = match self.trigger {
            Trigger::Right => mouse::Button::Right,
            Trigger::Left => mouse::Button::Left,
        };
        if let Event::Mouse(mouse::Event::ButtonPressed(button)) = event {
            if *button == wanted {
                if let Some(position) = cursor.position_over(layout.bounds()) {
                    let state = tree.state.downcast_mut::<State>();
                    state.open_at = Some(position);
                    shell.capture_event();
                    shell.invalidate_layout();
                    shell.request_redraw();
                }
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
        let inner = self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        );
        if inner == mouse::Interaction::None
            && self.trigger == Trigger::Left
            && cursor.is_over(layout.bounds())
        {
            mouse::Interaction::Pointer
        } else {
            inner
        }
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
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let state = tree.state.downcast_mut::<State>();
        let Some(open_at) = state.open_at else {
            state.menu_tree = None;
            return self.content.as_widget_mut().overlay(
                &mut tree.children[0],
                layout,
                renderer,
                viewport,
                translation,
            );
        };
        let menu = self.menu.insert((self.make_menu)());
        match &mut state.menu_tree {
            Some(menu_tree) => menu_tree.diff(&*menu),
            None => state.menu_tree = Some(Tree::new(&*menu)),
        }
        let State {
            open_at: open,
            menu_tree,
        } = state;
        Some(overlay::Element::new(Box::new(MenuOverlay {
            menu,
            tree: menu_tree.as_mut().expect("menu tree just set"),
            open,
            position: open_at + translation,
        })))
    }
}

impl<'a> From<ContextMenu<'a>> for Element<'a> {
    fn from(menu: ContextMenu<'a>) -> Self {
        Element::new(menu)
    }
}

struct MenuOverlay<'a, 'b> {
    menu: &'b mut Element<'a>,
    tree: &'b mut Tree,
    open: &'b mut Option<Point>,
    position: Point,
}

impl MenuOverlay<'_, '_> {
    fn close(&mut self, shell: &mut Shell<'_, Message>) {
        *self.open = None;
        shell.invalidate_layout();
        shell.request_redraw();
    }
}

impl overlay::Overlay<Message, Theme, Renderer> for MenuOverlay<'_, '_> {
    fn layout(&mut self, renderer: &Renderer, bounds: Size) -> layout::Node {
        let limits = layout::Limits::new(Size::ZERO, bounds);
        let node = self
            .menu
            .as_widget_mut()
            .layout(self.tree, renderer, &limits);
        let size = node.size();
        let margin = 6.0;
        let x = if self.position.x + size.width + margin > bounds.width {
            (self.position.x - size.width).max(margin)
        } else {
            self.position.x
        };
        let y = if self.position.y + size.height + margin > bounds.height {
            (self.position.y - size.height).max(margin)
        } else {
            self.position.y
        };
        node.move_to(Point::new(x, y))
    }

    fn draw(
        &self,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        self.menu.as_widget().draw(
            self.tree,
            renderer,
            theme,
            style,
            layout,
            cursor,
            &layout.bounds(),
        );
    }

    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        let over = cursor.is_over(layout.bounds());
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(_)) if !over => {
                self.close(shell);
                shell.capture_event();
                return;
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Escape),
                ..
            }) => {
                self.close(shell);
                shell.capture_event();
                return;
            }
            _ => {}
        }
        self.menu.as_widget_mut().update(
            self.tree,
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            &layout.bounds(),
        );
        if over {
            if let Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) = event {
                if shell.is_event_captured() || !shell.is_empty() {
                    self.close(shell);
                }
            }
            // The menu is opaque: nothing under it reacts.
            if matches!(event, Event::Mouse(_)) {
                shell.capture_event();
            }
        }
    }

    fn operate(
        &mut self,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        self.menu
            .as_widget_mut()
            .operate(self.tree, layout, renderer, operation);
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.menu.as_widget().mouse_interaction(
            self.tree,
            layout,
            cursor,
            &layout.bounds(),
            renderer,
        )
    }
}

/// One entry of a menu: icon and label in the main text colour, an accent tint on hover.
pub fn item<'a>(cx: &Ctx<'a>, glyph: Icon, label: impl Into<String>, on: Message) -> Element<'a> {
    entry(cx, glyph, label.into(), false, on)
}

/// An entry that ends something (logging out): red, with a red tint on hover.
pub fn danger_item<'a>(
    cx: &Ctx<'a>,
    glyph: Icon,
    label: impl Into<String>,
    on: Message,
) -> Element<'a> {
    entry(cx, glyph, label.into(), true, on)
}

fn entry<'a>(cx: &Ctx<'a>, glyph: Icon, label: String, danger: bool, on: Message) -> Element<'a> {
    let color = if danger { cx.pal.danger } else { cx.pal.text };
    button(
        row![
            icon(glyph, 16.0).color(color),
            text(label).size(size::BODY).color(color)
        ]
        .spacing(space::M)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([space::S, space::M])
    .style(style::menu_item(cx.pal, danger))
    .on_press(on)
    .into()
}

/// A selectable entry, with a check mark when selected.
pub fn choice<'a>(
    cx: &Ctx<'a>,
    label: impl Into<String>,
    selected: bool,
    on: Message,
) -> Element<'a> {
    let label: String = label.into();
    let mark: Element<'a> = if selected {
        icon(Icon::Check, 16.0).color(cx.pal.accent).into()
    } else {
        iced::widget::space().width(16).into()
    };
    button(
        row![
            mark,
            text(label)
                .size(size::BODY)
                .color(cx.pal.text)
                .font(if selected { SEMIBOLD } else { FONT })
        ]
        .spacing(space::M)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([space::S, space::M])
    .style(style::menu_item(cx.pal, false))
    .on_press(on)
    .into()
}

/// A thin line between groups of entries.
pub fn separator<'a>(cx: &Ctx<'a>) -> Element<'a> {
    container(rule::horizontal(1).style(style::menu_divider(cx.pal)))
        .padding([space::XS, space::XS])
        .into()
}

/// The floating panel around menu entries: a raised surface, lighter than the window, with a
/// border and a shadow; `title` heads it (the account name, what is being picked).
pub fn panel<'a>(
    cx: &Ctx<'a>,
    title: Option<String>,
    items: Vec<Element<'a>>,
    width: f32,
) -> Element<'a> {
    let mut col = column![].spacing(space::XXS);
    if let Some(title) = title {
        col = col
            .push(
                container(
                    text(title)
                        .size(size::BODY + 1.0)
                        .font(BOLD)
                        .color(cx.pal.text)
                        .wrapping(text::Wrapping::None),
                )
                .clip(true)
                .padding([space::S, space::M]),
            )
            .push(separator(cx));
    }
    container(col.extend(items))
        .width(width)
        .padding(space::XS + 2.0)
        .style(style::menu(cx.pal))
        .into()
}

#[cfg(test)]
mod tests {
    use crate::ui::style::menu_surface;
    use crate::ui::theme::{luminance, Pal, DEFAULT_ACCENT};
    use iced::Color;

    /// WCAG contrast ratio of two opaque colours.
    fn contrast(a: Color, b: Color) -> f32 {
        let linear = |c: f32| {
            if c <= 0.039_28 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        let l = |c: Color| 0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b);
        let (x, y) = (l(a), l(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn menus_are_readable_and_stand_out_in_both_themes() {
        for dark in [true, false] {
            let p = Pal::new(dark, DEFAULT_ACCENT);
            let surface = menu_surface(p);
            assert!(contrast(p.text, surface) >= 7.0, "dark: {dark}");
            assert!(contrast(p.danger, surface) >= 3.0, "dark: {dark}");
            if dark {
                assert!(luminance(surface) > luminance(p.bg) + 0.1);
                assert!(luminance(surface) > luminance(p.surface) + 0.08);
            }
        }
    }
}
