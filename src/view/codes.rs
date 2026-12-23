//! Keys written on the buttons: their own, or the code `;` waits for.

use super::*;
use crate::app::Target;

const KEY_SIZE: f32 = 11.0;
/// The panel of a bot, scrolled with the arrows while a code is typed.
pub const PANEL_ID: &str = "bot-panel";
pub const PANEL_STEP: f32 = 3.0 * (BOT_ROW_H + BOT_ROW_GAP);

/// The buttons of the bot panel above the compose field.
pub fn panel_targets(app: &App, open: &OpenChat) -> Vec<Target> {
    if let Some(search) = &open.inline_search {
        let page = search.page.as_ref().filter(|_| !search.busy);
        return page.map_or_else(Vec::new, |page| {
            (0..page.results.len()).map(|index| Target::Found { query_id: page.query_id, index }).collect()
        });
    }
    if open.bot_menu_open {
        return (0..open.bot_commands().len()).map(Target::Command).collect();
    }
    match app.bot_keyboard().filter(|_| app.shows_bot_keyboard()) {
        Some((id, keyboard)) => supported(&keyboard.rows).map(|index| Target::Reply { id, index }).collect(),
        None => Vec::new(),
    }
}

fn supported(rows: &[Vec<tg::BotButton>]) -> impl Iterator<Item = usize> {
    rows.iter().flatten().enumerate().filter(|(_, item)| !matches!(item.action, tg::BotAction::Unsupported)).map(|(i, _)| i)
}

/// The buttons of a message; `all`: with those that show no code otherwise.
pub fn message_targets(app: &App, m: &Msg, all: bool) -> Vec<Target> {
    let msg_id = m.id;
    let mut targets = Vec::new();
    if let Some(poll) = &m.poll {
        if poll_pickable(poll) {
            targets.extend((0..poll.options.len()).map(|index| Target::PollOption { msg_id, index }));
        }
        if poll_button_shown(poll) && app.poll_picks.get(&msg_id).is_some_and(|picks| !picks.is_empty()) {
            targets.push(Target::PollVote(msg_id));
        }
        if poll_names_voters(poll) {
            targets.push(Target::PollWho(msg_id));
        }
    }
    targets.extend(supported(inline_bot_rows(m)).map(|index| Target::Inline { msg_id, index }));
    if m.comments.is_some() {
        targets.push(Target::Comments(msg_id));
    }
    if all {
        targets.extend((0..m.media.len()).map(|item| Target::Media { msg_id, item }));
        targets.extend(m.reactions.iter().map(|r| Target::Reaction { msg_id, kind: r.kind.clone() }));
    }
    targets
}

/// A key of a button's own.
pub fn key_label<'a>(key: impl Into<String>) -> Element<'a, Message> {
    label(key.into(), false)
}

fn label<'a>(key: String, lit: bool) -> Element<'a, Message> {
    let italic = Font { style: font::Style::Italic, ..Font::DEFAULT };
    container(
        text(key).size(KEY_SIZE).line_height(1.1).font(italic).wrapping(Wrapping::None).style(move |t: &Theme| {
            let p = t.extended_palette();
            text::Style { color: Some(if lit { p.primary.base.text } else { p.primary.base.color }) }
        }),
    )
    .padding([0, 3])
    .style(move |t: &Theme| container::Style {
        background: lit.then(|| t.palette().primary.into()),
        border: iced::border::rounded(3),
        ..Default::default()
    })
    .into()
}

/// The code of a button, lit up once `;` is pressed. It takes the same room
/// then, and when the letters typed rule it out.
pub fn code_label<'a>(app: &App, target: &Target) -> Option<Element<'a, Message>> {
    let code = app.code(target)?;
    Some(label(format!(";{code}"), app.hinting().is_some_and(|typed| code.starts_with(typed))))
}

/// `content` with a key in the bottom right corner, beside it.
pub fn cornered<'a>(content: impl Into<Element<'a, Message>>, key: Option<Element<'a, Message>>) -> Element<'a, Message> {
    match key {
        Some(key) => row![container(content).width(Length::Fill).clip(true), key].spacing(4).align_y(Alignment::End).into(),
        None => content.into(),
    }
}

/// The code over the corner of something small, only after `;`.
pub fn covered<'a>(app: &App, content: impl Into<Element<'a, Message>>, target: &Target) -> Element<'a, Message> {
    match app.hinting().and_then(|_| code_label(app, target)) {
        Some(code) => over(content, code),
        None => content.into(),
    }
}

/// `key` over the bottom right corner of `content`.
pub fn over<'a>(content: impl Into<Element<'a, Message>>, key: Element<'a, Message>) -> Element<'a, Message> {
    stack![
        content.into(),
        container(key).width(Length::Fill).height(Length::Fill).align_x(Alignment::End).align_y(Alignment::End),
    ]
    .into()
}
