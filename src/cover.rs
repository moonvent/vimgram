//! A looping video that fills its cell and stays inside the message list.
//!
//! `VideoPlayer` with `ContentFit::Cover` cuts the overflow off in a layer
//! of its own, and a layer in iced is not cut by the one around it: scrolled
//! halfway off the list, the video was drawn over the chat header. Here the
//! player is laid out at the size of the whole picture, so it needs no
//! layer, and the layer is made here from what is in view of the cell.

use iced::advanced::widget::{Tree, Widget, tree};
use iced::advanced::{Clipboard, Layout, Shell, layout, mouse, renderer};
use iced::{ContentFit, Element, Event, Length, Point, Rectangle, Size};
use iced_video_player::{Video, VideoPlayer};

pub struct CoverVideo<'a, Message> {
    player: Element<'a, Message>,
    /// The size of the cell.
    size: Size,
    /// The size of the picture that covers it.
    full: Size,
}

/// `video` covering a cell of this size.
pub fn cover_video<'a, Message: Clone + 'a>(video: &'a Video, size: Size) -> Element<'a, Message> {
    let (width, height) = video.size();
    let full = ContentFit::Cover.fit(Size::new(width.max(1) as f32, height.max(1) as f32), size);
    let player = VideoPlayer::new(video).width(full.width).height(full.height).content_fit(ContentFit::Fill).into();
    Element::new(CoverVideo { player, size, full })
}

impl<Message> Widget<Message, iced::Theme, iced::Renderer> for CoverVideo<'_, Message> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.size.width), Length::Fixed(self.size.height))
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::stateless()
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.player)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.player));
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        let size = limits.resolve(self.size.width, self.size.height, Size::ZERO);
        let full = layout::Limits::new(Size::ZERO, self.full);
        let player = self.player.as_widget_mut().layout(&mut tree.children[0], renderer, &full);
        let at = Point::new((size.width - self.full.width) / 2.0, (size.height - self.full.height) / 2.0);
        layout::Node::with_children(size, vec![player.move_to(at)])
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if let Some(player) = layout.children().next() {
            let tree = &mut tree.children[0];
            self.player.as_widget_mut().update(tree, event, player, cursor, renderer, clipboard, shell, viewport);
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        let (Some(shown), Some(player)) = (layout.bounds().intersection(viewport), layout.children().next()) else {
            return;
        };
        renderer.with_layer(shown, |renderer| {
            self.player.as_widget().draw(&tree.children[0], renderer, theme, style, player, cursor, &shown);
        });
    }
}
