//! Rendering. Lists are virtualized: only rows that fit the window are built,
//! so thousands of chats or messages cost nothing extra per frame.

use chrono::{DateTime, Local};
use iced::advanced::widget::{Id, Operation, operate, operation::{Outcome, Scrollable, scrollable as scroll_operation}};
use iced::widget::scrollable::{Direction, Scrollbar};
use iced::widget::text::Wrapping;
use iced::widget::{
    Column, Row, button, canvas, center, column, container, image, keyed_column, mouse_area, progress_bar, rich_text, row, rule, scrollable,
    slider, space, span, stack, text, tooltip,
};
use iced::mouse::Interaction;
use iced::{Alignment, Color, ContentFit, Element, Font, Length, Rectangle, Size, Task, Theme, Vector, font};
use iced_video_player::VideoPlayer;

use crate::app::{App, Target, Auth, Busy, Chat, Compose, Confirm, Download, Focus, Message, Pane, COMPOSE_ID, OpenChat, ProfileGallery, ProfileRow, StickerSuggestions, VideoPlayback, VoicePlayback};
use crate::call::{self, Phase};
use crate::config;
use crate::emoji::{self, Picker};
use crate::feed::Feed;
use crate::fonts::{self, EMOJI};
use crate::media::Loaded;
use crate::player::{self, SpeedKind};
use crate::tg::{self, ChatKind, FileRef, Media, Membership, Msg, Presence, Preview, ReactionKind, Sender, Style, Version, fmt_count, fmt_duration, fmt_size};
use crate::vim::{Input, Mode};

pub mod codes;
mod settings;
mod shared;
use codes::{code_label, cornered, covered, key_label, over};
pub use settings::settings_fit;
pub use shared::{shared_grid, shared_thumb};

pub const FOLDER_W: f32 = 76.0;
const FOLDER_ROW_H: f32 = 66.0;
pub const SIDEBAR_W: f32 = 340.0;
pub const CHAT_ROW_H: f32 = 72.0;
/// Two lines of 13px preview text.
const PREVIEW_H: f32 = 34.0;
const AVATAR: f32 = 42.0;
pub const STATUS_H: f32 = 26.0;
pub const HEADER_H: f32 = 44.0;
pub const TEXT: f32 = 15.0;
/// Behind Visual-selected text, and the Read-mode cursor.
const SELECTION_ALPHA: f32 = 0.3;
/// Between keys in a hint.
const KEY_GAP: &str = "   ";
const READ_CURSOR_ALPHA: f32 = 0.55;
/// Bionic reading: the rest of a word after its bold head.
const BIONIC_TAIL_ALPHA: f32 = 0.7;
const MSG_LINE_HEIGHT: f32 = 1.5;
const LINE_H: f32 = TEXT * MSG_LINE_HEIGHT;
const BOT_ROW_H: f32 = 30.0;
const BOT_ROW_GAP: f32 = 4.0;
const BOT_VISIBLE_ROWS: usize = 3;
const COMPOSE_LINE_H: f32 = TEXT * 1.35;
const BUBBLE_PAD_X: f32 = 10.0;
const MSG_PAD_X: f32 = 16.0;
const MSG_SPACING: f32 = 2.0;
/// The ↓ button that brings a scrolled-up chat back to its newest messages.
const TO_LATEST: f32 = 40.0;
/// Space between the newest message and the line above the compose field.
const LIST_BOTTOM: f32 = 12.0;
pub const MAX_COMPOSE_LINES: usize = 8;
pub const STICKER_SUGGESTIONS_ID: &str = "sticker-suggestions";
pub const STICKER_SUGGESTION_CELL: f32 = 66.0;
const STICKER_SUGGESTIONS_H: f32 = STICKER_SUGGESTION_CELL + 12.0;
const BANNER_H: f32 = 24.0;
const REPLY_H: f32 = 28.0;
const PHOTO_MAX: Size = Size::new(420.0, 380.0);
const VIDEO_MAX: Size = Size::new(420.0, 340.0);
const ROUND_VIDEO: f32 = 220.0;
const GIF_MAX: Size = Size::new(360.0, 300.0);
const STICKER_MAX: Size = Size::new(170.0, 170.0);
const VOICE: Size = Size::new(380.0, 30.0);
/// A music file: name line, progress, time line.
const AUDIO: Size = Size::new(380.0, 48.0);
/// The waveform of a voice message: its size, a bar's width and the
/// distance from one bar to the next.
const WAVE_W: f32 = 210.0;
const WAVE_H: f32 = 22.0;
const WAVE_BAR: f32 = 2.5;
const WAVE_STEP: f32 = 4.0;
const MEDIA_GAP: f32 = 4.0;
/// Sender avatar next to messages.
const MSG_AVATAR: f32 = 34.0;
const MSG_AVATAR_GAP: f32 = 8.0;
const HEADER_AVATAR: f32 = 32.0;
/// Two lines of the pinned message.
const PINNED_TEXT_H: f32 = 13.0 * 1.3 * 2.0;
const PINNED_H: f32 = 11.0 * 1.3 + PINNED_TEXT_H + 13.0;
/// Bar of a voice message playing in another chat.
const PLAYER_H: f32 = 44.0;
const ALBUM_GAP: f32 = 4.0;
/// Emoji panel: grid cell, the tab bar and search line above the grid,
/// the name line below it.
const EMOJI_CELL: f32 = 36.0;
const EMOJI_PAD: f32 = 8.0;
const EMOJI_TABS_H: f32 = 34.0;
const EMOJI_LINE_H: f32 = 22.0;
const EMOJI_W: f32 = EMOJI_CELL * emoji::COLS as f32 + 2.0 * EMOJI_PAD + 1.0;
const SIDEBAR_TABS_H: f32 = 36.0;

/// Grid rows that fit beside the messages and compose box.
pub fn emoji_rows(app: &App) -> usize {
    let height = chat_body_height(app.size, app.shows_pinned_bar(), app.media_bars());
    let height = height - if app.emoji.as_ref().is_some_and(|picker| picker.react.is_none()) {
        SIDEBAR_TABS_H + 1.0
    } else {
        0.0
    };
    (((height - EMOJI_TABS_H - 2.0 * EMOJI_LINE_H - 2.0 * EMOJI_PAD) / EMOJI_CELL).floor() as usize).max(1)
}

/// Date separator above the first message of each day.
const DAY_H: f32 = 30.0;
/// "Forwarded from …" line above a forwarded message.
const FORWARD_H: f32 = 27.0;
/// Reactions under a message: one chip, a line of chips with the space
/// between lines, and a pessimistic chip width.
const REACTION_CHIP_H: f32 = 24.0;
const REACTIONS_H: f32 = REACTION_CHIP_H + 4.0;
const REACTION_W: f32 = 68.0;
/// Custom emoji in a reaction chip, and the pixels it is decoded at (sharp
/// up to 2× scaling).
const REACTION_EMOJI: f32 = 18.0;
pub const REACTION_EMOJI_PX: f32 = 2.0 * REACTION_EMOJI;
/// Line between posts or between messages far apart in time.
const BLOCK_H: f32 = 13.0;
/// "💬 12 comments" under a channel post.
const COMMENTS_H: f32 = 22.0;
/// An earlier text of an edited message (`gh`): the line with its time,
/// the space before the next one, how far in it is.
const VERSION_HEAD_H: f32 = 18.0;
const VERSION_GAP: f32 = 6.0;
const VERSION_INDENT: f32 = 12.0;
const BLOCK_GAP: i32 = 3600;

pub fn chat_rows(size: Size) -> usize {
    (((size.height - STATUS_H - HEADER_H) / CHAT_ROW_H).floor() as usize).max(1)
}

/// Photos and videos beside the chat: half of the room right of the
/// chat list.
pub fn side_width(size: Size) -> f32 {
    ((size.width - FOLDER_W - SIDEBAR_W) / 2.0).floor().max(0.0)
}

/// Width of the chat pane: what the chat list and the viewer beside it
/// (`side`) leave.
fn pane_width(size: Size, side: bool) -> f32 {
    let side = if side { side_width(size) + 1.0 } else { 0.0 };
    size.width - FOLDER_W - SIDEBAR_W - 1.0 - side
}

fn emoji_width(size: Size, side: bool) -> f32 {
    EMOJI_W.min(pane_width(size, side).max(0.0) * 0.48)
}

/// Width available for the compose text after padding and the sidebar.
pub fn compose_text_width(size: Size, emoji: bool, side: bool) -> f32 {
    let panel = if emoji { emoji_width(size, side) } else { 0.0 };
    pane_width(size, side) - 2.0 * MSG_PAD_X - panel
}

/// Screen lines `text` takes in the compose box `width` wide, laid out in
/// the current font: an estimate from an average letter width was too low
/// for wide fonts like OpenDyslexic and hid the wrapped line.
pub fn compose_lines(text: &str, width: f32) -> usize {
    // cosmic-text lays out no line after a final Enter.
    let runs = compose_paragraph(text, width).buffer().layout_runs().count();
    (runs + usize::from(text.ends_with('\n'))).max(1)
}

/// The screen line (from 0) of the compose box the cursor at byte `at` is on.
pub fn compose_cursor_line(text: &str, at: usize, width: f32) -> usize {
    let paragraph = compose_paragraph(text, width);
    let runs: Vec<_> = paragraph.buffer().layout_runs().collect();
    // Only the empty line after a final Enter has no layout run.
    let after_enter = runs.len().saturating_sub(usize::from(!text.ends_with('\n')));
    caret_run(&runs, text, at).map_or(after_enter, |(line, _, _)| line)
}

fn compose_height(input: &Input, width: f32, banner: bool) -> f32 {
    let lines = compose_lines(input.as_str(), width).clamp(1, MAX_COMPOSE_LINES);
    20.0 + lines as f32 * COMPOSE_LINE_H + if banner { BANNER_H } else { 0.0 }
}

fn chat_body_height(size: Size, pinned: bool, media_bars: usize) -> f32 {
    let pinned = if pinned { PINNED_H + 1.0 } else { 0.0 };
    size.height - STATUS_H - HEADER_H - 1.0 - pinned - media_bars as f32 * (PLAYER_H + 1.0)
}

/// Width and height available to the message list.
pub fn messages_viewport(
    size: Size,
    compose: &Input,
    banner: bool,
    pinned: bool,
    emoji: bool,
    media_bars: usize,
    side: bool,
    stickers: bool,
    bot_controls: f32,
) -> (f32, f32) {
    let panel = if emoji { emoji_width(size, side) } else { 0.0 };
    let width = pane_width(size, side) - 2.0 * MSG_PAD_X - MSG_AVATAR - MSG_AVATAR_GAP - panel;
    let compose = compose_height(compose, compose_text_width(size, emoji, side), banner);
    let stickers = if stickers { STICKER_SUGGESTIONS_H + 1.0 } else { 0.0 };
    let height = chat_body_height(size, pinned, media_bars) - 1.0 - compose - stickers - bot_controls - LIST_BOTTOM;
    (width.max(100.0), height.max(COMPOSE_LINE_H))
}

/// On-screen size of a single media item: scaled down to fit, never up.
pub fn media_size(media: &Media, width: f32) -> Size {
    let max = match media {
        Media::Photo { .. } | Media::Locked { .. } => PHOTO_MAX,
        Media::Video { round: true, .. } => Size::new(ROUND_VIDEO, ROUND_VIDEO),
        Media::Video { .. } => VIDEO_MAX,
        Media::Animation { .. } => GIF_MAX,
        Media::Sticker { .. } => STICKER_MAX,
        Media::Voice { .. } => return Size::new(VOICE.width.min(width - 20.0), VOICE.height),
        // A file takes a row like a track.
        Media::Audio { .. } | Media::Document { .. } => return Size::new(AUDIO.width.min(width - 20.0), AUDIO.height),
    };
    let bounds = Size::new(max.width.min(width - 20.0).max(40.0), max.height);
    let (w, h) = media.dims().map_or((1.0, 1.0), |(w, h)| (w as f32, h as f32));
    let scale = (bounds.width / w).min(bounds.height / h);
    // Small photos are not blown up, but round videos always fill their circle.
    let scale = if matches!(media, Media::Video { round: true, .. }) { scale } else { scale.min(1.0) };
    Size::new((w * scale).round().max(1.0), (h * scale).round().max(1.0))
}

/// Album grid: columns and the size of one square cell.
fn album_layout(count: usize, width: f32) -> (usize, Size) {
    let cols = match count {
        1 => 1,
        2 | 4 => 2,
        _ => 3,
    };
    let total = PHOTO_MAX.width.min(width - 20.0).max(60.0);
    let cell = ((total - ALBUM_GAP * (cols - 1) as f32) / cols as f32).floor();
    (cols, Size::new(cell, cell))
}

/// An album of music or other files: one under another, not a grid.
fn tracklist(media: &[Media]) -> bool {
    media.len() > 1 && media.iter().all(|m| matches!(m, Media::Audio { .. } | Media::Document { .. }))
}

/// Size of every media item of a message, in order.
pub fn media_sizes(media: &[Media], width: f32) -> Vec<Size> {
    if media.len() <= 1 || tracklist(media) {
        media.iter().map(|m| media_size(m, width)).collect()
    } else {
        vec![album_layout(media.len(), width).1; media.len()]
    }
}

fn media_block_height(media: &[Media], width: f32) -> f32 {
    match media.len() {
        0 => 0.0,
        1 => media_size(&media[0], width).height + MEDIA_GAP,
        n if tracklist(media) => n as f32 * AUDIO.height + (n - 1) as f32 * ALBUM_GAP + MEDIA_GAP,
        n => {
            let (cols, cell) = album_layout(n, width);
            let rows = n.div_ceil(cols) as f32;
            rows * cell.height + (rows - 1.0) * ALBUM_GAP + MEDIA_GAP
        }
    }
}

/// A poll under a message: a line of small print (kind, votes), an option
/// (its padding, the gap after it, the bar under a result), the "Vote"
/// button, and the space above the whole block.
const POLL_META_H: f32 = 18.0;
const POLL_OPTION_PAD: f32 = 3.0;
const POLL_OPTION_GAP: f32 = 2.0;
const POLL_BAR_H: f32 = 3.0;
const POLL_BUTTON_H: f32 = 28.0;
const POLL_GAP: f32 = 4.0;
/// The number or ✓ before an option, and the percentage after it.
const POLL_MARK_W: f32 = 28.0;
const POLL_PERCENT_W: f32 = 48.0;

/// The poll block is as wide as message text may be.
fn poll_width(body_width: f32, text_max_width: f32) -> f32 {
    body_width.min(text_max_width)
}

/// Text width of an option of `poll`, whose block is `width` wide.
fn poll_option_width(poll: &tg::Poll, width: f32) -> f32 {
    let side = if poll.show_results() { POLL_MARK_W + POLL_PERCENT_W } else { POLL_MARK_W };
    width - side
}

fn poll_option_height(poll: &tg::Poll, option: &tg::PollOption, width: f32) -> f32 {
    let lines = text_lines(&option.text, poll_option_width(poll, width)).max(1);
    let bar = if poll.show_results() { POLL_BAR_H } else { 0.0 };
    let who = poll_who(option).map_or(0, |who| text_lines(&who, poll_option_width(poll, width)).max(1));
    (lines + who) as f32 * LINE_H + 2.0 * POLL_OPTION_PAD + bar + POLL_OPTION_GAP
}

/// Who voted for `option`, once asked for (`:voters`).
fn poll_who(option: &tg::PollOption) -> Option<String> {
    let names = option.who.as_ref()?;
    if names.is_empty() {
        return Some("No one".into());
    }
    let mut who = names.join(", ");
    let more = usize::try_from(option.voters).unwrap_or(0).saturating_sub(names.len());
    if more > 0 {
        who.push_str(&format!(" and {} more", fmt_count(more as i32)));
    }
    Some(who)
}

fn poll_button_shown(poll: &tg::Poll) -> bool {
    poll.multiple() && poll.open() && !poll.voted()
}

/// A click on an option answers it.
fn poll_pickable(poll: &tg::Poll) -> bool {
    poll.open() && !poll.show_results()
}

/// A public poll tells who voted.
fn poll_names_voters(poll: &tg::Poll) -> bool {
    !poll.anonymous && poll.show_results() && poll.total_voters > 0
}

fn poll_explained(poll: &tg::Poll) -> Option<&str> {
    match &poll.kind {
        tg::PollKind::Quiz { explanation, .. } if poll.show_results() && !explanation.is_empty() => Some(explanation),
        _ => None,
    }
}

fn poll_height(poll: &tg::Poll, width: f32) -> f32 {
    let question = text_lines(&poll.question, width).max(1) as f32 * LINE_H;
    let options: f32 = poll.options.iter().map(|o| poll_option_height(poll, o, width)).sum();
    let button = if poll_button_shown(poll) { POLL_BUTTON_H + POLL_OPTION_GAP } else { 0.0 };
    let explanation = poll_explained(poll).map_or(0.0, |e| text_lines(e, width).max(1) as f32 * LINE_H);
    // The kind line, the footer, and the gaps the column puts between parts.
    POLL_GAP + question + POLL_META_H + options + button + explanation + POLL_META_H
}

/// Link preview card: text size, its line height, the picture beside the
/// text, padding, and the description's line limit.
const PREVIEW_TEXT: f32 = 13.0;
const PREVIEW_LINE_H: f32 = PREVIEW_TEXT * 1.35;
const PREVIEW_THUMB: f32 = 56.0;
const PREVIEW_PAD: f32 = 8.0;
const PREVIEW_LINES: usize = 3;

/// Width of a preview card's text in a message `width` wide.
fn preview_text_width(preview: &Preview, width: f32) -> f32 {
    let thumb = if preview.photo.is_some() { PREVIEW_THUMB + PREVIEW_PAD } else { 0.0 };
    width - 20.0 - 2.0 * PREVIEW_PAD - thumb
}

/// The description cut to what the card shows.
fn preview_description(preview: &Preview, width: f32) -> String {
    let per_line = (preview_text_width(preview, width) / (PREVIEW_TEXT * 0.6)).max(10.0) as usize;
    let mut out = String::new();
    let mut lines = 0;
    for line in preview.description.lines().filter(|l| !l.trim().is_empty()) {
        let room = (PREVIEW_LINES - lines) * per_line;
        lines += display_width(line).max(1).div_ceil(per_line);
        if !out.is_empty() {
            out.push('\n');
        }
        if lines > PREVIEW_LINES {
            out.extend(line.chars().take(room.saturating_sub(1)));
            out.push('…');
            break;
        }
        out.push_str(line);
        if lines == PREVIEW_LINES {
            break;
        }
    }
    out
}

fn preview_height(preview: &Preview, width: f32) -> f32 {
    let per_line = (preview_text_width(preview, width) / (PREVIEW_TEXT * 0.6)).max(10.0) as usize;
    let description: usize = preview_description(preview, width)
        .lines()
        .map(|l| display_width(l).max(1).div_ceil(per_line))
        .sum();
    let lines = usize::from(!preview.site.is_empty()) + usize::from(!preview.title.is_empty()) + description;
    let text = lines as f32 * PREVIEW_LINE_H;
    let thumb = if preview.photo.is_some() { PREVIEW_THUMB } else { 0.0 };
    text.max(thumb) + 2.0 * PREVIEW_PAD + MEDIA_GAP
}

/// Emoji and CJK take about two columns of Latin text.
fn display_width(line: &str) -> usize {
    line.chars().map(|c| if (c as u32) < 0x2e80 { 1 } else { 2 }).sum()
}

pub fn text_max_width(app: &App) -> f32 {
    72.0 * app.message_ch
}

/// Estimate screen lines before the message has been laid out.
fn text_lines(text: &str, width: f32) -> usize {
    let per_line = (width / (TEXT * 0.6)).max(1.0) as usize;
    if text.is_empty() {
        0
    } else {
        text.split('\n').map(|l| display_width(l).max(1).div_ceil(per_line)).sum()
    }
}

/// The texts a message had before the one it has, while shown (`gh`).
fn earlier_versions(m: &Msg) -> &[Version] {
    match m.versions.split_last() {
        Some((last, earlier)) if last.text == m.text => earlier,
        _ => &m.versions,
    }
}

fn message_height(m: &Msg, width: f32, text_max_width: f32) -> f32 {
    let body_width = width - 2.0 * BUBBLE_PAD_X;
    // A poll shows its question in its own block.
    let lines = if m.poll.is_some() { 0 } else { text_lines(&m.text, body_width.min(text_max_width)) };
    let poll = m.poll.as_ref().map_or(0.0, |p| poll_height(p, poll_width(body_width, text_max_width)));
    let reply = if m.reply_to.is_some() { REPLY_H } else { 0.0 };
    let reply = reply + if m.forward.is_some() { FORWARD_H } else { 0.0 };
    let per_row = (body_width / REACTION_W).max(1.0) as usize;
    // Rows of chips, the padding above them and the column spacing.
    let rows = m.reactions.len().div_ceil(per_row);
    let reactions = if rows == 0 { 0.0 } else { rows as f32 * REACTIONS_H + 2.0 };
    let preview = m.preview.as_ref().map_or(0.0, |p| preview_height(p, width));
    let comments = if m.comments.is_some() { COMMENTS_H } else { 0.0 };
    let version_width = (body_width - VERSION_INDENT).min(text_max_width);
    let versions: f32 = earlier_versions(m)
        .iter()
        .map(|v| VERSION_HEAD_H + text_lines(&v.text, version_width).max(1) as f32 * LINE_H + VERSION_GAP)
        .sum();
    16.0 + 18.0 + reply + media_block_height(&m.media, width) + lines as f32 * LINE_H + poll + versions + preview + reactions
        + comments
        + bot_rows_height(inline_bot_rows(m).len())
        + MSG_SPACING
}

fn local_day(unix: i32) -> Option<chrono::NaiveDate> {
    Some(DateTime::from_timestamp(i64::from(unix), 0)?.with_timezone(&Local).date_naive())
}

/// The message is the first one of its day among the loaded ones.
pub fn starts_day(msgs: &[Msg], i: usize) -> bool {
    match i.checked_sub(1).and_then(|p| msgs.get(p)) {
        Some(prev) => local_day(prev.date) != local_day(msgs[i].date),
        None => true,
    }
}

/// The message is separated from the previous one by a line: every channel
/// post, and messages after an hour of silence. A new day has its date instead.
pub fn starts_block(msgs: &[Msg], i: usize) -> bool {
    let Some(prev) = i.checked_sub(1).and_then(|p| msgs.get(p)) else {
        return false;
    };
    let m = &msgs[i];
    !starts_day(msgs, i) && (m.sender == Sender::Chat(m.chat_id) || m.date - prev.date > BLOCK_GAP)
}

/// Height of message `i` in the list, with its date separator or line.
pub fn item_height(msgs: &[Msg], i: usize, width: f32, text_max_width: f32) -> f32 {
    let separator = if starts_day(msgs, i) {
        DAY_H
    } else if starts_block(msgs, i) {
        BLOCK_H
    } else {
        0.0
    };
    message_height(&msgs[i], width, text_max_width) + separator
}

/// "Today", "Yesterday", "Monday, 13 October", "2 March 2024".
pub fn fmt_day(unix: i32) -> String {
    let Some(day) = local_day(unix) else {
        return String::new();
    };
    let today = Local::now().date_naive();
    let days_ago = (today - day).num_days();
    match days_ago {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        2..=6 => day.format("%A, %-d %B").to_string(),
        _ if day.format("%Y").to_string() == today.format("%Y").to_string() => day.format("%-d %B").to_string(),
        _ => day.format("%-d %B %Y").to_string(),
    }
}

fn day_separator<'a>(unix: i32) -> Element<'a, Message> {
    container(
        container(
            text(fmt_day(unix))
                .size(12)
                .style(|t: &Theme| text::Style { color: Some(t.palette().text.scale_alpha(0.85)) }),
        )
            .padding([2.0, 10.0])
            .style(|t: &Theme| container::Style {
                background: Some(t.extended_palette().background.weak.color.into()),
                border: iced::border::rounded(10.0),
                ..Default::default()
            }),
    )
    .width(Length::Fill)
    .height(DAY_H - MSG_SPACING)
    .align_x(Alignment::Center)
    .align_y(Alignment::Center)
    .into()
}

fn block_separator<'a>() -> Element<'a, Message> {
    container(rule::horizontal(1).style(|t: &Theme| rule::Style {
        color: t.extended_palette().background.strong.color,
        ..rule::default(t)
    }))
    .width(Length::Fill)
    .height(BLOCK_H - MSG_SPACING)
    .padding([0.0, 24.0])
    .align_y(Alignment::Center)
    .into()
}

/// A message of the list, below its date separator when it starts a day
/// (or a line when it starts a block).
fn list_item<'a>(app: &'a App, msgs: &'a [Msg], i: usize, selected: bool, width: f32) -> Element<'a, Message> {
    let message = message_view(app, &msgs[i], selected, width, starts_run(msgs, i));
    if starts_day(msgs, i) {
        column![day_separator(msgs[i].date), message].spacing(MSG_SPACING).into()
    } else if starts_block(msgs, i) {
        column![block_separator(), message].spacing(MSG_SPACING).into()
    } else {
        message
    }
}

pub fn view(app: &App, _window: iced::window::Id) -> Element<'_, Message> {
    let body: Element<_> = if app.auth != Auth::Ready {
        auth_screen(app)
    } else if let Some(gallery) = &app.profile_gallery {
        profile_gallery(app, gallery)
    } else if let Some(open) = &app.settings {
        // A call still has to be answered.
        column(call_bar(app)).push(settings::settings_view(app, open)).into()
    } else if let Some(viewer) = media_viewer(app).filter(|_| !app.viewer_side) {
        viewer
    } else {
        let main = row![
            // The folder strip's own background separates it from the list.
            folder_strip(app),
            chat_list(app),
            rule::vertical(1),
            chat_pane(app)
        ]
        .height(Length::Fill);
        match media_viewer(app) {
            Some(viewer) => main.push(rule::vertical(1)).push(side_viewer(app, viewer)).into(),
            None => main.into(),
        }
    };
    let body = match completion_popup(app) {
        Some(popup) => stack![body, popup].into(),
        None => body,
    };
    column![body, status_line(app)].into()
}

/// Most completions listed at once; Tab scrolls through the rest.
const COMPLETION_ROWS: usize = 10;
const COMPLETION_TEXT: f32 = 13.0;

/// What the `:` command typed may become, above the command line, the
/// one Tab put in highlighted. A click puts one in.
fn completion_popup(app: &App) -> Option<Element<'_, Message>> {
    let completion = app.completion.as_ref().filter(|_| app.mode == Mode::Command)?;
    let items = &completion.items;
    let selected = completion.selected;
    // A window of rows that keeps the selected one in view.
    let first = selected.map_or(0, |i| (i + 1).saturating_sub(COMPLETION_ROWS)).min(items.len().saturating_sub(COMPLETION_ROWS));
    let shown = &items[first..items.len().min(first + COMPLETION_ROWS)];
    // Wide enough for the widest of each column in this typeface.
    let per_char = app.message_ch / TEXT * COMPLETION_TEXT * 1.05;
    let width = |chars: usize| if chars == 0 { 0.0 } else { chars as f32 * per_char + 14.0 };
    let name_w = width(shown.iter().map(|i| i.text.chars().count()).max().unwrap_or(0));
    let args_w = width(shown.iter().map(|i| i.args.chars().count()).max().unwrap_or(0));
    let mut list = column![];
    for (offset, item) in shown.iter().enumerate() {
        let index = first + offset;
        let current = selected == Some(index);
        let mut line = row![
            text(&item.text)
                .size(COMPLETION_TEXT)
                .wrapping(Wrapping::None)
                .width(name_w)
                .style(move |t: &Theme| text::Style { color: current.then(|| t.palette().primary) })
        ];
        if args_w > 0.0 {
            line = line.push(text(&item.args).size(COMPLETION_TEXT).wrapping(Wrapping::None).width(args_w).style(muted_text));
        }
        if !item.about.is_empty() {
            line = line.push(emoji_text(&item.about).size(COMPLETION_TEXT).wrapping(Wrapping::None).style(muted_text));
        }
        let line = container(line).padding([3.0, 8.0]).width(Length::Fill).style(move |t: &Theme| container::Style {
            background: current.then(|| t.palette().primary.scale_alpha(0.18).into()),
            border: iced::border::rounded(3.0),
            ..Default::default()
        });
        list = list.push(mouse_area(line).on_press(Message::PickCompletion(index)).interaction(Interaction::Pointer));
    }
    if items.len() > COMPLETION_ROWS {
        let position = selected.map_or(String::new(), |i| format!("{}/", i + 1));
        list = list.push(container(text(format!("{position}{}", items.len())).size(12).style(muted_text)).padding([2.0, 8.0]));
    }
    let popup = container(list).padding(4).max_width(720).style(|t: &Theme| {
        let p = t.palette();
        container::Style {
            background: Some(p.background.into()),
            border: iced::border::rounded(6.0).color(p.text.scale_alpha(0.2)).width(1.0),
            shadow: iced::Shadow { color: Color::BLACK.scale_alpha(0.35), offset: Vector::new(0.0, 2.0), blur_radius: 12.0 },
            ..Default::default()
        }
    });
    Some(
        container(popup)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Start)
            .align_y(Alignment::End)
            .padding(iced::Padding { left: 6.0, bottom: 4.0, ..Default::default() })
            .into(),
    )
}

/// Secondary text: the text color, faded. Readable on the background and
/// on highlighted rows alike.
/// User text (messages, titles, previews) with its emoji in the color
/// emoji font, see `fonts::EMOJI`.
fn emoji_text<'a>(s: &str) -> text::Rich<'a, (), Message> {
    rich_text(emoji_spans(s).collect::<Vec<text::Span<'a, ()>>>())
}

fn emoji_spans<'a, L>(s: &str) -> impl Iterator<Item = text::Span<'a, L>> {
    fonts::emoji_runs(s)
        .into_iter()
        .map(|(run, emoji)| span(run.to_owned()).font_maybe(emoji.then_some(EMOJI)))
}

/// Bionic reading (`:bionic`): the words of `text` as byte offsets of their
/// start, the end of their head (the first letters, about two fifths of the
/// word, shown bold; the rest faded) and their end.
fn bionic_words(text: &str) -> Vec<(usize, usize, usize)> {
    let mut words = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        if !c.is_alphanumeric() {
            continue;
        }
        let mut word = vec![(start, c)];
        while let Some(&(i, c)) = chars.peek().filter(|(_, c)| c.is_alphanumeric()) {
            word.push((i, c));
            chars.next();
        }
        let bold = match word.len() {
            1..=3 => 1,
            4 => 2,
            n => (n * 2 + 2) / 5,
        };
        let (last, c) = word[word.len() - 1];
        let end = last + c.len_utf8();
        words.push((start, word.get(bold).map_or(end, |&(i, _)| i), end));
    }
    words
}

#[derive(Clone)]
enum TextClick {
    Url(String),
    Code(usize, usize),
    BotCommand(usize, usize),
    Spoiler,
    Timecode(usize),
}

/// A message's text with its formatting: links underlined in the theme's
/// color (clicking one opens it), bold, italic, code, and spoilers as solid
/// blocks until shown. In Read mode, the cursor and the Visual selection.
fn message_text<'a>(app: &App, m: &'a Msg) -> Element<'a, Message> {
    let palette = app.theme.palette();
    let hidden = app.hides(m);
    let reading = app.reading.as_ref().filter(|(id, _)| app.mode == Mode::Read && *id == m.id);
    let cursor = reading.map(|(_, input)| {
        let at = input.cursor();
        (at, at + m.text[at..].chars().next().map_or(0, char::len_utf8))
    });
    let selection = reading.and_then(|(_, input)| app.text_pending.selection(input)).map(|(start, end, _)| (start, end));
    let words = if app.bionic { bionic_words(&m.text) } else { Vec::new() };
    // Times that play what the message replies to, like links; the one
    // last played from (`t`/`T`) marked.
    let stamps = app.message_timecodes(m);
    let current_stamp = app.timecode.filter(|&(id, _)| id == m.id).map(|(_, i)| i);
    // Every place a link or a style starts or ends cuts the text into parts
    // shown alike.
    let mut cuts = vec![0, m.text.len()];
    cuts.extend(m.links.iter().flat_map(|l| [l.start, l.end]));
    cuts.extend(stamps.iter().flat_map(|c| [c.start, c.end]));
    cuts.extend(m.styles.iter().flat_map(|s| [s.start, s.end]));
    cuts.extend(words.iter().flat_map(|&(start, head, end)| [start, head, end]));
    cuts.extend(cursor.into_iter().chain(selection).flat_map(|(start, end)| [start, end]));
    cuts.retain(|&c| m.text.is_char_boundary(c));
    cuts.sort_unstable();
    cuts.dedup();
    let mut spans: Vec<text::Span<'a, TextClick>> = Vec::new();
    for part in cuts.windows(2) {
        let (start, end) = (part[0], part[1]);
        let shown = &m.text[start..end];
        let link = m.links.iter().find(|l| l.start <= start && end <= l.end);
        let stamp = link
            .is_none()
            .then(|| stamps.iter().position(|c| c.start <= start && end <= c.end))
            .flatten();
        let styled = |style| m.styles.iter().find(|s| {
            s.style == style && s.start <= start && end <= s.end
                && m.text.is_char_boundary(s.start) && m.text.is_char_boundary(s.end)
        });
        let has = |style| styled(style).is_some();
        if hidden && has(Style::Spoiler) {
            // Emoji keep their colors whatever the text color: blocks instead.
            let blank: String = fonts::emoji_runs(shown)
                .into_iter()
                .map(|(run, emoji)| if emoji { "█".repeat(run.chars().count()) } else { run.to_owned() })
                .collect();
            spans.push(
                span(blank)
                    .color(palette.text)
                    .background(palette.text)
                    .link(TextClick::Spoiler),
            );
            continue;
        }
        // Sorted and apart: the word that could hold this part is the first
        // one ending after its start. Code and links stay as they are, and
        // deleted messages wholly faded.
        let word = words
            .get(words.partition_point(|&(_, _, e)| e <= start))
            .filter(|&&(s, _, _)| s <= start && !has(Style::Code));
        let head = word.is_some_and(|&(_, h, _)| start < h);
        let tail = (word.is_some() && !head && link.is_none() && stamp.is_none() && !m.deleted).then(|| palette.text.scale_alpha(BIONIC_TAIL_ALPHA));
        let bold = has(Style::Bold) || head;
        let font = Font {
            weight: if bold { font::Weight::Bold } else { font::Weight::Normal },
            style: if has(Style::Italic) { font::Style::Italic } else { font::Style::Normal },
            ..if has(Style::Code) { Font::MONOSPACE } else { Font::DEFAULT }
        };
        let within = |range: Option<(usize, usize)>| range.is_some_and(|(a, b)| a <= start && end <= b);
        let code = if within(cursor) {
            Some(palette.primary.scale_alpha(READ_CURSOR_ALPHA))
        } else if within(selection) {
            Some(palette.primary.scale_alpha(SELECTION_ALPHA))
        } else if stamp.is_some() && stamp == current_stamp {
            Some(palette.primary.scale_alpha(SELECTION_ALPHA))
        } else {
            has(Style::Code).then(|| palette.text.scale_alpha(0.12))
        };
        let code_span = styled(Style::Code);
        let command = styled(Style::BotCommand).filter(|_| !m.deleted);
        for piece in emoji_spans(shown) {
            let mut piece = match piece.font {
                Some(_) => piece,
                None => piece.font(font),
            };
            piece = piece
                .underline(code_span.is_none() && (link.is_some() || stamp.is_some() || command.is_some()) || has(Style::Underline))
                .strikethrough(has(Style::Strike))
                .background_maybe(code)
                .color_maybe(tail);
            if let Some(code) = code_span {
                piece = piece.link(TextClick::Code(code.start, code.end));
            } else if let Some(link) = link {
                piece = piece.link(TextClick::Url(link.url.clone())).color(palette.primary);
            } else if let Some(i) = stamp {
                piece = piece.link(TextClick::Timecode(i)).color(palette.primary);
            } else if let Some(command) = command {
                piece = piece.link(TextClick::BotCommand(command.start, command.end)).color(palette.primary);
            }
            spans.push(piece);
        }
    }
    let deleted = m.deleted;
    let shown = rich_text(spans)
        .size(TEXT)
        .line_height(MSG_LINE_HEIGHT)
        .wrapping(Wrapping::WordOrGlyph)
        .style(move |t: &Theme| if deleted { muted_text(t) } else { text::Style::default() })
        .on_link_click(move |action| match action {
            TextClick::Url(url) => Message::OpenLink(url),
            TextClick::Code(start, end) => Message::CopyText(m.text[start..end].to_owned()),
            TextClick::BotCommand(start, end) => Message::SendBotCommand(m.chat_id, m.text[start..end].to_owned()),
            TextClick::Spoiler => Message::RevealSpoiler(m.id),
            TextClick::Timecode(index) => Message::PlayTimecode(m.id, index),
        });
    container(shown).max_width(text_max_width(app)).into()
}

pub fn muted(theme: &Theme) -> Color {
    theme.palette().text.scale_alpha(0.6)
}

fn muted_text(theme: &Theme) -> text::Style {
    text::Style { color: Some(muted(theme)) }
}

/// Keys and what they do, like `[("gf", "original"), ("Esc", "cancel")]`:
/// the keys italic in the theme's color, what they do dimmed after them.
fn key_spans(app: &App, keys: &[(&str, &str)]) -> Vec<text::Span<'static>> {
    let italic = Font { style: font::Style::Italic, ..Font::DEFAULT };
    let mut spans = Vec::new();
    for (i, &(key, what)) in keys.iter().enumerate() {
        if i > 0 {
            spans.push(span(KEY_GAP));
        }
        spans.push(span(key.to_owned()).color(app.theme.palette().primary).font(italic));
        if !what.is_empty() {
            spans.push(span(format!(" {what}")).color(muted(&app.theme)));
        }
    }
    spans
}

fn keys_text<'a>(app: &App, keys: &[(&str, &str)]) -> text::Rich<'a, (), Message> {
    rich_text(key_spans(app, keys))
}

/// Some words, then keys.
fn with_keys<'a>(app: &App, words: String, color: Color, keys: &[(&str, &str)]) -> text::Rich<'a, (), Message> {
    let mut spans = vec![span(words).color(color), span(KEY_GAP)];
    spans.extend(key_spans(app, keys));
    rich_text(spans)
}

fn primary_text(theme: &Theme) -> text::Style {
    text::Style { color: Some(theme.palette().primary) }
}

fn fmt_time(date: i32, short: bool) -> String {
    let Some(utc) = DateTime::from_timestamp(i64::from(date), 0) else {
        return String::new();
    };
    let local = utc.with_timezone(&Local);
    if local.date_naive() == Local::now().date_naive() {
        local.format(config::hm()).to_string()
    } else if short {
        local.format("%d.%m.%y").to_string()
    } else {
        local.format(&format!("%d.%m.%y {}", config::hm())).to_string()
    }
}

pub fn fmt_datetime(unix: i32) -> String {
    DateTime::from_timestamp(i64::from(unix), 0)
        .map(|d| d.with_timezone(&Local).format(&format!("%d.%m.%Y {}", config::hm())).to_string())
        .unwrap_or_default()
}

/// Full date for the hover tooltip: "Thursday, 16 October 2026, 19:42:07".
fn fmt_full_date(unix: impl Into<i64>) -> String {
    DateTime::from_timestamp(unix.into(), 0)
        .map(|d| d.with_timezone(&Local).format(&format!("%A, %-d %B %Y, {}", config::hms())).to_string())
        .unwrap_or_default()
}

/// "typing…" in a private chat, "Alice is typing…" or "Alice and 2 more
/// are typing…" in a group.
fn fmt_activity(app: &App, chat_id: i64) -> Option<String> {
    let acting = app.actions.get(&chat_id)?;
    let &(sender, label) = acting.first()?;
    if matches!(app.chats.get(&chat_id)?.kind, ChatKind::Private(_)) {
        return Some(format!("{label}…"));
    }
    let name = app.sender_name(sender);
    Some(match acting.len() {
        1 => format!("{name} is {label}…"),
        n => format!("{name} and {} more are {label}…", n - 1),
    })
}

pub fn fmt_presence(presence: Presence) -> String {
    match presence {
        Presence::Online => "online".into(),
        Presence::Offline(at) => {
            let Some(utc) = DateTime::from_timestamp(i64::from(at), 0) else {
                return String::new();
            };
            let local = utc.with_timezone(&Local);
            let today = Local::now().date_naive();
            if local.date_naive() == today {
                format!("last seen today at {}", local.format(config::hm()))
            } else if today.pred_opt() == Some(local.date_naive()) {
                format!("last seen yesterday at {}", local.format(config::hm()))
            } else {
                format!("last seen {}", local.format("%d.%m.%y"))
            }
        }
        Presence::Recently => "last seen recently".into(),
        Presence::LastWeek => "last seen within a week".into(),
        Presence::LastMonth => "last seen within a month".into(),
        Presence::Unknown => String::new(),
    }
}

/// Delivery mark of an outgoing message: sending, sent, read.
fn delivery_mark(app: &App, m: &Msg) -> Option<(&'static str, bool)> {
    if !m.outgoing || m.deleted {
        return None;
    }
    if m.sending {
        return Some(("🕓", false));
    }
    let read = app.chats.get(&m.chat_id).is_some_and(|c| c.read_outbox >= m.id);
    Some(if read { ("✓✓", true) } else { ("✓", false) })
}

fn mark_text<'a>(mark: Option<(&'static str, bool)>) -> Option<Element<'a, Message>> {
    let (mark, read) = mark?;
    Some(
        text(mark)
            .size(12)
            .style(move |t: &Theme| if read { primary_text(t) } else { muted_text(t) })
            .into(),
    )
}

fn fmt_secs(secs: f64) -> String {
    fmt_duration(secs.round() as i32)
}

fn badge<'a>(count: impl ToString) -> Element<'a, Message> {
    // Digits have no descenders and sit high in a normal line box: a tight
    // line and a pixel more room on top center them visually.
    let count = count.to_string();
    // Empty (a chat marked unread): a round dot.
    let width = if count.is_empty() { Length::Fixed(18.0) } else { Length::Shrink };
    container(text(count).size(11).line_height(1.0))
        .width(width)
        .height(18)
        .padding(iced::Padding { top: 1.0, right: 7.0, bottom: 0.0, left: 7.0 })
        .align_y(Alignment::Center)
        .style(|t: &Theme| {
            let p = t.extended_palette().primary.base;
            container::Style {
                background: Some(p.color.into()),
                text_color: Some(p.text),
                border: iced::border::rounded(9),
                ..Default::default()
            }
        })
        .into()
}

fn folder_strip(app: &App) -> Element<'_, Message> {
    let focused = app.focus == Focus::Folders;
    let items = app.folders.iter().enumerate().map(|(i, folder)| {
        let selected = i == app.folder;
        let unread = app.folder_unread.get(&folder.key).copied().unwrap_or(0);
        let label = column![
            text(folder.icon).size(22),
            container(text(&folder.name).size(11).wrapping(Wrapping::None))
                .width(Length::Fill)
                .align_x(Alignment::Center)
                .clip(true),
        ]
        .spacing(4)
        .align_x(Alignment::Center);
        let mut item = stack![
            container(label)
                .width(Length::Fill)
                .height(Length::Fill)
                .padding([6, 4])
                .align_x(Alignment::Center)
        ];
        // Like Telegram: the unread counter sits on the icon's corner.
        if unread > 0 {
            item = item.push(
                container(badge(if unread > 99 { "99+".to_owned() } else { unread.to_string() }))
                    .width(Length::Fill)
                    .padding([4, 6])
                    .align_x(Alignment::End),
            );
        }
        // In the corner, below the name: the name takes its whole line.
        let item = over(item, container(key_label(format!("{}gt", i + 1))).padding([2, 2]).into());
        mouse_area(
            container(item)
                .width(Length::Fill)
                .height(FOLDER_ROW_H)
                .clip(true)
                .style(move |t: &Theme| selection_style(t, selected, focused)),
        )
        .on_press(Message::ClickFolder(i))
        .interaction(Interaction::Pointer)
        .into()
    });

    let gear = column![text("⚙").size(20), key_label("g,")].spacing(2).align_x(Alignment::Center);
    let settings = mouse_area(container(gear).center_x(Length::Fill).padding([6, 0]))
        .on_press(Message::Settings(crate::app::settings::Event::Open(crate::app::settings::Tab::Profile)))
        .interaction(Interaction::Pointer);
    let folders = container(Column::with_children(items)).height(Length::Fill).clip(true);
    mouse_area(
        container(column![folders, settings])
            .width(FOLDER_W)
            .height(Length::Fill)
            .style(|t: &Theme| container::Style {
                background: Some(t.extended_palette().background.weakest.color.into()),
                ..Default::default()
            }),
    )
    .on_scroll(|delta| Message::Scroll(Pane::Folders, delta))
    .into()
}

fn chat_list(app: &App) -> Element<'_, Message> {
    let focused = app.focus == Focus::Chats;
    let folder = app.folders.get(app.folder).map_or("", |f| f.name.as_str());
    let title = if app.forward.is_some() {
        String::new()
    } else if app.filter.is_empty() {
        format!("{folder}  {}", fmt_count(app.list.len()))
    } else {
        let mut title = format!("/{}  {} chats", app.filter, fmt_count(app.list.len()));
        let hits = app.global.hits();
        if hits > 0 {
            title += &format!(" · {} messages", fmt_count(hits));
        }
        if app.global.loading {
            title += " · searching…";
        }
        title
    };
    let title: Element<_> = if app.forward.is_some() {
        let keys = [("Enter", "send"), ("i", "comment"), ("Esc", "cancel")];
        with_keys(app, "Forward to…".into(), app.theme.palette().primary, &keys).size(13).into()
    } else {
        text(title).size(13).style(muted_text).into()
    };
    let header = container(title)
    .height(HEADER_H)
    .padding([0, 12])
    .align_y(Alignment::Center);

    let chats = app
        .list
        .iter()
        .filter_map(|id| app.chats.get(id))
        .map(|chat| chat_row(app, chat, app.hit.is_none() && app.selected == Some(chat.id), focused));
    // Messages found by the filter, below the chats.
    let hits = (0..app.global.hits())
        .filter_map(|i| Some((i, app.global.hit(i)?)))
        .map(|(i, m)| hit_row(app, m, i, app.hit == Some(i), focused));
    let rows = chats.chain(hits).skip(app.chat_top).take(chat_rows(app.size));

    mouse_area(
        column![header, Column::with_children(rows)]
            .width(SIDEBAR_W)
            .height(Length::Fill),
    )
    .on_scroll(|delta| Message::Scroll(Pane::Chats, delta))
    .into()
}

const AVATAR_COLORS: [Color; 7] = [
    Color::from_rgb8(0xe1, 0x70, 0x76),
    Color::from_rgb8(0xf0, 0x9a, 0x5a),
    Color::from_rgb8(0xa6, 0x95, 0xe7),
    Color::from_rgb8(0x6c, 0xb8, 0x5a),
    Color::from_rgb8(0x4f, 0xb5, 0xb7),
    Color::from_rgb8(0x5a, 0x9c, 0xd6),
    Color::from_rgb8(0xe0, 0x6d, 0xa4),
];

fn initials(title: &str) -> String {
    title
        .split_whitespace()
        .filter_map(|w| w.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .flat_map(char::to_uppercase)
        .collect()
}

fn avatar<'a>(app: &'a App, chat: &'a Chat) -> Element<'a, Message> {
    avatar_image(app, chat.avatar(), chat.id, &chat.title, AVATAR)
}

/// Round photo, or colored initials while there is none.
fn avatar_image<'a>(app: &'a App, file: Option<i32>, id: i64, name: &str, size: f32) -> Element<'a, Message> {
    if let Some(handle) = file.and_then(|file| app.media.image(file)) {
        return image(handle.clone())
            .width(size)
            .height(size)
            .content_fit(ContentFit::Cover)
            .border_radius(size / 2.0)
            .into();
    }
    let color = AVATAR_COLORS[id.unsigned_abs() as usize % AVATAR_COLORS.len()];
    container(text(initials(name)).size(size * 0.36))
        .width(size)
        .height(size)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |_: &Theme| container::Style {
            background: Some(color.into()),
            text_color: Some(Color::WHITE),
            border: iced::border::rounded(size / 2.0),
            ..Default::default()
        })
        .into()
}

/// A message on the two preview lines of a row.
fn preview_of(m: &Msg, sender: Option<&str>) -> String {
    // Newlines would waste the two preview lines.
    let summary: String = m.summary().split_whitespace().collect::<Vec<_>>().join(" ");
    let line: String = summary.chars().take(200).collect();
    match sender {
        _ if m.outgoing => format!("You: {line}"),
        Some(name) if !name.is_empty() => format!("{name}: {line}"),
        _ => line,
    }
}

/// A chat not in your lists, found on the server.
fn chat_kind_label(chat: &Chat) -> &'static str {
    match chat.kind {
        ChatKind::Private(_) => "User",
        ChatKind::Group => "Group",
        ChatKind::Channel => "Channel",
    }
}

fn chat_row<'a>(app: &'a App, chat: &'a Chat, selected: bool, focused: bool) -> Element<'a, Message> {
    let time = chat.last.as_ref().map(|m| fmt_time(m.date, true)).unwrap_or_default();
    let mut preview = chat.last.as_ref().map(|m| preview_of(m, None)).unwrap_or_default();
    if !chat.listed() {
        preview = format!("{} · not in your chats   {preview}", chat_kind_label(chat));
    }

    // Text is clipped to its own column so it never runs under the time.
    let mut title_line = row![
        container(emoji_text(&chat.title).size(TEXT).wrapping(Wrapping::None))
            .width(Length::Fill)
            .clip(true),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    // Outside the clipped title, so a long name never hides it.
    if app.muted(chat) {
        title_line = title_line.push(text("🔕").size(12).font(EMOJI));
    }
    if let Some(mark) = mark_text(chat.last.as_ref().and_then(|m| delivery_mark(app, m))) {
        title_line = title_line.push(mark);
    }
    // Marked with `v` to forward to.
    if app.forward.is_some() && app.forward_marks.contains(&chat.id) {
        title_line = title_line.push(text("✓").size(15).style(primary_text));
    }
    let title_line = title_line.push(text(time).size(12).style(muted_text));
    let preview = emoji_text(&preview).style(muted_text);
    // Marked unread by hand: an empty badge, like Telegram.
    let badge = match chat.unread {
        0 if chat.marked => Some(badge("")),
        0 => None,
        n => Some(badge(fmt_count(n))),
    };
    list_row(avatar(app, chat), title_line, preview, badge, selected, focused, Message::ClickChat(chat.id))
}

/// A message found by the chat filter: its chat, when, and the message
/// itself (in the text color, unlike a chat's last message).
fn hit_row<'a>(app: &'a App, m: &'a Msg, i: usize, selected: bool, focused: bool) -> Element<'a, Message> {
    // TDLib knows the chat, but its update may come a moment later.
    let chat = app.chats.get(&m.chat_id);
    let title = chat.map_or("", |c| c.title.as_str());
    let title_line = row![
        container(emoji_text(title).size(TEXT).wrapping(Wrapping::None))
            .width(Length::Fill)
            .clip(true),
        text(fmt_time(m.date, true)).size(12).style(muted_text),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    let sender = chat.is_some_and(|c| c.kind == ChatKind::Group).then(|| app.sender_name(m.sender));
    let preview = emoji_text(&preview_of(m, sender));
    let avatar = avatar_image(app, chat.and_then(Chat::avatar), m.chat_id, title, AVATAR);
    list_row(avatar, title_line, preview, None, selected, focused, Message::ClickHit(i))
}

/// A row of the chat list: avatar, title line, two preview lines.
#[allow(clippy::too_many_arguments)]
fn list_row<'a>(
    avatar: Element<'a, Message>,
    title_line: Row<'a, Message>,
    preview: text::Rich<'a, (), Message>,
    badge: Option<Element<'a, Message>>,
    selected: bool,
    focused: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let mut preview_line = row![
        container(preview.size(13).wrapping(Wrapping::WordOrGlyph))
            .width(Length::Fill)
            .height(PREVIEW_H)
            .clip(true)
    ]
    .spacing(8);
    if let Some(badge) = badge {
        preview_line = preview_line.push(badge);
    }

    mouse_area(
        container(
            row![avatar, column![title_line, preview_line].spacing(4)]
                .spacing(10)
                .align_y(Alignment::Center),
        )
        .height(CHAT_ROW_H)
        .width(Length::Fill)
        .padding([7, 10])
        .clip(true)
        .style(move |t: &Theme| selection_style(t, selected, focused)),
    )
    .on_press(on_press)
    .interaction(Interaction::Pointer)
    .into()
}

/// Selected row: a strong tint of the accent color with a solid accent
/// outline when the pane has focus, so the active pane stands out; a
/// lighter tint and a thin, fainter outline otherwise, still plain to see
/// (the open chat and folder while the messages have the keys). The text
/// keeps the theme's own colors, so it stays readable either way.
fn selection_style(t: &Theme, selected: bool, focused: bool) -> container::Style {
    if !selected {
        return container::Style::default();
    }
    let accent = t.extended_palette().primary.base.color;
    let (tint, width, outline) = if focused { (0.42, 2, 1.0) } else { (0.2, 1, 0.6) };
    container::Style {
        background: Some(accent.scale_alpha(tint).into()),
        border: iced::border::width(width).color(accent.scale_alpha(outline)).rounded(4),
        ..Default::default()
    }
}

fn sidebar_selection_style(theme: &Theme, selected: bool, focused: bool) -> container::Style {
    let mut style = selection_style(theme, selected, focused);
    if !focused {
        style.border.width = 0.0;
    }
    style
}

/// The message under the cursor: a neutral lift with a solid accent
/// outline, so sender colors, times and ticks stay readable. Messages taken
/// in by visual mode only get the lift and a faint outline.
fn message_style(t: &Theme, selected: bool, visual: bool) -> container::Style {
    let mut style = container::Style::default();
    let p = t.extended_palette();
    if selected {
        style.background = Some(p.background.weak.color.scale_alpha(0.7).into());
        style.border = style.border.width(2).color(p.primary.base.color).rounded(4);
    } else if visual {
        style.background = Some(p.background.weak.color.scale_alpha(0.6).into());
        style.border = style.border.width(1).color(p.primary.base.color.scale_alpha(0.45));
    }
    style
}

fn sender_color(t: &Theme, sender: Sender) -> Color {
    let p = t.palette();
    let colors = [p.primary, p.success, p.warning, p.danger];
    let id = match sender {
        Sender::User(id) | Sender::Chat(id) => id,
    };
    colors[id.unsigned_abs() as usize % colors.len()]
}

/// A voice message from another chat keeps playing: what it is, its
/// progress, and a way back to it (click or `gv`).
fn player_bar(app: &App) -> Option<Element<'_, Message>> {
    let voice = app.playing_elsewhere()?;
    let chat = app.chats.get(&voice.chat_id).map_or("", |c| c.title.as_str());
    let sender = app.sender_name(voice.sender);
    let who = if sender == chat || chat.is_empty() { sender.to_owned() } else { format!("{sender} · {chat}") };
    let (icon, progress, time) = match &voice.audio {
        Some(audio) => {
            let total = audio.duration().map_or(0.0, |d| d.as_secs_f64()).max(0.001);
            let pos = audio.position().as_secs_f64();
            let icon = if audio.paused() { "▶" } else { "⏸" };
            (icon, (pos / total) as f32, format!("{} / {}", fmt_secs(pos), fmt_secs(total)))
        }
        None => ("…", 0.0, "loading…".to_owned()),
    };
    let button = |label: &'static str, key: &'static str, message: Message| {
        mouse_area(
            container(column![text(label).size(16).line_height(1.1).style(primary_text), key_label(key)].align_x(Alignment::Center))
                .width(40)
                .height(PLAYER_H)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
        )
        .on_press(message)
        .interaction(Interaction::Pointer)
    };
    let info = column![
        row![
            text(format!("{} {who}", playing_icon(voice))).size(13).wrapping(Wrapping::None).width(Length::Fill),
            with_keys(app, format!("{time}  {}", player::fmt_speed(app.speed())), muted(&app.theme), &[("gv", "")]).size(12),
        ]
        .spacing(8),
        progress_bar(0.0..=1.0, progress).girth(3),
    ]
    .spacing(5)
    .width(Length::Fill);
    let bar = row![
        button(icon, "Alt-p", Message::PauseVoice),
        mouse_area(info).on_press(Message::JumpPlaying).interaction(Interaction::Pointer),
        button("✕", "gS", Message::StopVoice),
    ]
    .spacing(10)
    .align_y(Alignment::Center);
    Some(
        column![
            container(bar)
                .height(PLAYER_H)
                .width(Length::Fill)
                .padding([0.0, MSG_PAD_X])
                .align_y(Alignment::Center)
                .clip(true),
            rule::horizontal(1),
        ]
        .into(),
    )
}

fn call_bar(app: &App) -> Option<Element<'_, Message>> {
    let call = app.call.as_ref()?;
    let name = app.call_name(call.user_id);
    let mut state = match call.phase {
        Phase::Ringing => "Incoming call".into(),
        Phase::Calling => "Calling…".into(),
        Phase::Connecting => "Connecting…".into(),
        Phase::Active => call::fmt_duration(call.duration()),
        Phase::Ending => "Ending…".into(),
    };
    if call.muted {
        state.push_str(" · mic off");
    }
    let button = |label: &'static str, key: &'static str, color: Color, emoji: bool, message: Message| {
        let label = text(label).size(16).line_height(1.1).color(color);
        let label = if emoji { label.font(EMOJI) } else { label };
        mouse_area(
            container(column![label, key_label(key)].align_x(Alignment::Center))
                .width(44)
                .height(PLAYER_H - 6.0)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .style(move |_| container::Style {
                    background: Some(color.scale_alpha(0.12).into()),
                    border: iced::border::rounded(8),
                    ..Default::default()
                }),
        )
        .on_press(message)
        .interaction(Interaction::Pointer)
    };
    let palette = app.theme.palette();
    let mut bar = row![].spacing(10).align_y(Alignment::Center);
    if call.phase == Phase::Ringing {
        bar = bar.push(button("✓", "Alt-a", palette.success, false, Message::CallAnswer));
    }
    let details = text(call.emojis.join(" ")).font(EMOJI).size(12).style(muted_text);
    let info = column![
        row![
            text("📞").size(13).font(EMOJI),
            text(name).size(13).wrapping(Wrapping::None).width(Length::Fill),
            text(state).size(12).style(muted_text),
        ].spacing(6),
        details,
    ].width(Length::Fill);
    bar = bar.push(mouse_area(info).on_press(Message::CallOpenChat(call.user_id)).interaction(Interaction::Pointer));
    if call.can_mute() {
        let icon = if call.muted { "🔇" } else { "🎤" };
        bar = bar.push(button(icon, "Alt-m", palette.primary, true, Message::CallMic));
    }
    if call.phase != Phase::Ending {
        bar = bar.push(button("✕", "Alt-x", palette.danger, false, Message::CallHangUp));
    }
    Some(column![
        container(bar)
            .height(PLAYER_H)
            .width(Length::Fill)
            .padding([0.0, MSG_PAD_X])
            .align_y(Alignment::Center)
            .clip(true),
        rule::horizontal(1),
    ].into())
}

fn chat_pane(app: &App) -> Element<'_, Message> {
    let bars = call_bar(app).into_iter().chain(player_bar(app));
    let pane = column(bars);
    let Some(open) = &app.open else {
        let hint = center(
            keys_text(app, &[("j/k", "move"), ("Enter", "open chat"), ("J/K", "folders"), (":help", "keys")]).size(14),
        );
        return pane.push(hint).into();
    };

    // Comments: under the channel's name and picture.
    let thread = open.thread.as_ref();
    let chat = app.chats.get(&thread.map_or(open.id, |t| t.channel));
    let title = chat.map_or("", |c| c.title.as_str());
    let title = match thread {
        Some(_) => format!("Comments · {title}"),
        None => title.to_owned(),
    };
    // Each a few words, keys after some.
    let mut details: Vec<(String, &[(&str, &str)])> = Vec::new();
    if let Some(presence) = app.presence(open.id).map(fmt_presence).filter(|p| !p.is_empty()) {
        details.push((presence, &[]));
    }
    if open.pins_only() {
        details.push(("pinned only".into(), &[("Enter/Esc", "to the chat")]));
    } else if let Some(tag) = &open.tag {
        details.push((format!("only {tag}"), &[("Esc", "all")]));
    }
    match (open.total, thread) {
        (Some(total), Some(_)) => details.push((format!("{} comments", fmt_count(total)), &[])),
        (Some(total), None) => details.push((format!("{} messages", fmt_count(total)), &[])),
        (None, _) => {}
    }
    if thread.is_none()
        && let Some(chat) = chat
        && let Some(count) = app.chat_member_count(chat)
    {
        let label = if chat.kind == ChatKind::Channel { "subscriber" } else { "member" };
        let suffix = if count == 1 { "" } else { "s" };
        details.push((format!("{} {label}{suffix}", fmt_count(count)), &[]));
    }
    let activity = fmt_activity(app, open.id);
    if let Some(activity) = &activity {
        details.push((activity.clone(), &[]));
    }
    if thread.is_some() {
        details.push((String::new(), &[("Esc", "back to the post")]));
    }
    if !open.at_latest {
        details.push(("viewing history".into(), &[("G", "latest")]));
    }
    let mut detail_spans = Vec::new();
    for (i, (words, keys)) in details.into_iter().enumerate() {
        if i > 0 {
            detail_spans.push(span(" · "));
        }
        if !words.is_empty() {
            detail_spans.push(span(words));
            if !keys.is_empty() {
                detail_spans.push(span(" "));
            }
        }
        detail_spans.extend(key_spans(app, keys));
    }
    let online = app.presence(open.id) == Some(Presence::Online) || activity.is_some();
    let header_avatar = match chat {
        Some(chat) => avatar_image(app, chat.avatar(), chat.id, &chat.title, HEADER_AVATAR),
        None => space::horizontal().width(HEADER_AVATAR).into(),
    };
    let header = container(mouse_area(
        row![
            header_avatar,
            column![
                emoji_text(&title).size(15).wrapping(Wrapping::None),
                rich_text(detail_spans)
                    .size(12)
                    .wrapping(Wrapping::None)
                    .style(move |t: &Theme| if online { primary_text(t) } else { muted_text(t) }),
            ]
            .spacing(1),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    ).on_press(Message::ShowProfile).interaction(Interaction::Pointer))
    .height(HEADER_H)
    .width(Length::Fill)
    .padding([0.0, MSG_PAD_X])
    .align_y(Alignment::Center)
    .clip(true);

    let selected = (app.focus == Focus::Messages).then_some(open.cursor);
    let messages: Element<_> = if open.msgs.is_empty() {
        center(text(if open.loading { "Loading…" } else { "No messages" }).size(14)).into()
    } else {
        message_list(app, open, selected)
    };

    let mut pane = pane.push(header).push(rule::horizontal(1));
    if let Some((index, pinned)) = open.shown_pin().filter(|_| !open.pins_only()) {
        pane = pane.push(pinned_bar(app, pinned, open.pins.len() - index, open.pins.len())).push(rule::horizontal(1));
    }
    let messages: Element<_> = mouse_area(messages)
        .on_scroll(|delta| Message::Scroll(Pane::Messages, delta))
        .into();
    // Scrolled up (or in old history): a way back down besides `G`.
    let scrolled_up = !open.at_latest || open.bottom + 1 < open.msgs.len() || open.shift >= 1.0;
    let messages: Element<_> = if scrolled_up {
        stack![messages, to_latest_button(app.focus)].into()
    } else {
        messages
    };
    let mut body = column![messages, rule::horizontal(1)].width(Length::Fill);
    if let Some(suggestions) = &app.sticker_suggestions
        && !suggestions.items.is_empty()
    {
        body = body.push(sticker_suggestions(app, suggestions)).push(rule::horizontal(1));
    }
    if let Some(controls) = bot_controls(app, open) {
        body = body.push(controls).push(rule::horizontal(1));
    }
    let body = body.push(compose(app)).height(Length::Fill);
    let body: Element<_> = match chat_sidebar(app, open) {
        Some(sidebar) => row![body, rule::vertical(1), sidebar].height(Length::Fill).into(),
        None => body.into(),
    };
    pane.push(body)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn chat_sidebar<'a>(app: &'a App, open: &'a OpenChat) -> Option<Element<'a, Message>> {
    let profile = app.profile_visible();
    let media = app.shared_panel();
    let panel: Element<'a, Message> = if let Some(panel) = media {
        shared::panel_view(app, panel)
    } else if profile {
        keyed_column([((open.id, app.person), profile_panel(app, open))]).height(Length::Fill).into()
    } else {
        let picker = app.emoji.as_ref()?;
        if picker.react.is_some() {
            return Some(emoji_panel(app, picker));
        }
        emoji_panel(app, picker)
    };

    let tab = |label, key, selected, focused, message| {
        let caption = column![
            text(label).size(13).line_height(1.0).wrapping(Wrapping::None),
            text(key).size(11).line_height(1.0).wrapping(Wrapping::None).style(muted_text),
        ]
        .spacing(2)
        .align_x(Alignment::Center);
        mouse_area(
            container(caption)
                .height(SIDEBAR_TABS_H)
                .center_x(Length::Fill)
                .align_y(Alignment::Center)
                .style(move |theme| sidebar_selection_style(theme, selected, focused))
                .clip(true),
        )
        .on_press(message)
        .interaction(Interaction::Pointer)
    };
    let mut tabs = row![].spacing(2);
    if app.can_write_message() {
        let focused = app.emoji.as_ref().is_some_and(|picker| picker.focused);
        tabs = tabs.push(tab("Emoji", "Alt-e", !profile, focused, Message::ShowEmoji));
    }
    tabs = tabs.push(tab("Profile", "Alt-i", profile && media.is_none(), app.profile_row.is_some(), Message::ShowProfile));
    tabs = tabs.push(tab("Media", "Alt-o", media.is_some(), media.is_some_and(|panel| panel.focused), Message::ShowShared));
    let width = (emoji_width(app.size, app.side_viewer()) - 1.0).max(0.0);
    Some(container(column![tabs, rule::horizontal(1), panel])
        .width(width)
        .height(Length::Fill)
        .clip(true)
        .into())
}

const PROFILE_SCROLL: &str = "profile-scroll";

fn profile_row_id(row: ProfileRow) -> Id {
    match row {
        ProfileRow::Photo => Id::new("profile-photo"),
        ProfileRow::Chat => Id::new("profile-chat"),
        ProfileRow::Field(label) => Id::from(format!("profile-field-{label}")),
    }
}

pub fn reveal_profile_row(row: ProfileRow) -> Task<Message> {
    operate(RevealProfileRow { row: profile_row_id(row), viewport: None, bounds: None })
}

struct RevealProfileRow {
    row: Id,
    viewport: Option<(Rectangle, f32)>,
    bounds: Option<Rectangle>,
}

impl Operation<Message> for RevealProfileRow {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<Message>)) {
        operate(self);
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if id == Some(&self.row) {
            self.bounds = Some(bounds);
        }
    }

    fn scrollable(&mut self, id: Option<&Id>, bounds: Rectangle, _: Rectangle, translation: Vector, _: &mut dyn Scrollable) {
        if id == Some(&Id::new(PROFILE_SCROLL)) {
            self.viewport = Some((bounds, translation.y));
        }
    }

    fn finish(&self) -> Outcome<Message> {
        let (Some(row), Some((viewport, scroll))) = (self.bounds, self.viewport) else {
            return Outcome::None;
        };
        let top = row.y - (viewport.y + scroll);
        let bottom = top + row.height - viewport.height;
        let y = if top < 0.0 || row.height > viewport.height { top } else { bottom.max(0.0) };
        if y.abs() < 1.0 {
            return Outcome::None;
        }
        Outcome::Chain(Box::new(scroll_operation::scroll_by(
            Id::new(PROFILE_SCROLL),
            scroll_operation::AbsoluteOffset { x: 0.0, y },
        )))
    }
}

pub fn profile_fields(app: &App) -> Vec<(&'static str, Result<String, &'static str>)> {
    let Some(open) = &app.open else { return Vec::new() };
    let Some(who) = app.profile_subject() else { return Vec::new() };
    let user = app.profile_user();
    // The group or channel, or the chat with the person if it is the open one.
    let chat = match who {
        Sender::Chat(id) => app.chats.get(&id),
        Sender::User(_) => app.chats.get(&open.id).filter(|_| app.person.is_none()),
    };
    let title = user
        .map(|user| user.name.as_str())
        .filter(|name| !name.is_empty())
        .or_else(|| chat.map(|chat| chat.title.as_str()))
        .unwrap_or("…");
    let me = user.filter(|_| app.profile_is_own());
    let mut fields = match me {
        // Empty ones too: they are there to be filled in.
        Some(user) => vec![("First name", Ok(user.first_name.clone())), ("Last name", Ok(user.last_name.clone()))],
        None => vec![("Name", Ok(title.to_owned()))],
    };
    let username = match who {
        Sender::User(_) => user.and_then(|user| user.username.as_deref()),
        Sender::Chat(id) => app.chat_username(id),
    };
    if let Some(username) = username {
        fields.push(("Username", Ok(format!("@{username}"))));
    }
    if let Some(phone) = user.map(|user| &user.phone).filter(|phone| !phone.is_empty()) {
        fields.push(("Phone", Ok(format!("+{}", phone.trim_start_matches('+')))));
    }
    if let Some(stars) = app.stars.filter(|_| me.is_some()) {
        fields.push(("Stars", Ok(fmt_count(stars))));
    }
    if let Some(user) = user.filter(|_| me.is_none()) {
        if user.deleted {
            fields.push(("Status", Ok("Deleted account".into())));
        } else if user.bot {
            fields.push(("Status", Ok("Bot".into())));
        } else if user.presence == Presence::Online {
            fields.push(("Status", Ok("Online".into())));
        } else {
            let last_seen = match user.presence {
                Presence::Offline(at) if at > 0 => Ok(fmt_datetime(at)),
                Presence::Recently => Ok("Recently".into()),
                Presence::LastWeek => Ok("Within a week".into()),
                Presence::LastMonth => Ok("Within a month".into()),
                _ => Err("Unavailable"),
            };
            if matches!(user.presence, Presence::Offline(at) if at > 0) {
                fields.push(("Status", Ok("Offline".into())));
            }
            fields.push(("Last seen", last_seen));
            if user.presence == Presence::Recently
                && let Sender::User(id) = who
                && let Some(at) = app.last_online_observation(id)
            {
                fields.push(("Last observed online", Ok(fmt_full_date(at))));
            }
        }
    }
    let profile = app.profile.as_ref();
    match profile.and_then(|profile| profile.details.as_ref()) {
        Some(Ok(details)) => {
            if me.is_some() || !details.description.trim().is_empty() {
                fields.push(("About", Ok(details.description.clone())));
            }
            if let Some(hours) = &details.hours
                && !hours.opening_hours.is_empty()
            {
                fields.push(("Business hours", Ok(business_hours(hours))));
            }
        }
        Some(Err(_)) => fields.push(("", Err("Profile details unavailable"))),
        None => fields.push(("", Err("Loading profile…"))),
    }
    let members = chat.and_then(|chat| Some((chat, app.chat_member_count(chat)?))).map(|(chat, count)| {
        let label = if chat.kind == ChatKind::Channel { "Subscribers" } else { "Members" };
        (label, Ok(fmt_count(count)))
    });
    if app.person.is_some() {
        fields.extend(members);
        return fields;
    }
    let history = profile.and_then(|profile| profile.history);
    let live_count = open.total.filter(|_| open.thread.is_none() && open.tag.is_none());
    let count = live_count.or(history.and_then(|(count, _)| count));
    let missing = if history.is_none() { "Loading…" } else { "Unavailable" };
    fields.push(("Messages", count.map(fmt_count).ok_or(missing)));
    fields.extend(members);
    let date = match history.and_then(|(_, first)| first) {
        Some(first) => Ok(fmt_datetime(first)),
        None if count == Some(0) => Err("No messages"),
        None => Err(missing),
    };
    fields.push(("First message", date));
    fields
}

fn profile_value<'a>(label: &'static str, value: &str) -> Element<'a, Message> {
    column![
        text(label).size(12).style(muted_text),
        emoji_text(value).size(14).wrapping(Wrapping::WordOrGlyph),
    ]
    .spacing(2)
    .into()
}

fn profile_item<'a>(app: &App, row: ProfileRow, content: Element<'a, Message>, press: Message) -> Element<'a, Message> {
    let selected = app.profile_row == Some(row);
    let field = container(content)
        .id(profile_row_id(row))
        .width(Length::Fill)
        .padding([5, 6])
        .style(move |theme| selection_style(theme, selected, true));
    mouse_area(field).on_press(press).interaction(Interaction::Pointer).into()
}

fn profile_panel<'a>(app: &'a App, open: &'a OpenChat) -> Element<'a, Message> {
    let (Some(chat), Some(who)) = (app.chats.get(&open.id), app.profile_subject()) else {
        return center(text("Loading profile…").size(13)).into();
    };
    let face = match app.person {
        Some(Sender::User(id) | Sender::Chat(id)) => avatar_image(app, app.sender_avatar(who), id, app.sender_name(who), 64.0),
        None => avatar_image(app, chat.avatar(), chat.id, &chat.title, 64.0),
    };
    let avatar = row![
        face,
        text("Profile photos").size(14),
    ].spacing(10).align_y(Alignment::Center);
    let photo = profile_item(app, ProfileRow::Photo, avatar.into(), Message::OpenProfilePhotos);
    let mut body = column![photo].spacing(3);
    if app.person.is_some() {
        let label = row![text("Open chat").size(14).style(primary_text), key_label("i")]
            .spacing(6)
            .align_y(Alignment::End);
        body = body.push(profile_item(app, ProfileRow::Chat, label.into(), Message::OpenPersonChat));
    }
    for (label, value) in profile_fields(app) {
        let field = match (label, value) {
            ("", Err(status)) => container(text(status).size(12).style(muted_text)).padding([5, 6]).into(),
            (label, Err(status)) => container(profile_value(label, status)).padding([5, 6]).into(),
            (label, Ok(value)) => {
                let content = match label {
                    "Name" => {
                        let mut name = row![emoji_text(&value).size(18).wrapping(Wrapping::WordOrGlyph)]
                            .spacing(6)
                            .align_y(Alignment::Center);
                        if let Some(id) = app.profile_user().and_then(tg::User::status_emoji)
                            && let Some(icon) = app.custom_emoji.get(&id).and_then(|sticker| custom_emoji_image(app, sticker))
                        {
                            name = name.push(image(icon).width(REACTION_EMOJI).height(REACTION_EMOJI));
                        }
                        name.into()
                    }
                    "Phone" => {
                        let tip = container(text(value).size(14)).padding([6, 8]).style(container::bordered_box);
                        tooltip(profile_value(label, "••• ••• ••••"), tip, tooltip::Position::FollowCursor).into()
                    }
                    _ if value.is_empty() => profile_value(label, "Not set"),
                    _ => profile_value(label, &value),
                };
                let row = ProfileRow::Field(label);
                let press = if app.own_row_editable(row) { Message::EditProfileRow(row) } else { Message::SelectProfileRow(row) };
                profile_item(app, row, content, press)
            }
        };
        body = body.push(field);
    }
    scrollable(container(body).padding(10).width(Length::Fill))
        .id(PROFILE_SCROLL)
        .height(Length::Fill)
        .into()
}

fn business_hours(hours: &tdlib_rs::types::BusinessOpeningHours) -> String {
    const DAY: i32 = 24 * 60;
    const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    let time = |minute| format!("{:02}:{:02}", minute / 60, minute % 60);
    let mut days: [Vec<(i32, i32)>; 7] = Default::default();
    for interval in &hours.opening_hours {
        let mut start = interval.start_minute.clamp(0, 7 * DAY);
        let end = interval.end_minute.clamp(0, 8 * DAY);
        while start < end {
            let day = start / DAY;
            let limit = end.min((day + 1) * DAY);
            days[day as usize % 7].push((start % DAY, limit - day * DAY));
            start = limit;
        }
    }
    let mut lines = Vec::new();
    if !hours.time_zone_id.is_empty() {
        lines.push(hours.time_zone_id.clone());
    }
    for (name, periods) in DAYS.into_iter().zip(&mut days) {
        periods.sort_unstable();
        let periods = periods.iter().map(|&(start, end)| format!("{}-{}", time(start), time(end)))
            .collect::<Vec<_>>().join(", ");
        lines.push(format!("{name} {}", if periods.is_empty() { "Closed" } else { &periods }));
    }
    lines.join("\n")
}

/// The messages on screen and a few beyond, placed to the pixel where the
/// list is scrolled to (or gliding through on the way there).
fn message_list<'a>(app: &'a App, open: &'a OpenChat, selected: Option<usize>) -> Element<'a, Message> {
    let (width, height) = app.viewport();
    let stack = open.stack(width, height, text_max_width(app));
    let y = open.drawn_at(&stack);
    let (bottom, shift) = stack.anchor(y);
    // Heights not laid out yet are estimates, too large as a rule: lay out
    // more above than they say fits, to be measured.
    let mut first = stack.visible(y).start.saturating_sub(3);
    while first > 0 && stack.top(first) > y - height * 1.5 {
        first -= 1;
    }
    let items = (first..=bottom)
        .map(|i| (open.msgs[i].id, open.known_height(i, width), list_item(app, &open.msgs, i, selected == Some(i), width)))
        .collect();
    Feed::new(items, bottom - first, shift, Message::Measured)
        .spacing(MSG_SPACING)
        .padding(iced::Padding { top: 0.0, right: MSG_PAD_X, bottom: LIST_BOTTOM, left: MSG_PAD_X })
        .into()
}

/// A message starts a run of messages from the same sender, which shows
/// the avatar (gaps of over 10 minutes and new days start a new run too).
fn starts_run(msgs: &[Msg], i: usize) -> bool {
    match i.checked_sub(1).and_then(|p| msgs.get(p)) {
        Some(prev) => {
            prev.sender != msgs[i].sender || msgs[i].date - prev.date > 600 || starts_day(msgs, i)
        }
        None => true,
    }
}

/// Round ↓ in the corner of the message list.
fn to_latest_button<'a>(focus: Focus) -> Element<'a, Message> {
    // `G` goes down the list that has the focus.
    let key = match focus {
        Focus::Messages => "G",
        Focus::Chats => "lG",
        Focus::Folders => "llG",
    };
    let button = mouse_area(
        container(column![text("↓").size(17).line_height(1.0), key_label(key)].align_x(Alignment::Center))
            .width(TO_LATEST)
            .height(TO_LATEST)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(|t: &Theme| {
                let p = t.extended_palette();
                container::Style {
                    background: Some(p.background.weak.color.into()),
                    text_color: Some(p.background.weak.text),
                    border: iced::border::rounded(TO_LATEST / 2.0).color(p.background.strong.color).width(1.0),
                    ..Default::default()
                }
            }),
    )
    .on_press(Message::ToLatest)
    .interaction(Interaction::Pointer);
    container(button)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::End)
        .align_y(Alignment::End)
        .padding(iced::Padding { right: MSG_PAD_X + 8.0, bottom: LIST_BOTTOM + 8.0, ..Default::default() })
        .into()
}

fn emoji_panel<'a>(app: &'a App, picker: &'a Picker) -> Element<'a, Message> {
    let width = emoji_width(app.size, app.side_viewer()) - 1.0;
    let cell_width = (width - 2.0 * EMOJI_PAD).max(0.0) / emoji::COLS as f32;
    let focused = picker.focused;
    let tabs = Row::with_children(emoji::TABS.iter().enumerate().map(|(i, (icon, _))| {
        let active = i == picker.tab && picker.query.is_empty();
        let icon = text(*icon).size(17).font(EMOJI);
        let tab: Element<_> = if focused && !picker.searching && let Some(digit) = b"1234567890".get(i) {
            row![icon, text(char::from(*digit)).size(9).style(primary_text)].align_y(Alignment::End).into()
        } else {
            icon.into()
        };
        mouse_area(
            container(tab)
                .width(cell_width * emoji::COLS as f32 / emoji::TABS.len() as f32)
                .height(EMOJI_TABS_H - 4.0)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .style(move |theme| sidebar_selection_style(theme, active, focused)),
        )
        .on_press(Message::EmojiTab(i))
        .interaction(Interaction::Pointer)
        .into()
    }));

    let tabs: Element<_> = if picker.react.is_some() {
        container(text("React to the message").size(13))
            .height(EMOJI_TABS_H - 4.0)
            .align_y(Alignment::Center)
            .into()
    } else {
        tabs.into()
    };

    let search = if !picker.focused {
        let key = if app.mode == Mode::Insert { "Ctrl-." } else { "ge" };
        keys_text(app, &[(key, "focus")])
    } else if picker.searching {
        rich_text([span(format!("/{}▏", picker.query)).color(muted(&app.theme))])
    } else if !picker.query.is_empty() {
        with_keys(app, format!("/{}", picker.query), muted(&app.theme), &[("Esc", "close")])
    } else if picker.react.is_some() {
        keys_text(app, &[("/", "search"), ("1–9/Enter", "react")])
    } else {
        keys_text(app, &[("/", "search"), ("Tab", "groups"), ("Enter", "insert")])
    };

    let items = picker.items(&app.recent_emoji);
    let rows = emoji_rows(app);
    let grid: Element<_> = if items.is_empty() {
        text(if picker.query.is_empty() { "Nothing here yet" } else { "No emoji found" })
            .size(13)
            .style(muted_text)
            .into()
    } else {
        Column::with_children(
            items
                .chunks(emoji::COLS)
                .enumerate()
                .skip(picker.top)
                .take(rows)
                .map(|(row_i, chunk)| {
                    Row::with_children(chunk.iter().enumerate().map(|(col, e)| {
                        let selected = picker.focused && row_i * emoji::COLS + col == picker.cursor;
                        mouse_area(
                            container(text(*e).size(22.0_f32.min(cell_width)).font(EMOJI))
                                .width(cell_width)
                                .height(EMOJI_CELL)
                                .align_x(Alignment::Center)
                                .align_y(Alignment::Center)
                                .style(move |t: &Theme| selection_style(t, selected, true)),
                        )
                        .on_press(Message::EmojiPick((*e).to_owned()))
                        .interaction(Interaction::Pointer)
                        .into()
                    }))
                    .into()
                }),
        )
        .into()
    };
    let name = if picker.focused {
        items.get(picker.cursor).map_or("", |e| emoji::name(e))
    } else {
        ""
    };

    mouse_area(
        container(
            column![
                tabs,
                container(search.size(12).wrapping(Wrapping::None))
                    .height(EMOJI_LINE_H)
                    .align_y(Alignment::Center)
                    .clip(true),
                container(grid).height(Length::Fill),
                container(text(name).size(12).style(muted_text).wrapping(Wrapping::None))
                    .height(EMOJI_LINE_H)
                    .align_y(Alignment::Center)
                    .clip(true),
            ]
            .spacing(0),
        )
        .width(width.max(0.0))
        .height(Length::Fill)
        .padding(EMOJI_PAD)
        .clip(true),
    )
    .on_scroll(|delta| Message::Scroll(Pane::Emoji, delta))
    .into()
}

/// The pinned message `number` (the oldest is 1) of `total`.
fn pinned_bar<'a>(app: &App, pinned: &'a Msg, number: usize, total: usize) -> Element<'a, Message> {
    let summary: String = pinned.summary().split_whitespace().collect::<Vec<_>>().join(" ");
    let summary: String = summary.chars().take(400).collect();
    let primary = app.theme.palette().primary;
    let (title, counter) = if total > 1 {
        let keys = [("gp", "go"), ("n/N", "older/newer"), ("gP", "all")];
        (with_keys(app, format!("Pinned message #{number}"), primary, &keys), format!("{number} / {total}"))
    } else {
        (with_keys(app, "Pinned message".into(), primary, &[("gp", "go")]), String::new())
    };
    mouse_area(
        container(
            row![
                text("📌").size(16),
                column![
                    title.size(11),
                    // Two lines at most, wrapped within the pane.
                    container(emoji_text(&summary).size(13).wrapping(Wrapping::WordOrGlyph).width(Length::Fill))
                        .width(Length::Fill)
                        .max_height(PINNED_TEXT_H)
                        .clip(true),
                ]
                .width(Length::Fill)
                .spacing(1),
                // Its own click: the list of them all.
                mouse_area(text(counter).size(12).style(muted_text))
                    .on_press(Message::ListPinned)
                    .interaction(Interaction::Pointer),
            ]
            .width(Length::Fill)
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .height(PINNED_H)
        .width(Length::Fill)
        .padding([0.0, MSG_PAD_X])
        .align_y(Alignment::Center)
        .clip(true),
    )
    .on_press(Message::JumpPinned)
    .interaction(Interaction::Pointer)
    .into()
}

fn placeholder<'a>(size: Size, label: &'a str, label_size: f32, radius: f32) -> Element<'a, Message> {
    container(text(label).size(label_size))
        .width(size.width)
        .height(size.height)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |t: &Theme| container::Style {
            background: Some(t.extended_palette().background.weak.color.into()),
            border: iced::border::rounded(radius),
            ..Default::default()
        })
        .into()
}

/// "Loading…", and why it stands still when a Telegram media server
/// answers with an error.
fn loading_label(loading: &str) -> String {
    match tg::media_trouble() {
        Some(trouble) => format!("{loading}\n{trouble}"),
        None => loading.to_owned(),
    }
}

fn video_file_label(app: &App, file: FileRef) -> Option<String> {
    let (size, transfer) = app.file_status(file);
    let Some(transfer) = transfer else { return (size > 0).then(|| fmt_size(size)) };
    let arrow = if transfer.upload { "↑" } else { "↓" };
    if size > 0 {
        let percent = 100.0 * transfer.done.clamp(0, size) as f64 / size as f64;
        Some(format!("{} · {arrow} {:.0}%", fmt_size(size), percent.floor()))
    } else {
        Some(format!("{arrow} {}", fmt_size(transfer.done.max(0))))
    }
}

/// Behind words written on a picture.
fn pill_style(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Color::from_rgba8(0, 0, 0, 0.6).into()),
        text_color: Some(Color::WHITE),
        border: iced::border::rounded(10),
        ..Default::default()
    }
}

/// Media sold for Stars: its blurred preview and the price.
fn locked_cell<'a>(media: &'a Media, size: Size, radius: f32) -> Element<'a, Message> {
    let Media::Locked { duration, mini, stars, .. } = media else {
        return placeholder(size, "", 14.0, radius);
    };
    let picture: Element<_> = match mini {
        Some(handle) => image(handle.clone())
            .width(size.width)
            .height(size.height)
            .content_fit(ContentFit::Cover)
            .border_radius(radius)
            .into(),
        None => placeholder(size, "", 14.0, radius),
    };
    let mut words = column![text(format!("★ {}", tg::stars::fmt_stars(*stars))).size(14)].align_x(Alignment::Center);
    if *duration > 0 {
        words = words.push(text(format!("▶ {}", fmt_duration(*duration))).size(12));
    }
    let label = container(words).padding([4, 12]).style(pill_style);
    stack![picture, container(label).center_x(size.width).center_y(size.height)].into()
}

/// Thumbnail, blurred mini-thumbnail or empty box, with playback and file details.
fn video_cell<'a>(app: &'a App, media: &'a Media, size: Size, radius: f32) -> Element<'a, Message> {
    let Media::Video { video, thumb, mini, duration, listened, .. } = media else {
        return placeholder(size, "", 14.0, radius);
    };
    let still = thumb.and_then(|file| app.media.image(file)).or(mini.as_ref());
    let picture: Element<_> = match still {
        Some(handle) => image(handle.clone())
            .width(size.width)
            .height(size.height)
            .content_fit(ContentFit::Cover)
            .border_radius(radius)
            .into(),
        None => placeholder(size, "", 14.0, radius),
    };
    let dot = if *listened { "" } else { "  ●" };
    let mut details = column![text(format!("▶ {}{dot}", fmt_duration(*duration))).size(12)];
    if let Some(size) = video_file_label(app, *video) {
        details = details.push(text(size).size(12).wrapping(Wrapping::None));
    }
    let label = container(details)
        .padding([2, 8])
        .style(pill_style);
    stack![
        picture,
        container(label)
            .width(size.width)
            .height(size.height)
            .padding(8)
            .align_x(if radius > 20.0 { Alignment::Center } else { Alignment::Start })
            .align_y(Alignment::End),
    ]
    .into()
}

/// Heights of the waveform's bars, 0 to 1: the loudest sample under each.
fn wave_levels(waveform: &[u8], bars: usize) -> Vec<f32> {
    let len = waveform.len();
    (0..bars)
        .map(|i| {
            let from = i * len / bars;
            let to = ((i + 1) * len / bars).clamp(from + 1, len.max(1));
            waveform.get(from..to).and_then(|s| s.iter().max()).map_or(0.0, |&v| f32::from(v.min(31)) / 31.0)
        })
        .collect()
}

/// Blue dot of a voice or round video message nobody has played yet.
fn unlistened_dot<'a>() -> Element<'a, Message> {
    text("●").size(9).style(primary_text).into()
}

/// Progress that can be dragged: of a music file (`target`), or of the
/// video in the viewer (`None`).
fn scrubber<'a>(app: &App, target: Option<(i64, usize)>, progress: f64, girth: f32) -> Element<'a, Message> {
    let value = match app.scrub {
        Some((t, fraction)) if t == target => fraction,
        _ => progress.clamp(0.0, 1.0),
    };
    slider(0.0..=1.0, value, move |f| Message::Scrub(target, f))
        .step(0.001)
        .on_release(Message::ScrubDone)
        .height(girth + 8.0)
        .style(move |t: &Theme, status| {
            let p = t.extended_palette();
            let handle = if status == slider::Status::Active { girth + 1.0 } else { girth + 3.0 };
            slider::Style {
                rail: slider::Rail {
                    backgrounds: (p.primary.base.color.into(), p.background.strong.color.into()),
                    width: girth,
                    border: iced::border::rounded(girth / 2.0),
                },
                handle: slider::Handle {
                    shape: slider::HandleShape::Circle { radius: handle },
                    background: p.primary.base.color.into(),
                    border_width: 0.0,
                    border_color: Color::TRANSPARENT,
                },
            }
        })
        .into()
}

/// The waveform of a voice message, played part in the theme's color up
/// to the exact position. A click or a drag plays from there.
struct Wave<'a> {
    msg_id: i64,
    item: usize,
    waveform: &'a [u8],
    progress: f32,
}

impl Wave<'_> {
    fn seek(&self, bounds: iced::Rectangle, cursor: iced::mouse::Cursor) -> Option<canvas::Action<Message>> {
        let x = cursor.position()?.x - bounds.x;
        let fraction = f64::from((x / bounds.width).clamp(0.0, 1.0));
        Some(canvas::Action::publish(Message::SeekVoice { msg_id: self.msg_id, item: self.item, fraction }).and_capture())
    }
}

impl canvas::Program<Message> for Wave<'_> {
    /// Whether the mouse is held down on the waveform.
    type State = bool;

    fn update(
        &self,
        dragging: &mut bool,
        event: &iced::Event,
        bounds: iced::Rectangle,
        cursor: iced::mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        use iced::mouse::{Button, Event as Mouse};
        match event {
            iced::Event::Mouse(Mouse::ButtonPressed(Button::Left)) if cursor.is_over(bounds) => {
                *dragging = true;
                self.seek(bounds, cursor)
            }
            iced::Event::Mouse(Mouse::CursorMoved { .. }) if *dragging => self.seek(bounds, cursor),
            iced::Event::Mouse(Mouse::ButtonReleased(Button::Left)) if *dragging => {
                *dragging = false;
                Some(canvas::Action::capture())
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _dragging: &bool,
        renderer: &iced::Renderer,
        theme: &Theme,
        bounds: iced::Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let h = bounds.height;
        let count = ((bounds.width + WAVE_STEP - WAVE_BAR) / WAVE_STEP).floor().max(1.0) as usize;
        let bars: Vec<canvas::Path> = wave_levels(self.waveform, count)
            .iter()
            .enumerate()
            .map(|(i, level)| {
                let bar_h = (level * h).max(WAVE_BAR);
                let top = iced::Point::new(i as f32 * WAVE_STEP, (h - bar_h) / 2.0);
                canvas::Path::rounded_rectangle(top, Size::new(WAVE_BAR, bar_h), (WAVE_BAR / 2.0).into())
            })
            .collect();
        for bar in &bars {
            frame.fill(bar, muted(theme).scale_alpha(0.7));
        }
        let played = self.progress.clamp(0.0, 1.0) * bounds.width;
        if played > 0.0 {
            let clip = iced::Rectangle::new(iced::Point::ORIGIN, Size::new(played, h));
            frame.with_clip(clip, |frame| {
                for bar in &bars {
                    frame.fill(bar, theme.palette().primary);
                }
            });
        }
        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        dragging: &bool,
        bounds: iced::Rectangle,
        cursor: iced::mouse::Cursor,
    ) -> iced::mouse::Interaction {
        if *dragging || cursor.is_over(bounds) {
            iced::mouse::Interaction::Pointer
        } else {
            iced::mouse::Interaction::default()
        }
    }
}

fn voice_view<'a>(
    app: &'a App,
    msg_id: i64,
    item: usize,
    duration: i32,
    waveform: &'a [u8],
    listened: bool,
) -> Element<'a, Message> {
    let playback = app.voice.as_ref().filter(|v| v.msg_id == msg_id);
    let (icon, progress, time) = match playback.map(|v| v.audio.as_ref()) {
        Some(Some(audio)) => {
            let total = audio.duration().map_or(f64::from(duration), |d| d.as_secs_f64()).max(0.001);
            let pos = audio.position().as_secs_f64();
            let icon = if audio.paused() { "▶" } else { "⏸" };
            (icon, pos / total, format!("{} / {}", fmt_secs(pos), fmt_secs(total)))
        }
        Some(None) => ("…", 0.0, "loading…".to_owned()),
        None => ("▶", 0.0, fmt_duration(duration)),
    };
    let wave = Wave { msg_id, item, waveform, progress: progress as f32 };
    let mut line = row![
        text(icon).size(16).style(primary_text),
        canvas(wave).width(WAVE_W).height(WAVE_H),
        text(time).size(12).style(muted_text),
    ]
    .spacing(10)
    .align_y(Alignment::Center);
    if !listened {
        line = line.push(unlistened_dot());
    }
    if playback.is_some() {
        line = line.push(text(player::fmt_speed(app.speed())).size(12).style(primary_text));
    }
    container(line).height(VOICE.height).align_y(Alignment::Center).into()
}

/// A music file. Album tracks share the message, so what plays is told by
/// the file.
fn audio_view<'a>(
    app: &'a App,
    (msg_id, item): (i64, usize),
    file: i32,
    media: &Media,
    duration: i32,
    width: f32,
) -> Element<'a, Message> {
    let playback = app.voice.as_ref().filter(|v| v.file_id == file);
    let (icon, progress, time) = match playback.map(|v| v.audio.as_ref()) {
        Some(Some(audio)) => {
            let total = audio.duration().map_or(f64::from(duration), |d| d.as_secs_f64()).max(0.001);
            let pos = audio.position().as_secs_f64();
            let icon = if audio.paused() { "▶" } else { "⏸" };
            let time = format!("{} / {}  {}", fmt_secs(pos), fmt_secs(total), player::fmt_speed(app.speed()));
            (icon, pos / total, time)
        }
        Some(None) => ("…", 0.0, "loading…".to_owned()),
        None if duration > 0 => ("▶", 0.0, fmt_duration(duration)),
        None => ("▶", 0.0, String::new()),
    };
    let name = media.track_name().unwrap_or_default();
    let info = column![
        text(format!("🎵 {name}")).size(14).wrapping(Wrapping::None),
        scrubber(app, Some((msg_id, item)), progress, 3.0),
        text(time).size(12).style(muted_text),
    ]
    .spacing(1)
    .width(Length::Fill)
    .clip(true);
    container(row![text(icon).size(18).style(primary_text), info].spacing(10).align_y(Alignment::Center))
        .width(width)
        .height(AUDIO.height)
        .align_y(Alignment::Center)
        .into()
}

/// A file: its name and size; how far its download is, or where it was
/// saved. Nothing is downloaded before Enter (or a click).
fn document_view<'a>(app: &'a App, file: i32, size: i64, name: &str, width: f32) -> Element<'a, Message> {
    let size = (size > 0).then(|| fmt_size(size));
    let state = match app.file_download(file) {
        Some(Download::Saving(Some(done))) => Some(format!("downloading {:.0}%", done * 100.0)),
        Some(Download::Saving(None)) => Some("downloading…".to_owned()),
        Some(Download::Saved(path)) => Some(format!("saved to {}", config::tilde(&path))),
        None => None,
    };
    let status = size.into_iter().chain(state).collect::<Vec<_>>().join(" · ");
    let icon = if matches!(app.file_download(file), Some(Download::Saved(_))) { "✓" } else { "⬇" };
    let info = column![
        text(format!("📄 {name}")).size(14).wrapping(Wrapping::None),
        text(status).size(12).style(muted_text).wrapping(Wrapping::None),
    ]
    .spacing(2)
    .width(Length::Fill)
    .clip(true);
    container(row![text(icon).size(18).style(primary_text), info].spacing(10).align_y(Alignment::Center))
        .width(width)
        .height(AUDIO.height)
        .align_y(Alignment::Center)
        .into()
}

fn media_cell<'a>(
    app: &'a App,
    msg_id: i64,
    item: usize,
    media: &'a Media,
    size: Size,
    album: bool,
    hidden: bool,
) -> Element<'a, Message> {
    let radius = match media {
        Media::Sticker { .. } => 0.0,
        Media::Video { round: true, .. } => size.width / 2.0,
        _ => 8.0,
    };
    let cell: Element<_> = match media {
        // Under a spoiler: painted over until shown.
        _ if hidden => container(text("Spoiler · Enter shows").size(13).style(|t: &Theme| text::Style {
            color: Some(t.palette().background),
        }))
        .width(size.width)
        .height(size.height)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |t: &Theme| container::Style {
            background: Some(t.palette().text.scale_alpha(0.85).into()),
            border: iced::border::rounded(radius),
            ..Default::default()
        })
        .into(),
        Media::Voice { duration, waveform, listened, .. } => {
            voice_view(app, msg_id, item, *duration, waveform, *listened)
        }
        Media::Audio { file, duration, .. } => audio_view(app, (msg_id, item), *file, media, *duration, size.width),
        Media::Document { file, size: bytes, name } => document_view(app, *file, *bytes, name, size.width),
        Media::Video { .. } => video_cell(app, media, size, radius),
        Media::Locked { .. } => locked_cell(media, size, radius),
        _ => match media.inline_file().and_then(|file| app.media.get(file)) {
            Some(Loaded::Image(handle)) => image(handle.clone())
                .width(size.width)
                .height(size.height)
                .content_fit(if album { ContentFit::Cover } else { ContentFit::Contain })
                .border_radius(radius)
                .into(),
            Some(Loaded::Frames(frames)) => image(frames.at(app.now.saturating_duration_since(app.clock)).clone())
                .width(size.width)
                .height(size.height)
                .into(),
            Some(Loaded::Video(video)) => crate::cover::cover_video(video, size),
            None => match media {
                Media::Sticker { emoji, .. } => placeholder(size, emoji, 48.0, radius),
                Media::Animation { .. } => placeholder(size, "GIF", 14.0, radius),
                _ => placeholder(size, "", 14.0, radius),
            },
        },
    };
    mouse_area(covered(app, cell, &Target::Media { msg_id, item }))
        .on_press(Message::ClickMedia { msg_id, item })
        .interaction(Interaction::Pointer)
        .into()
}

fn media_block<'a>(app: &'a App, m: &'a Msg, width: f32) -> Element<'a, Message> {
    let sizes = media_sizes(&m.media, width);
    let hidden = m.spoiler && app.hides(m);
    if m.media.len() == 1 {
        return media_cell(app, m.id, 0, &m.media[0], sizes[0], false, hidden);
    }
    let cols = if tracklist(&m.media) { 1 } else { album_layout(m.media.len(), width).0 };
    let cells: Vec<Element<_>> = m
        .media
        .iter()
        .zip(&sizes)
        .enumerate()
        .map(|(i, (media, size))| media_cell(app, m.id, i, media, *size, true, hidden))
        .collect();
    let mut rows = Vec::new();
    let mut cells = cells.into_iter();
    loop {
        let chunk: Vec<_> = cells.by_ref().take(cols).collect();
        if chunk.is_empty() {
            break;
        }
        rows.push(Row::with_children(chunk).spacing(ALBUM_GAP).into());
    }
    Column::with_children(rows).spacing(ALBUM_GAP).into()
}

/// The message `msg_id` replies to; the name in it opens the profile.
fn reply_quote<'a>(app: &'a App, msg_id: i64, reply_to: i64) -> Element<'a, Message> {
    let quoted = app
        .open
        .as_ref()
        .and_then(|o| o.position(reply_to).map(|i| &o.msgs[i]));
    let line = |label: &str| emoji_text(label).size(15).wrapping(Wrapping::None).style(muted_text);
    let label: Element<_> = match quoted {
        Some(q) => {
            let summary: String = q.summary().lines().next().unwrap_or("").chars().take(80).collect();
            let sender = q.sender;
            let name = line(&format!("↪ {}:", app.sender_name(sender)))
                .style(move |t: &Theme| text::Style { color: Some(sender_color(t, sender)) });
            row![
                mouse_area(name).on_press(Message::ShowReplyAuthor { msg_id, reply_to }).interaction(Interaction::Pointer),
                line(&summary),
            ]
            .spacing(4)
            .into()
        }
        None => line("↪ reply").into(),
    };
    container(label)
        .height(REPLY_H - 4.0)
        .padding([0, 10])
        .align_y(Alignment::Center)
        .clip(true)
        .style(|t: &Theme| container::Style {
            border: iced::Border {
                color: t.palette().primary,
                width: 0.0,
                radius: 3.into(),
            },
            background: Some(t.extended_palette().background.weak.color.into()),
            ..Default::default()
        })
        .into()
}

/// Keys that act on the message under the cursor, shown on its header.
fn message_keys<'a>(app: &App, m: &Msg) -> text::Rich<'a, (), Message> {
    // Only the channel's admins delete its posts.
    let read_only = app.read_only(m.chat_id);
    if app.selecting() {
        let mut keys = vec![("f", "forward"), ("y", "copy")];
        if !read_only {
            keys.push(("d", "delete"));
        }
        keys.push(("Esc", "cancel"));
        return with_keys(app, format!("{} selected", fmt_count(app.visual_len())), muted(&app.theme), &keys);
    }
    let channel = app.chats.get(&m.chat_id).is_some_and(|c| c.kind == ChatKind::Channel);
    let mut keys = Vec::new();
    if app.hides(m) {
        keys.push(("Enter", "spoiler"));
    }
    match m.links.len() {
        0 => {}
        1 => keys.push(("gx", "link")),
        _ => keys.push(("Ngx", "link #N")),
    }
    if !app.message_timecodes(m).is_empty() {
        keys.push(("t/T", "play from time"));
    }
    if m.forward.is_some() {
        keys.push(("gf", "original"));
    } else if m.reply_to.is_some() {
        keys.push(("gf", "reply"));
    }
    // Elsewhere it is the chat's own profile, which `gi` shows.
    if app.chats.get(&m.chat_id).is_some_and(|c| c.kind == ChatKind::Group) {
        keys.push(("gI", "author"));
        if m.reply_to.is_some() && m.forward.is_none() {
            keys.push(("gr", "replied to"));
        }
    }
    if m.forward.as_ref().is_some_and(|forward| forward.sender.is_some()) {
        keys.push(("gr", "original's author"));
    }
    if m.comments.is_some() {
        keys.push(("gc", "comments"));
    }
    if m.edited {
        keys.push(("gh", if m.versions.is_empty() { "how edited" } else { "hide edits" }));
    }
    if let Some(poll) = &m.poll {
        if poll.open() {
            keys.push(if poll.voted() { (":vote", "change") } else { ("Enter", "vote") });
        }
        if poll.voted() && poll.open() {
            keys.push((":vote", "retract"));
        }
        if !poll.anonymous && poll.show_results() && poll.total_voters > 0 {
            keys.push((":voters", "who voted"));
        }
        if m.outgoing && !poll.closed {
            keys.push((":stoppoll", "close"));
        }
    }
    match m.media.first() {
        Some(Media::Voice { .. } | Media::Audio { .. } | Media::Video { round: true, .. }) => keys.push(("Enter", "play")),
        Some(media) if media.viewable() => keys.push(("Enter", "open")),
        Some(Media::Locked { .. }) => keys.push(("Enter", "buy")),
        Some(Media::Document { .. }) if m.media.iter().any(|x| app.unsaved(x).is_some()) => keys.push(("Enter", "download")),
        _ => {}
    }
    if m.media.iter().any(|media| matches!(media, Media::Document { .. })) {
        keys.extend([("go", "open file"), ("gO", "show in folder")]);
    }
    if !m.deleted {
        if !channel || m.outgoing {
            keys.push(("r", "reply"));
        }
        keys.push(("R", "react"));
        if m.outgoing && m.media.is_empty() && m.poll.is_none() {
            keys.push(("e", "edit"));
        }
        keys.push(("f", "forward"));
        if let Some(word) = app.pin_word(m) {
            keys.push(("S", word));
        }
    }
    if !m.text.is_empty() {
        keys.push(("yy", "copy"));
        keys.push(("gy", "copy part"));
    }
    if !m.deleted && !read_only {
        keys.push(("dd", "delete"));
    }
    keys_text(app, &keys)
}

fn message_view<'a>(app: &'a App, m: &'a Msg, selected: bool, width: f32, show_avatar: bool) -> Element<'a, Message> {
    let sender = m.sender;
    let mut header = row![
        mouse_area(
            text(app.sender_name(sender))
                .size(13)
                .style(move |t: &Theme| text::Style { color: Some(sender_color(t, sender)) }),
        )
        .on_press(Message::ShowAuthor(m.id))
        .interaction(Interaction::Pointer),
        text(fmt_time(m.date, false)).size(12).style(muted_text),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    if let Some(author) = app.post_author(m) {
        header = header.push(text(author).size(12).style(muted_text).wrapping(Wrapping::None));
    }
    if m.edited {
        // Since when it says what it says, while its history is shown.
        let label = match m.versions.last() {
            Some(v) => format!("edited {}", fmt_time(v.at as i32, false)),
            None => "edited".to_owned(),
        };
        header = header.push(
            mouse_area(text(label).size(12).style(muted_text))
                .on_press(Message::ToggleVersions(m.id))
                .interaction(Interaction::Pointer),
        );
    }
    if app.sent_silently(m) {
        header = header.push(text("silent").size(12).style(muted_text));
    }
    if let Some(mark) = mark_text(delivery_mark(app, m)) {
        header = header.push(mark);
    }
    // Marked with `v`, like a chat marked to forward to.
    if app.is_marked(m.id) {
        header = header.push(text("✓").size(15).style(primary_text));
    }
    if m.deleted {
        header = header.push(
            text("🗑 deleted")
                .size(12)
                .style(|t: &Theme| text::Style { color: Some(t.palette().danger) }),
        );
    }
    if selected {
        header = header.push(space::horizontal()).push(
            message_keys(app, m).size(11).wrapping(Wrapping::None),
        );
    }

    let mut body = column![header].spacing(2);
    if let Some(forward) = &m.forward {
        let from = match forward.sender {
            Some(sender) if forward.name.is_empty() => app.sender_name(sender).to_owned(),
            Some(sender) => format!("{} ({})", app.sender_name(sender), forward.name),
            None => forward.name.clone(),
        };
        body = body.push(
            mouse_area(
                container(text(format!("Forwarded from {from}")).size(18).wrapping(Wrapping::None).style(primary_text))
                    .height(FORWARD_H - 2.0)
                    .align_y(Alignment::Center)
                    .clip(true),
            )
            .on_press(Message::ClickSource(m.id))
            .interaction(Interaction::Pointer),
        );
    }
    if let Some(reply_to) = m.reply_to {
        body = body.push(
            mouse_area(reply_quote(app, m.id, reply_to))
                .on_press(Message::ClickSource(m.id))
                .interaction(Interaction::Pointer),
        );
    }
    if !m.media.is_empty() {
        body = body.push(container(media_block(app, m, width)).padding([MEDIA_GAP / 2.0, 0.0]));
    }
    if let Some(poll) = &m.poll {
        body = body.push(poll_view(app, m.id, poll));
    } else if !m.text.is_empty() {
        body = body.push(message_text(app, m));
    }
    let earlier = earlier_versions(m);
    if !earlier.is_empty() {
        body = body.push(versions_view(app, earlier));
    }
    if let Some(preview) = &m.preview {
        body = body.push(preview_card(app, preview, width));
    }

    let buttons = inline_bot_rows(m);
    if !buttons.is_empty() {
        let keyboard = bot_button_rows(
            buttons,
            |index| code_label(app, &Target::Inline { msg_id: m.id, index }),
            |index| Message::InlineBotButton { chat_id: m.chat_id, id: m.id, index },
        );
        body = body.push(keyboard);
    }
    if !m.reactions.is_empty() {
        body = body.push(reactions_row(app, m));
    }
    if let Some(count) = m.comments {
        let label = match count {
            0 => "💬 Leave a comment".to_owned(),
            1 => "💬 1 comment".to_owned(),
            n => format!("💬 {} comments", fmt_count(n)),
        };
        body = body.push(
            mouse_area(
                container(row![text(label).size(13).style(primary_text)].push(code_label(app, &Target::Comments(m.id))).spacing(6).align_y(Alignment::End))
                    .height(COMMENTS_H - 2.0)
                    .align_y(Alignment::Center),
            )
            .on_press(Message::OpenComments(m.id))
            .interaction(Interaction::Pointer),
        );
    }

    let visual = app.in_visual(m.id) || app.is_marked(m.id);
    // While writing, the compose box is what stands out; the message
    // replied to or edited only keeps a faint outline.
    let typing = matches!(app.mode, Mode::Insert | Mode::Text);
    let (selected, visual) = (selected && !typing, visual || selected && typing);
    let bubble = container(body)
        .padding(iced::Padding { top: 6.0, bottom: 10.0, left: BUBBLE_PAD_X, right: BUBBLE_PAD_X })
        .width(Length::Fill)
        .style(move |t: &Theme| message_style(t, selected, visual));
    let channel = app.chats.get(&m.chat_id).is_some_and(|c| c.kind == ChatKind::Channel);
    let face: Element<_> = if show_avatar && !channel {
        let name = app.sender_name(sender);
        let id = match sender {
            Sender::User(id) | Sender::Chat(id) => id,
        };
        let face = mouse_area(avatar_image(app, app.sender_avatar(sender), id, name, MSG_AVATAR))
            .on_press(Message::ShowAuthor(m.id))
            .interaction(Interaction::Pointer);
        container(face).padding(iced::Padding { top: 4.0, ..Default::default() }).into()
    } else {
        space::horizontal().width(MSG_AVATAR).into()
    };
    let line = row![face, bubble].spacing(MSG_AVATAR_GAP);
    let tip = container(text(fmt_full_date(m.date)).size(12))
        .padding([4, 8])
        .style(container::bordered_box);
    tooltip(
        mouse_area(line).on_press(Message::SelectMsg(m.id)),
        tip,
        tooltip::Position::FollowCursor,
    )
    .into()
}

/// The question, what kind of poll it is, the options (to pick from, or
/// with their results) and the votes. Heights follow `poll_height`.
fn poll_view<'a>(app: &'a App, msg_id: i64, poll: &'a tg::Poll) -> Element<'a, Message> {
    let bold = Font { weight: font::Weight::Bold, ..Font::DEFAULT };
    let theme = &app.theme;
    let palette = theme.palette();
    let results = poll.show_results();
    let picks = app.poll_picks.get(&msg_id);
    let quiz = match &poll.kind {
        tg::PollKind::Quiz { correct, .. } => Some(*correct),
        tg::PollKind::Regular { .. } => None,
    };
    let mut kind = String::from(match (quiz.is_some(), poll.anonymous) {
        (true, _) => "Quiz",
        (false, true) => "Anonymous poll",
        (false, false) => "Public poll",
    });
    if poll.multiple() {
        kind.push_str(" · multiple answers");
    }
    if poll.closed {
        kind.push_str(" · closed");
    } else if poll.close_date > 0 {
        kind.push_str(&format!(" · closes {}", fmt_time(poll.close_date, false)));
    }
    let mut block = column![
        emoji_text(&poll.question).size(TEXT).line_height(MSG_LINE_HEIGHT).font(bold).wrapping(Wrapping::WordOrGlyph),
        container(text(kind).size(12).style(muted_text)).height(POLL_META_H).align_y(Alignment::Center),
    ];
    for (i, option) in poll.options.iter().enumerate() {
        let i32_index = i as i32;
        let correct = quiz == Some(i32_index);
        let wrong = quiz.is_some() && option.chosen && !correct;
        let picked = picks.is_some_and(|p| p.contains(&i32_index));
        let tint = move |t: &Theme| {
            let p = t.palette();
            if correct && (poll.closed || poll.voted()) {
                Some(p.success)
            } else if wrong {
                Some(p.danger)
            } else {
                None
            }
        };
        let body = emoji_text(&option.text)
            .size(TEXT)
            .line_height(MSG_LINE_HEIGHT)
            .wrapping(Wrapping::WordOrGlyph)
            .width(Length::Fill)
            .style(move |t: &Theme| text::Style { color: tint(t) });
        let mut line = row![].align_y(Alignment::Start);
        if results {
            let mark = if option.chosen { "✓" } else { "" };
            line = line
                .push(container(text(mark).size(TEXT).style(move |t: &Theme| text::Style { color: tint(t).or(Some(t.palette().primary)) })).width(POLL_MARK_W))
                .push(body)
                .push(
                    text(format!("{}%", option.percent))
                        .size(TEXT)
                        .width(POLL_PERCENT_W)
                        .align_x(Alignment::End)
                        .style(muted_text),
                );
        } else {
            let mark = if option.pending { "…".to_owned() } else { (i + 1).to_string() };
            let mark_color = if picked { palette.primary } else { muted(theme) };
            line = line.push(container(text(mark).size(TEXT).color(mark_color)).width(POLL_MARK_W)).push(body);
            if poll_pickable(poll) {
                line = line.push(code_label(app, &Target::PollOption { msg_id, index: i })).align_y(Alignment::End);
            }
        }
        let mut entry = column![container(line).padding([POLL_OPTION_PAD, 0.0])];
        if results {
            let share = option.percent.clamp(0, 100) as u16;
            let bar_color = move |t: &Theme| tint(t).unwrap_or(t.palette().primary).scale_alpha(0.45);
            let fill = container(space::horizontal())
                .width(Length::FillPortion(share.max(1)))
                .height(POLL_BAR_H)
                .style(move |t: &Theme| container::Style {
                    background: (share > 0).then(|| bar_color(t).into()),
                    border: iced::border::rounded(1.5),
                    ..Default::default()
                });
            let rest = space::horizontal().width(Length::FillPortion((100 - share).max(1)));
            entry = entry.push(row![fill, rest]);
        }
        if let Some(who) = poll_who(option) {
            entry = entry.push(
                container(emoji_text(&who).size(TEXT).line_height(MSG_LINE_HEIGHT).wrapping(Wrapping::WordOrGlyph).style(muted_text))
                    .padding(iced::Padding { left: POLL_MARK_W, right: POLL_PERCENT_W, ..Default::default() }),
            );
        }
        let entry: Element<_> = if !poll_pickable(poll) {
            entry.into()
        } else {
            let highlight = picked;
            mouse_area(container(entry).style(move |t: &Theme| container::Style {
                background: highlight.then(|| t.palette().primary.scale_alpha(0.12).into()),
                border: iced::border::rounded(4.0),
                ..Default::default()
            }))
            .on_press(Message::PollOption(msg_id, i))
            .interaction(Interaction::Pointer)
            .into()
        };
        block = block.push(container(entry).padding(iced::Padding { bottom: POLL_OPTION_GAP, ..Default::default() }));
    }
    if poll_button_shown(poll) {
        let ready = picks.is_some_and(|p| !p.is_empty());
        let label = text("Vote").size(14).style(move |t: &Theme| text::Style {
            color: Some(if ready { t.palette().primary } else { t.palette().text.scale_alpha(0.4) }),
        });
        let label = row![label].push(code_label(app, &Target::PollVote(msg_id))).spacing(8).align_y(Alignment::End);
        let button = container(label)
            .height(POLL_BUTTON_H)
            .padding([0.0, 14.0])
            .align_y(Alignment::Center)
            .style(move |t: &Theme| container::Style {
                border: iced::border::rounded(4.0)
                    .color(if ready { t.palette().primary } else { t.palette().text.scale_alpha(0.3) })
                    .width(1.0),
                ..Default::default()
            });
        let button: Element<_> = if ready {
            mouse_area(button).on_press(Message::PollVote(msg_id)).interaction(Interaction::Pointer).into()
        } else {
            button.into()
        };
        block = block.push(container(button).padding(iced::Padding { bottom: POLL_OPTION_GAP, ..Default::default() }));
    }
    if let Some(note) = poll_explained(poll) {
        block = block.push(emoji_text(note).size(TEXT).line_height(MSG_LINE_HEIGHT).wrapping(Wrapping::WordOrGlyph).style(muted_text));
    }
    let mut votes = match poll.total_voters {
        0 => "No votes yet".to_owned(),
        1 => "1 vote".to_owned(),
        n => format!("{} votes", fmt_count(n)),
    };
    // A public poll names its last voters, and the count shows them all.
    let public = poll_names_voters(poll);
    let all_shown = poll.options.iter().any(|o| o.who.is_some());
    if public && !all_shown && !poll.recent_voters.is_empty() {
        let names: Vec<&str> = poll.recent_voters.iter().map(|&s| app.sender_name(s)).collect();
        votes = format!("{votes} · {}", names.join(", "));
    }
    let votes = text(votes).size(12).wrapping(Wrapping::None).style(muted_text);
    let footer = container(row![votes].push(code_label(app, &Target::PollWho(msg_id))).spacing(6).align_y(Alignment::End))
        .height(POLL_META_H)
        .align_y(Alignment::Center)
        .clip(true);
    let footer: Element<_> = if public {
        mouse_area(footer).on_press(Message::PollWho(msg_id)).interaction(Interaction::Pointer).into()
    } else {
        footer.into()
    };
    block = block.push(footer);
    container(block)
        .max_width(text_max_width(app))
        .padding(iced::Padding { top: POLL_GAP, ..Default::default() })
        .into()
}

/// The texts an edited message had before, oldest first, each with when it
/// was written (`gh`).
fn versions_view<'a>(app: &App, earlier: &[Version]) -> Element<'a, Message> {
    let italic = Font { style: font::Style::Italic, ..Font::DEFAULT };
    let mut list = column![].spacing(VERSION_GAP);
    let max_width = text_max_width(app);
    for (i, v) in earlier.iter().enumerate() {
        let when = if i == 0 { "sent" } else { "edited" };
        let shown: Element<_> = if v.text.is_empty() {
            text("no text").size(TEXT).line_height(MSG_LINE_HEIGHT).font(italic).style(muted_text).into()
        } else {
            emoji_text(&v.text).size(TEXT).line_height(MSG_LINE_HEIGHT).wrapping(Wrapping::WordOrGlyph).style(muted_text).into()
        };
        list = list.push(column![
            text(format!("{when} {}", fmt_time(v.at as i32, false))).size(12).style(muted_text),
            container(shown).max_width(max_width),
        ]);
    }
    container(list).padding(iced::Padding { left: VERSION_INDENT, top: 2.0, ..Default::default() }).into()
}

/// Site, title, the start of the description and the picture of a link;
/// clicking it opens the link.
fn preview_card<'a>(app: &'a App, preview: &'a Preview, width: f32) -> Element<'a, Message> {
    let bold = Font { weight: font::Weight::Bold, ..Font::DEFAULT };
    let line = |s: &'a str| text(s).size(PREVIEW_TEXT).font(bold).wrapping(Wrapping::None);
    let mut lines = column![].width(Length::Fill);
    if !preview.site.is_empty() {
        lines = lines.push(line(&preview.site).style(primary_text));
    }
    if !preview.title.is_empty() {
        lines = lines.push(line(&preview.title));
    }
    let description = preview_description(preview, width);
    if !description.is_empty() {
        lines = lines.push(emoji_text(&description).size(PREVIEW_TEXT));
    }
    let mut card = row![lines].spacing(PREVIEW_PAD);
    if let Some(photo) = preview.photo {
        let picture: Element<_> = match app.media.image(photo.id) {
            Some(handle) => image(handle.clone())
                .width(PREVIEW_THUMB)
                .height(PREVIEW_THUMB)
                .content_fit(ContentFit::Cover)
                .border_radius(4.0)
                .into(),
            None => placeholder(Size::new(PREVIEW_THUMB, PREVIEW_THUMB), "", 12.0, 4.0),
        };
        card = card.push(picture);
    }
    let card = container(card)
        .padding(PREVIEW_PAD)
        .width(Length::Fill)
        .max_height(preview_height(preview, width) - MEDIA_GAP)
        .clip(true)
        .style(|t: &Theme| container::Style {
            background: Some(t.palette().primary.scale_alpha(0.08).into()),
            border: iced::border::rounded(6.0).color(t.palette().primary.scale_alpha(0.35)).width(1.0),
            ..Default::default()
        });
    container(
        mouse_area(card)
            .on_press(Message::OpenLink(preview.url.clone()))
            .interaction(Interaction::Pointer),
    )
    .padding(iced::Padding { top: MEDIA_GAP, ..Default::default() })
    .into()
}

/// Reaction chips; yours are highlighted, a click puts or takes back one.
fn reactions_row<'a>(app: &'a App, m: &'a Msg) -> Element<'a, Message> {
    let chips = m.reactions.iter().map(|r| {
        let chosen = r.chosen;
        let chip =
            container(
                row![reaction_emoji(app, &r.kind), text(fmt_count(r.count)).size(12)]
                    .spacing(4)
                    .align_y(Alignment::Center),
            )
            .height(REACTION_CHIP_H)
            .align_y(Alignment::Center)
            .padding([0.0, 8.0])
            .style(move |t: &Theme| {
                let p = t.extended_palette();
                let (background, border) = if chosen {
                    (p.primary.weak.color.scale_alpha(0.35), p.primary.base.color)
                } else {
                    (p.background.weak.color, Color::TRANSPARENT)
                };
                container::Style {
                    background: Some(background.into()),
                    border: iced::border::rounded(11.0).color(border).width(1.0),
                    ..Default::default()
                }
            });
        mouse_area(covered(app, chip, &Target::Reaction { msg_id: m.id, kind: r.kind.clone() }))
        .on_press(Message::ToggleReaction { msg_id: m.id, kind: r.kind.clone() })
        .interaction(Interaction::Pointer)
        .into()
    });
    container(Row::with_children(chips).spacing(6).wrap().vertical_spacing(4.0))
        .padding(iced::Padding { top: 4.0, ..Default::default() })
        .into()
}

/// A reaction's emoji; a custom one is its sticker once loaded, until then
/// the plain emoji it stands for.
fn reaction_emoji<'a>(app: &'a App, kind: &'a ReactionKind) -> Element<'a, Message> {
    let sticker = match kind {
        ReactionKind::Custom(id) => app.custom_emoji.get(id),
        _ => None,
    };
    if let Some(handle) = sticker.and_then(|sticker| custom_emoji_image(app, sticker)) {
        return image(handle).width(REACTION_EMOJI).height(REACTION_EMOJI).into();
    }
    let label = match sticker {
        Some(Media::Sticker { emoji, .. }) if !emoji.is_empty() => emoji,
        _ => kind.label(),
    };
    text(label).size(14).font(EMOJI).into()
}

fn custom_emoji_image(app: &App, sticker: &Media) -> Option<iced::widget::image::Handle> {
    match app.media.get(sticker.inline_file()?)? {
        Loaded::Image(handle) => Some(handle.clone()),
        Loaded::Frames(frames) => Some(frames.at(app.now.saturating_duration_since(app.clock)).clone()),
        _ => None,
    }
}

fn viewer_photo(app: &App, full: i32, preview: i32) -> Element<'_, Message> {
    match app.media.image(full).or_else(|| app.media.image(preview)) {
        Some(handle) => image(handle.clone())
            .content_fit(ContentFit::Contain)
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
        None => center(text(loading_label("Loading…")).size(14)).into(),
    }
}

fn viewer_frame(content: Element<'_, Message>) -> Element<'_, Message> {
    container(content)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(12)
        .style(|_: &Theme| container::Style {
            background: Some(Color::from_rgb8(0x0b, 0x0b, 0x0f).into()),
            text_color: Some(Color::WHITE),
            ..Default::default()
        })
        .into()
}

fn profile_gallery<'a>(app: &'a App, gallery: &ProfileGallery) -> Element<'a, Message> {
    let content = match gallery.photos.get(gallery.index) {
        Some(photo) => viewer_photo(app, photo.full, photo.preview),
        None => {
            let label = if gallery.loading {
                "Loading photos…"
            } else if gallery.error {
                "Photos unavailable"
            } else {
                "No profile photos"
            };
            center(text(label).size(14)).into()
        }
    };
    viewer_frame(content)
}

/// Full-screen photo or video, shown instead of the panes.
fn media_viewer(app: &App) -> Option<Element<'_, Message>> {
    let content: Element<_> = match app.viewer_media()? {
        Media::Photo { preview, full } => viewer_photo(app, full.id, preview.id),
        Media::Video { video: file, .. } => match app.video.as_ref().and_then(VideoPlayback::video) {
            // The player says it shrinks, so a column would lay it out
            // first, at the video's own height, at the top: in a filling
            // container it gets all the room left above the progress bar,
            // and draws the picture in the middle of it.
            Some(video) => column![
                container(
                    VideoPlayer::new(video)
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .content_fit(ContentFit::Contain),
                )
                .width(Length::Fill)
                .height(Length::Fill),
                video_progress(app, video, *file),
            ]
            .spacing(10)
            .into(),
            None => {
                let mut label = match app.video.as_ref().and_then(|v| v.error.as_deref()) {
                    Some(error) => error.to_owned(),
                    None => loading_label("Loading video…"),
                };
                if let Some(size) = video_file_label(app, *file) {
                    label.push('\n');
                    label.push_str(&size);
                }
                center(text(label).size(14).style(|_: &Theme| text::Style { color: Some(Color::WHITE) })).into()
            }
        },
        _ => return None,
    };
    Some(viewer_frame(content))
}

/// The viewer beside the chat: a click gives it the keys, a line on top
/// shows it has them.
fn side_viewer<'a>(app: &App, viewer: Element<'a, Message>) -> Element<'a, Message> {
    let focused = app.viewer_focused;
    let accent = container(space::horizontal())
        .width(Length::Fill)
        .height(2)
        .style(move |t: &Theme| container::Style {
            background: focused.then(|| t.palette().primary.into()),
            ..Default::default()
        });
    mouse_area(column![accent, viewer].width(side_width(app.size)).height(Length::Fill))
        .on_press(Message::FocusViewer)
        .into()
}

/// Under a video in the viewer: time played, progress, length and file size.
fn video_progress<'a>(app: &App, video: &iced_video_player::Video, file: FileRef) -> Element<'a, Message> {
    let total = video.duration().as_secs_f64();
    let pos = video.position().as_secs_f64().min(total);
    let detail = |label: String| {
        text(label).size(12).font(Font::MONOSPACE).wrapping(Wrapping::None).style(|_: &Theme| text::Style {
            color: Some(Color::from_rgb8(0xc8, 0xc8, 0xd0)),
        })
    };
    // While dragging, the time shown is where it goes.
    let pos = match app.scrub {
        Some((None, fraction)) => fraction * total,
        _ => pos,
    };
    let progress = if total > 0.0 { pos / total } else { 0.0 };
    let mut controls = row![detail(fmt_secs(pos)), scrubber(app, None, progress, 4.0), detail(fmt_secs(total))];
    if let Some(size) = video_file_label(app, file) {
        controls = controls.push(detail(size));
    }
    controls
        .spacing(10)
        .padding([0, 4])
        .align_y(Alignment::Center)
        .into()
}

/// How the cursor of a line editor shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Caret {
    Hidden,
    /// Typing: a bar between two letters.
    Bar,
    /// Text mode: a block over the letter under the cursor, like Vim.
    Block,
}

/// Line editor contents with its cursor, the text wrapped at `width`. The
/// cursor is drawn over the text instead of being a character in it, so it
/// takes no room: a `▏` glyph is a whole cell wide and left what looked like
/// a space after the cursor.
/// `selection`: the bytes of a Visual selection, and the tint behind them.
fn input_text<'a>(
    input: &Input,
    shown_caret: Caret,
    mask: bool,
    prefix: &str,
    width: f32,
    selection: Option<(usize, usize, Color)>,
) -> Element<'a, Message> {
    let (before, after) = input.split();
    let show = |s: &str| if mask { "•".repeat(s.chars().count()) } else { s.to_owned() };
    let before = format!("{prefix}{}", show(before));
    let content = format!("{before}{}", show(after));
    let shown = match selection {
        Some((start, end, tint)) if !mask => {
            let all = input.as_str();
            let mut spans: Vec<text::Span<'a, ()>> = emoji_spans(&format!("{prefix}{}", &all[..start])).collect();
            spans.extend(emoji_spans(&all[start..end]).map(|s| s.background(tint)));
            spans.extend(emoji_spans(&all[end..]));
            rich_text(spans)
        }
        _ => emoji_text(&content),
    }
    .size(TEXT);
    if shown_caret == Caret::Hidden {
        return shown.into();
    }
    let (x, y, height, letter) = caret(&content, before.len(), width);
    let (left, bar_width, alpha) = match shown_caret {
        Caret::Block => (x, if letter > 0.0 { letter } else { TEXT * 0.55 }, 0.45),
        _ => ((x - 1.0).max(0.0), 2.0, 1.0),
    };
    let bar = container(space::horizontal().width(bar_width).height(height))
        .style(move |t: &Theme| container::background(t.palette().primary.scale_alpha(alpha)));
    // The text's layer sets the size of the stack, and an empty text has
    // none: a full-width line keeps the cursor from being cut off.
    let base = row![space::vertical().width(0).height(height), shown].width(Length::Fill);
    stack![base, container(bar).padding(iced::Padding { top: y, left, ..Default::default() })].into()
}

/// `content` laid out like the compose text.
fn compose_paragraph(content: &str, width: f32) -> iced::advanced::graphics::text::Paragraph {
    use iced::advanced::graphics::text::Paragraph;
    use iced::advanced::text::{self as core_text, Paragraph as _};
    let spans: Vec<text::Span<'_, ()>> = emoji_spans(content).collect();
    Paragraph::with_spans(core_text::Text {
        content: spans.as_slice(),
        bounds: Size::new(width, f32::INFINITY),
        size: TEXT.into(),
        line_height: text::LineHeight::default(),
        font: Font::DEFAULT,
        align_x: core_text::Alignment::Default,
        align_y: iced::alignment::Vertical::Top,
        shaping: text::Shaping::Advanced,
        wrapping: Wrapping::Word,
    })
}

/// The advance used for `ch` also follows the generic sans-serif mapping.
pub fn measure_ch() -> f32 {
    compose_paragraph("0", f32::INFINITY).buffer().layout_runs().next()
        .and_then(|run| run.glyphs.first())
        .filter(|glyph| glyph.glyph_id != 0)
        .map(|glyph| glyph.w)
        .filter(|width| width.is_finite() && *width > 0.0)
        .unwrap_or(TEXT * 0.55)
}

/// The screen line (cosmic-text's layout run) the cursor at byte `at` is
/// on, its x there and the width of the letter under it (0 at the end of
/// a line).
fn caret_run(
    runs: &[iced::advanced::graphics::text::cosmic_text::LayoutRun<'_>],
    content: &str,
    at: usize,
) -> Option<(usize, f32, f32)> {
    // cosmic-text counts bytes from the start of each paragraph line.
    let line = content[..at].matches('\n').count();
    let offset = at - content[..at].rfind('\n').map_or(0, |i| i + 1);
    let mut last = None;
    for (i, run) in runs.iter().enumerate().filter(|(_, r)| r.line_i == line) {
        if let Some(glyph) = run.glyphs.iter().find(|g| g.start >= offset) {
            return Some((i, glyph.x, glyph.w));
        }
        last = Some((i, run.line_w, 0.0));
    }
    last
}

/// Where the cursor at byte `at` of `content` falls once it is laid out
/// like the compose text: x, top of its line, line height, and the width of
/// the letter under it (0 at the end of a line).
fn caret(content: &str, at: usize, width: f32) -> (f32, f32, f32, f32) {
    let paragraph = compose_paragraph(content, width);
    let runs: Vec<_> = paragraph.buffer().layout_runs().collect();
    let fallback = text::LineHeight::default().to_absolute(TEXT.into()).0;
    match caret_run(&runs, content, at) {
        Some((i, x, letter)) => (x, runs[i].line_top, runs[i].line_height, letter),
        None => (0.0, content[..at].matches('\n').count() as f32 * fallback, fallback, 0.0),
    }
}

/// The byte of `content` a screen line above or below the cursor at `at`,
/// as the compose box wraps it, as near its x as there is; `None` on the
/// first or last line.
pub fn compose_line_move(content: &str, at: usize, width: f32, down: bool) -> Option<usize> {
    let paragraph = compose_paragraph(content, width);
    let buffer = paragraph.buffer();
    let runs: Vec<_> = buffer.layout_runs().collect();
    let (current, x, _) = caret_run(&runs, content, at)?;
    let target = runs.get(if down { current + 1 } else { current.checked_sub(1)? })?;
    let hit = buffer.hit(x, target.line_top + target.line_height / 2.0)?;
    let line_start = content.split_inclusive('\n').take(hit.line).map(str::len).sum::<usize>();
    let to = (line_start + hit.index).min(content.len());
    (content.is_char_boundary(to) && to != at).then_some(to)
}

/// "📎 photo.png" or "📎 3 files: a.png, b.mp4, …"
fn attachments_label(paths: &[std::path::PathBuf]) -> String {
    let names: Vec<String> = paths
        .iter()
        .map(|p| p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned()))
        .collect();
    match names.len() {
        1 => format!("📎 {}", names[0]),
        n => format!("📎 {} files: {}", fmt_count(n), names.join(", ")),
    }
}

fn compose_banner(app: &App) -> Option<Element<'_, Message>> {
    if let Some(forward) = &app.forward {
        return Some(banner(app, format!("↪ Forward {}, the text goes first as a comment", forward.what)));
    }
    let attached = (!app.attachments.is_empty()).then(|| attachments_label(&app.attachments));
    let label = match app.compose {
        Compose::New => attached.clone()?,
        Compose::Reply(id) => {
            let quoted = app.open.as_ref().and_then(|o| o.position(id).map(|i| &o.msgs[i]));
            match quoted {
                Some(q) => {
                    let summary: String = q.summary().lines().next().unwrap_or("").chars().take(80).collect();
                    format!("↩ Reply to {}: {summary}", app.sender_name(q.sender))
                }
                None => "↩ Reply".to_owned(),
            }
        }
        Compose::Edit(_) => "✎ Editing message".to_owned(),
    };
    let label = match (app.compose, attached) {
        (Compose::Reply(_), Some(attached)) => format!("{attached}  ·  {label}"),
        _ => label,
    };
    Some(banner(app, label))
}

fn banner<'a>(app: &App, label: String) -> Element<'a, Message> {
    row![
        text(label).size(12).wrapping(Wrapping::None).style(primary_text).width(Length::Fill),
        keys_text(app, &[("Esc", "cancel")]).size(12),
    ]
    .height(BANNER_H)
    .align_y(Alignment::Center)
    .into()
}

pub fn has_banner(app: &App) -> bool {
    app.forward.is_some() || app.compose != Compose::New || !app.attachments.is_empty()
}

/// In place of the compose line in a channel you can't post in.
fn channel_bar(app: &App, chat: &Chat) -> Element<'static, Message> {
    let mute = if app.muted(chat) { "unmute" } else { "mute" };
    let leave = if app.membership(chat) == Some(Membership::Left) { "subscribe" } else { "unsubscribe" };
    let keys = [("m", mute), ("U", leave), ("gc", "comments")];
    container(with_keys(app, "Channel".into(), muted(&app.theme), &keys).size(TEXT))
        .padding([10.0, MSG_PAD_X])
        .width(Length::Fill)
        .height(20.0 + COMPOSE_LINE_H)
        .align_y(Alignment::Center)
        .into()
}

fn sticker_suggestions<'a>(app: &'a App, suggestions: &'a StickerSuggestions) -> Element<'a, Message> {
    let cells = Row::with_children(suggestions.items.iter().enumerate().filter_map(|(i, sticker)| {
        let Media::Sticker { file, emoji, .. } = sticker else {
            return None;
        };
        let handle = match app.media.get(file.id) {
            Some(Loaded::Image(handle)) => Some(handle),
            Some(Loaded::Frames(frames)) => Some(frames.at(app.now.saturating_duration_since(app.clock))),
            _ => None,
        };
        let preview: Element<_> = match handle {
            Some(handle) => image(handle.clone()).width(54).height(54).content_fit(ContentFit::Contain).into(),
            None => text(emoji).size(23).font(EMOJI).style(muted_text).into(),
        };
        let selected = suggestions.selected == Some(i);
        let cell = container(preview)
            .width(STICKER_SUGGESTION_CELL)
            .height(STICKER_SUGGESTION_CELL)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(move |t: &Theme| selection_style(t, selected, true));
        Some(mouse_area(covered(app, cell, &Target::Sticker { request: suggestions.request, file: file.id }))
        .on_press(Message::SendSuggestedSticker { request: suggestions.request, file: file.id })
        .interaction(Interaction::Pointer)
        .into())
    }));
    container(
        scrollable(cells)
            .id(STICKER_SUGGESTIONS_ID)
            .direction(Direction::Horizontal(Scrollbar::new().width(4).scroller_width(4).spacing(2)))
            .width(Length::Fill),
    )
    .padding([3.0, MSG_PAD_X])
    .width(Length::Fill)
    .height(STICKER_SUGGESTIONS_H)
    .into()
}

fn inline_bot_rows(m: &Msg) -> &[Vec<tg::BotButton>] {
    if m.deleted || m.scheduled { &[] } else { &m.bot_buttons }
}

fn bot_rows_height(rows: usize) -> f32 {
    rows as f32 * BOT_ROW_H + rows.saturating_sub(1) as f32 * BOT_ROW_GAP
}

fn bot_button<'a>(label: &str, key: Option<Element<'a, Message>>, action: Option<Message>) -> Element<'a, Message> {
    bot_button_content(emoji_text(label).size(13).wrapping(Wrapping::None), key, action)
}

/// The key goes to the bottom right corner, out of the way of the words.
fn bot_button_content<'a>(
    content: impl Into<Element<'a, Message>>,
    key: Option<Element<'a, Message>>,
    action: Option<Message>,
) -> Element<'a, Message> {
    let content = container(content).width(Length::Fill).height(Length::Fill).align_y(Alignment::Center).clip(true);
    // On a dark patch: the button's own color is too close to the key's.
    let key = key.map(|key| container(container(key).style(shared::key_pill)).padding(iced::Padding { bottom: 3.0, ..Default::default() }).into());
    button(cornered(content, key))
        .width(Length::Fill)
        .height(BOT_ROW_H)
        .padding(iced::Padding { left: 8.0, right: 3.0, ..Default::default() })
        .style(button::secondary)
        .on_press_maybe(action)
        .into()
}

fn bot_button_rows<'a>(
    rows: &[Vec<tg::BotButton>],
    key: impl Fn(usize) -> Option<Element<'a, Message>>,
    press: impl Fn(usize) -> Message,
) -> Column<'a, Message> {
    let mut index = 0;
    Column::with_children(rows.iter().map(|buttons| {
        Row::with_children(buttons.iter().map(|item| {
            let action = (!matches!(item.action, tg::BotAction::Unsupported)).then(|| press(index));
            let button = bot_button(&item.label, key(index), action);
            index += 1;
            button
        })).spacing(BOT_ROW_GAP).into()
    })).spacing(BOT_ROW_GAP).width(Length::Fill)
}

fn bot_panel_rows(app: &App, open: &OpenChat) -> usize {
    // Grown while a code is being typed: as many as can be.
    let most = if app.panel_grown() { (app.size.height * 0.4 / (BOT_ROW_H + BOT_ROW_GAP)) as usize } else { 0 };
    bot_panel_all_rows(app, open).min(most.max(BOT_VISIBLE_ROWS))
}

/// With those that are seen only by scrolling.
fn bot_panel_all_rows(app: &App, open: &OpenChat) -> usize {
    if let Some(search) = &open.inline_search {
        search.page.as_ref().map_or(1, |page| page.results.len().max(1))
    } else if open.bot_menu_open {
        open.bot_commands().len()
    } else if let Some((_, keyboard)) = app.bot_keyboard().filter(|_| app.shows_bot_keyboard()) {
        keyboard.rows.len()
    } else {
        0
    }
}

pub fn bot_controls_height(app: &App) -> f32 {
    let Some(open) = &app.open else {
        return 0.0;
    };
    let bot = app.open_bot().is_some()
        && (app.shows_bot_start() || !open.bot_commands().is_empty() || app.chat_app().is_some());
    if open.inline_search.is_none() && !bot && app.bot_keyboard().is_none() {
        return 0.0;
    }
    let rows = bot_panel_rows(app, open);
    (if rows == 0 { BOT_ROW_H } else { BOT_ROW_H + BOT_ROW_GAP + bot_rows_height(rows) })
        + 2.0 * BOT_ROW_GAP + 1.0
}

fn bot_panel_note(label: &str) -> Column<'_, Message> {
    column![container(text(label).size(13)).height(BOT_ROW_H).align_y(Alignment::Center)]
}

fn bot_controls<'a>(app: &'a App, open: &'a OpenChat) -> Option<Element<'a, Message>> {
    if bot_controls_height(app) == 0.0 {
        return None;
    }
    let keyboard = app.bot_keyboard();
    let mut controls = row![].spacing(BOT_ROW_GAP);
    if let Some(search) = &open.inline_search {
        if search.page.as_ref().is_some_and(|page| !page.next_offset.is_empty()) {
            controls = controls.push(bot_button("Next results", Some(key_label("gn")), (!search.busy).then_some(Message::InlineNext)));
        }
        controls = controls.push(bot_button("Close inline results", Some(key_label("gq")), Some(Message::CloseInline)));
    } else {
        if app.open_bot().is_some() {
            if app.shows_bot_start() {
                let action = (!open.bot_starting).then_some(Message::StartBot);
                controls = controls.push(bot_button(if open.bot_starting { "Starting…" } else { "Start bot" }, Some(key_label("gs")), action));
            }
            if !open.bot_commands().is_empty() {
                let label = if open.bot_menu_open { "Hide commands" } else { "Bot commands" };
                controls = controls.push(bot_button(label, Some(key_label("g/")), Some(Message::ToggleBotMenu)));
            }
            if app.chat_app().is_some() {
                controls = controls.push(bot_button("Open app", Some(key_label("gA")), Some(Message::OpenChatApp)));
            }
        }
        if keyboard.is_some() {
            let label = if app.shows_bot_keyboard() { "Hide keyboard" } else { "Show keyboard" };
            controls = controls.push(bot_button(label, Some(key_label("gK")), Some(Message::ToggleBotKeyboard)));
        }
    }
    let mut body = column![controls].spacing(BOT_ROW_GAP);
    let rows = bot_panel_rows(app, open);
    if rows > 0 {
        let content = if let Some(search) = &open.inline_search {
            match &search.page {
                Some(page) if page.results.is_empty() => bot_panel_note("No inline results"),
                Some(page) => Column::with_children(page.results.iter().enumerate().map(|(index, item)| {
                    let preview = item.thumbnail.and_then(|id| app.media.get(id)).and_then(|item| match item {
                        Loaded::Image(handle) => Some(image(handle.clone()).width(24).height(24)),
                        _ => None,
                    });
                    let mut line = row![].spacing(8).align_y(Alignment::Center);
                    if let Some(preview) = preview {
                        line = line.push(preview);
                    }
                    line = line.push(emoji_text(&item.label).size(13).wrapping(Wrapping::None));
                    let action = (!search.busy).then_some(Message::SendInlineResult { query_id: page.query_id, index });
                    bot_button_content(line, code_label(app, &Target::Found { query_id: page.query_id, index }), action)
                })).spacing(BOT_ROW_GAP),
                None => bot_panel_note("Loading inline results…"),
            }
        } else if open.bot_menu_open {
            Column::with_children(open.bot_commands().iter().enumerate().map(|(index, command)| {
                let cmd = format!("/{}", command.command);
                bot_button(&format!("{cmd}  {}", command.description), code_label(app, &Target::Command(index)), Some(Message::SendBotCommand(open.id, cmd)))
            })).spacing(BOT_ROW_GAP)
        } else {
            let (id, keyboard) = keyboard?;
            bot_button_rows(
                &keyboard.rows,
                |index| code_label(app, &Target::Reply { id, index }),
                |index| Message::ReplyBotButton { chat_id: open.id, id, index },
            )
        };
        let page = open.inline_search.as_ref().and_then(|search| search.page.as_ref());
        let panel = scrollable(content)
            .id(codes::PANEL_ID)
            // Beside the buttons, not over the keys in their corners.
            .direction(Direction::Vertical(Scrollbar::new().width(4).scroller_width(4).spacing(4)))
            .height(bot_rows_height(rows)).width(Length::Fill);
        body = body.push(keyed_column([(page.map(|page| page.query_id), panel.into())]));
    }
    Some(container(body).padding([BOT_ROW_GAP, MSG_PAD_X]).width(Length::Fill).into())
}

fn compose(app: &App) -> Element<'_, Message> {
    if let Some(chat) = app.open.as_ref().filter(|o| app.read_only(o.id)).and_then(|o| app.chats.get(&o.id)) {
        return channel_bar(app, chat);
    }
    let caret = match app.mode {
        Mode::Insert => Caret::Bar,
        Mode::Text => Caret::Block,
        _ => Caret::Hidden,
    };
    let editing = caret != Caret::Hidden;
    let writable = app.can_write_message();
    let width = compose_text_width(app.size, app.right_sidebar(), app.side_viewer());
    let lines = compose_lines(app.input.as_str(), width).clamp(1, MAX_COMPOSE_LINES);
    let content: Element<_> = if app.input.is_empty() && !editing {
        let hint: &[_] = if app.forward.is_some() {
            &[("i", "add a comment"), ("Enter", "send")]
        } else if writable {
            &[("i", "write a message"), ("q", "record voice"), ("ga", "attach file"), ("ge", "emoji")]
        } else {
            &[("i", "write a message"), ("q", "record voice"), ("ga", "attach file")]
        };
        let price = app.open.as_ref().map_or(0, |open| open.extras.message_price);
        if price > 0 && app.forward.is_none() {
            let words = format!("{} a message", tg::stars::fmt_stars(price));
            with_keys(app, words, muted(&app.theme), hint).size(TEXT).into()
        } else {
            keys_text(app, hint).size(TEXT).into()
        }
    } else {
        // Longer than the box: scrolled to the cursor by the app.
        let tint = app.theme.palette().primary.scale_alpha(SELECTION_ALPHA);
        let selection = app
            .text_pending
            .selection(&app.input)
            .filter(|_| app.mode == Mode::Text)
            .map(|(start, end, _)| (start, end, tint));
        scrollable(input_text(&app.input, caret, false, "", width, selection))
            .id(COMPOSE_ID)
            .direction(Direction::Vertical(Scrollbar::hidden()))
            .width(Length::Fill)
            .height(lines as f32 * COMPOSE_LINE_H)
            .into()
    };
    let mut body = column![].width(Length::Fill);
    if let Some(banner) = compose_banner(app) {
        body = body.push(banner);
    }
    body = body.push(content);
    let field = container(body)
        .padding([10.0, MSG_PAD_X])
        .width(Length::Fill)
        .max_height(compose_height(&app.input, width, has_banner(app)))
        .clip(true)
        .style(move |t: &Theme| compose_style(t, editing, writable));
    if app.can_focus_compose() {
        mouse_area(field)
            .on_press(Message::ClickCompose)
            .interaction(Interaction::Text)
            .into()
    } else {
        field.into()
    }
}

fn compose_style(t: &Theme, editing: bool, writable: bool) -> container::Style {
    let p = t.extended_palette();
    if !editing {
        return if writable {
            container::Style {
                border: iced::border::width(1).color(p.background.strong.color).rounded(4),
                ..Default::default()
            }
        } else {
            container::Style::default()
        };
    }
    container::Style {
        background: Some(p.primary.base.color.scale_alpha(0.12).into()),
        border: iced::border::width(2).color(p.primary.base.color).rounded(4),
        ..Default::default()
    }
}

fn auth_screen(app: &App) -> Element<'_, Message> {
    let (title, hint, mask) = match &app.auth {
        Auth::Starting => ("Connecting…", String::new(), false),
        Auth::Phone => ("Phone number", "International format: + and the country code first".into(), false),
        Auth::Code => ("Login code", "Sent to your Telegram app or via SMS".into(), false),
        Auth::Password { hint } => (
            "Two-step verification password",
            if hint.is_empty() { String::new() } else { format!("Hint: {hint}") },
            true,
        ),
        Auth::Email => ("Email for login codes", "Telegram asks for one with this account".into(), false),
        Auth::EmailCode { pattern } => ("Code from the email", format!("Sent to {pattern}"), false),
        Auth::Name => (
            "Your first and last name",
            "A new account. By going on you accept telegram.org/tos".into(),
            false,
        ),
        Auth::Qr(_) => return qr_screen(app),
        Auth::Info(info) => (info.as_str(), String::new(), false),
        Auth::Ready => unreachable!("auth screen is only shown before login"),
    };
    let asks_input = !matches!(app.auth, Auth::Starting | Auth::Info(_));
    let editing = app.mode == Mode::Insert;

    let mut form = column![
        text("vimgram").size(36),
        space::vertical().height(12),
        text(title).size(18),
        text(hint).size(13).style(muted_text),
    ]
    .spacing(6)
    .width(440);

    if asks_input {
        form = form.push(
            container(input_text(&app.input, if editing { Caret::Bar } else { Caret::Hidden }, mask, "", 440.0 - 24.0, None))
                .padding([8, 12])
                .width(Length::Fill)
                .style(move |t: &Theme| {
                    let p = t.extended_palette();
                    let mut style = container::bordered_box(t);
                    if editing {
                        style.border.color = p.primary.base.color;
                    }
                    style
                }),
        );
        let mut keys = vec![("i", "type"), ("Enter", "submit"), ("Esc", "normal mode"), (":q", "quit")];
        if app.auth != Auth::Name {
            keys.insert(2, ("Tab", "sign in by QR code"));
        }
        form = form.push(keys_text(app, &keys).size(12));
    }

    center(form).into()
}

/// Black on white whatever the theme: cameras want it so.
fn qr_screen(app: &App) -> Element<'_, Message> {
    let code: Element<_> = match &app.login_qr {
        Some(data) => container(iced::widget::qr_code(data).total_size(260.0).style(|_: &Theme| iced::widget::qr_code::Style {
            cell: Color::BLACK,
            background: Color::WHITE,
        }))
        .padding(12)
        .style(|_: &Theme| container::Style {
            background: Some(Color::WHITE.into()),
            border: iced::border::rounded(8),
            ..Default::default()
        })
        .into(),
        None => text("The code can't be drawn").into(),
    };
    let steps = "1. Open Telegram where you are signed in\n2. Settings → Devices → Link Desktop Device\n3. Point it at this code";
    center(
        column![
            text("Sign in by QR code").size(18),
            code,
            text(steps).size(14).line_height(1.6),
            text("The code changes by itself every half a minute.").size(12).style(muted_text),
            keys_text(app, &[("Tab", "phone number instead"), (":q", "quit")]).size(12),
        ]
        .spacing(16)
        .align_x(Alignment::Center),
    )
    .into()
}

/// Timer and a live level meter drawn with block characters.
fn recording_status(app: &App) -> Element<'_, Message> {
    const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let Some(recorder) = &app.recorder else {
        return space::horizontal().into();
    };
    let secs = recorder.elapsed().as_secs();
    let levels = recorder.levels();
    let meter: String = levels[levels.len().saturating_sub(48)..]
        .iter()
        .map(|&l| BARS[((l * 7.0).round() as usize).min(7)])
        .collect();
    row![
        text(format!("● {}:{:02}", secs / 60, secs % 60))
            .size(13)
            .style(|t: &Theme| text::Style { color: Some(t.palette().danger) }),
        text(meter).size(13),
        keys_text(app, &[("q/Enter", "send"), ("Esc", "discard")]).size(13),
    ]
    .spacing(12)
    .into()
}

fn playing_icon(voice: &VoicePlayback) -> &'static str {
    if voice.kind == SpeedKind::Music { "🎵" } else { "🎤" }
}

/// What is playing, for the right side of the status line.
fn playback_status(app: &App) -> Option<String> {
    let speed = player::fmt_speed(app.speed());
    if let Some(video) = app.video.as_ref().and_then(VideoPlayback::video) {
        let icon = if video.paused() { "⏸" } else { "▶" };
        return Some(format!(
            "{icon} {} / {}  {speed}",
            fmt_secs(video.position().as_secs_f64()),
            fmt_secs(video.duration().as_secs_f64())
        ));
    }
    let voice = app.voice.as_ref()?;
    let audio = voice.audio.as_ref()?;
    let icon = if audio.paused() { "⏸" } else { playing_icon(voice) };
    let total = audio.duration().map_or(0.0, |d| d.as_secs_f64());
    Some(format!(
        "{icon} {} / {}  {speed}",
        fmt_secs(audio.position().as_secs_f64()),
        fmt_secs(total)
    ))
}

/// Something loading, right of the mode: a ring filling up with the
/// progress of the files on their way, or spinning when it's not known.
fn busy_indicator<'a>(app: &App, busy: Busy) -> Element<'a, Message> {
    let spin = app.now.saturating_duration_since(app.clock).as_secs_f32();
    let (progress, label) = match busy {
        Busy::Files { count, up, down, progress } => {
            let arrow = match (up, down) {
                (true, true) => "⇅",
                (true, false) => "↑",
                _ => "↓",
            };
            let what = if count > 1 { format!("{arrow} {} files", fmt_count(count)) } else { arrow.to_owned() };
            let label = match progress {
                Some(p) => format!("{what} {}%", (p * 100.0).floor() as u32),
                None => what,
            };
            (progress, label)
        }
        Busy::Loading => (None, "Loading".to_owned()),
    };
    row![
        canvas(Ring { progress, spin }).width(BUSY_RING).height(BUSY_RING),
        text(label).size(12).style(primary_text).wrapping(Wrapping::None),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .into()
}

const BUSY_RING: f32 = 16.0;

/// A progress ring: an arc from the top as far as `progress` goes, or a
/// quarter turning round when it's `None`.
struct Ring {
    progress: Option<f32>,
    /// Seconds since the app started, for the turning arc.
    spin: f32,
}

impl canvas::Program<Message> for Ring {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &iced::Renderer,
        theme: &Theme,
        bounds: iced::Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        use std::f32::consts::{FRAC_PI_2, TAU};
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let center = frame.center();
        let width = 2.5;
        let radius = bounds.width.min(bounds.height) / 2.0 - width;
        let accent = theme.palette().primary;
        let stroke = |color| canvas::Stroke::default().with_width(width).with_color(color).with_line_cap(canvas::LineCap::Round);
        frame.stroke(&canvas::Path::circle(center, radius), stroke(accent.scale_alpha(0.25)));
        let (start, sweep) = match self.progress {
            Some(p) => (-FRAC_PI_2, p.clamp(0.0, 1.0) * TAU),
            None => ((self.spin * TAU) % TAU, TAU / 4.0),
        };
        if sweep > 0.0 {
            let arc = canvas::Path::new(|b| {
                b.arc(canvas::path::Arc {
                    center,
                    radius,
                    start_angle: iced::Radians(start),
                    end_angle: iced::Radians(start + sweep),
                })
            });
            frame.stroke(&arc, stroke(accent));
        }
        vec![frame.into_geometry()]
    }
}

fn status_line(app: &App) -> Element<'_, Message> {
    let mode = app.mode;
    let visual = app.visual.is_some() && mode == Mode::Normal;
    let in_text = matches!(mode, Mode::Text | Mode::Read);
    let cmdline = matches!(mode, Mode::Command | Mode::Search);
    let label = match app.text_pending.selection(app.text_input()) {
        _ if app.profile_gallery.is_some() => "PHOTOS",
        _ if app.settings.is_some() && !cmdline => "SETTINGS",
        _ if app.hinting().is_some() => "BUTTON",
        _ if app.profile_row.is_some() => "PROFILE",
        _ if !cmdline && app.shared_focused() => "MEDIA",
        Some((_, _, lines)) if in_text => if lines { "V-LINE" } else { "VISUAL" },
        _ if visual => "VISUAL",
        _ => mode.label(),
    };
    let badge = container(text(label).size(12))
        .padding([3, 10])
        .style(move |t: &Theme| {
            let p = t.extended_palette();
            let pair = match mode {
                Mode::Normal if visual => p.secondary.strong,
                Mode::Normal => p.primary.strong,
                Mode::Insert => p.success.base,
                Mode::Text => p.success.strong,
                Mode::Read => p.secondary.strong,
                Mode::Command | Mode::Search => p.warning.base,
                Mode::Record => p.danger.base,
            };
            container::Style {
                background: Some(pair.color.into()),
                text_color: Some(pair.text),
                ..Default::default()
            }
        });

    let busy = app.busy().map(|busy| busy_indicator(app, busy));

    let viewer_hint = match app.viewer_media() {
        _ if let Some(gallery) = &app.profile_gallery => {
            let mut keys = vec![("j/k", "next/previous"), ("Esc", "profile")];
            if gallery.error {
                keys.push(("j", "retry loading"));
            }
            Some(keys)
        }
        _ if app.hinting().is_some() => {
            let mut keys = vec![("letters on a button", "press it")];
            if app.open.as_ref().is_some_and(|open| bot_panel_all_rows(app, open) > BOT_VISIBLE_ROWS) {
                keys.push(("↑/↓", "more of the bot's buttons"));
            }
            keys.push(("Esc", "cancel"));
            Some(keys)
        }
        _ if app.shared_focused() => {
            Some(vec![("h/j/k/l", "move"), ("Tab", "kind"), ("Enter", "open"), ("gf", "in chat"), ("y", "copy"), ("Esc", "back")])
        }
        _ if let Some(row) = app.profile_row && app.own_row_editable(row) => {
            Some(vec![("j/k", "move"), ("c", "change"), ("y", "copy"), ("o", "photos"), ("Esc", "back")])
        }
        _ if app.profile_row.is_some() => {
            let mut keys = vec![("j/k", "move"), ("Enter", "open/copy"), ("y", "copy"), ("o", "photos")];
            if app.person.is_some() {
                keys.extend([("i", "open chat"), ("Alt-i", "this chat's profile")]);
            }
            keys.push(("Esc", "back"));
            Some(keys)
        }
        _ if !app.viewer_keys() => None,
        Some(Media::Video { .. }) => {
            let mut keys = vec![
                ("Space", "pause"),
                ("h/l", "±1s"),
                ("[ ]", "speed"),
                ("=", "1x"),
                ("↑/↓", "volume"),
                ("m", "mute"),
                ("j/k", "next/prev"),
            ];
            if app.viewer_side {
                keys.extend([("Tab", "messages"), ("s", "full screen")]);
            } else {
                keys.push(("s", "beside the chat"));
            }
            keys.push(("Esc", "close"));
            Some(keys)
        }
        Some(_) if app.viewer_side => Some(vec![("j/k", "next/previous"), ("Tab", "messages"), ("s", "full screen"), ("Esc", "close")]),
        Some(_) => Some(vec![("j/k", "next/previous"), ("s", "beside the chat"), ("Esc", "close")]),
        None => None,
    };

    let middle: Element<_> = match mode {
        _ if app.confirm.is_some() => {
            let return_keys;
            let (question, keys): (String, &[_]) = match &app.confirm {
                Some(Confirm::Delete { ids, .. }) => {
                    let what = if ids.len() > 1 { "these messages" } else { "this message" };
                    (format!("Delete {what}?"), &[("y", "for everyone"), ("m", "only for me"), ("n/Esc", "cancel")])
                }
                Some(Confirm::BotAlert(message)) => (message.clone(), &[("Enter/Esc", "dismiss")]),
                Some(Confirm::Pay { bill, balance }) => {
                    (crate::app::with_balance(bill.question(), *balance), &[("y", "pay"), ("n/Esc", "don't")])
                }
                Some(Confirm::PaidMessages(unpaid)) => {
                    (unpaid.question(), &[("y", "pay"), ("a", "always here"), ("n/Esc", "don't send")])
                }
                Some(Confirm::OpenApp { title, bot, .. }) => {
                    (format!("Open the Mini App {title}? {bot} will know who you are."), &[("y/Enter", "open"), ("n/Esc", "cancel")])
                }
                Some(Confirm::Settings { question, yes, .. }) => {
                    return_keys = [("y", *yes), ("n/Esc", "don't")];
                    (question.clone(), &return_keys)
                }
                Some(Confirm::Pin { how, .. }) => (how.question().to_owned(), how.keys()),
                Some(Confirm::Leave { title, .. }) => (format!("Leave {title}?"), &[("y/Enter", "leave"), ("n/Esc", "stay")]),
                _ => ("Quit vimgram?".to_owned(), &[("y/Enter", "quit"), ("n/Esc", "stay")]),
            };
            with_keys(app, question, app.theme.palette().danger, keys).size(13).into()
        }
        Mode::Command => input_text(&app.cmdline, Caret::Bar, false, ":", f32::INFINITY, None),
        Mode::Search => input_text(&app.cmdline, Caret::Bar, false, "/", f32::INFINITY, None),
        Mode::Record => recording_status(app),
        _ => match (&app.status, viewer_hint) {
            (Some(status), _) => {
                let error = status.error;
                text(&status.text)
                    .size(13)
                    .wrapping(Wrapping::None)
                    .style(move |t: &Theme| text::Style {
                        color: error.then(|| t.palette().danger),
                    })
                    .into()
            }
            (None, _) if app.settings.is_some() => {
                let hint = app.settings_hint();
                let keys: Vec<(&str, &str)> = hint.iter().map(|(key, what)| (key.as_str(), *what)).collect();
                keys_text(app, &keys).size(13).wrapping(Wrapping::None).into()
            }
            (None, Some(hint)) => keys_text(app, &hint).size(13).into(),
            // Writing while something plays: its time can go in the message.
            (None, None) if mode == Mode::Insert && let Some((_, _, at)) = app.playing_at() => {
                let stamp = format!("insert {}", tg::fmt_duration(i32::try_from(at.as_secs()).unwrap_or(i32::MAX)));
                keys_text(app, &[("Alt-t", &stamp), ("Alt-p", "pause"), ("Alt-h/l", "±1s")])
                    .size(13)
                    .wrapping(Wrapping::None)
                    .into()
            }
            (None, None) if mode == Mode::Read => keys_text(
                app,
                &[("h/j/k/l w/b/e 0/$", "move"), ("v/V", "select"), ("yiw", "word"), ("yw ye y$ yy", "copy"), ("Esc", "back")],
            )
            .size(13)
            .wrapping(Wrapping::None)
            .into(),
            (None, None) => space::horizontal().into(),
        },
    };

    let position = match (&app.open, app.focus) {
        _ if app.settings.is_some() => String::new(),
        _ if let Some(gallery) = &app.profile_gallery => {
            if gallery.photos.is_empty() {
                String::new()
            } else {
                let more = if gallery.next.is_some() { "+" } else { "" };
                format!("{}/{}{more}", fmt_count(gallery.index + 1), fmt_count(gallery.photos.len()))
            }
        }
        (Some(open), Focus::Messages) if !open.msgs.is_empty() => {
            format!("{}/{}", fmt_count(open.cursor + 1), fmt_count(open.msgs.len()))
        }
        _ => app
            .cursor_row()
            .map(|i| format!("{}/{}", fmt_count(i + 1), fmt_count(app.rows())))
            .unwrap_or_default(),
    };

    let mut line = row![badge].push(busy).push(container(middle).width(Length::Fill).clip(true))
        .spacing(12)
        .align_y(Alignment::Center);
    if let Some(playback) = playback_status(app) {
        line = line.push(text(playback).size(13).style(primary_text));
    }
    line = line
        .push(text(match app.hinting() {
            Some(typed) => format!(";{typed}"),
            None if in_text => app.text_pending.display(),
            None => app.pending.display(),
        }).size(13))
        .push(text(position).size(13));

    container(line)
        .height(STATUS_H)
        .padding(iced::Padding { right: 12.0, ..Default::default() })
        .align_y(Alignment::Center)
        .style(|t: &Theme| {
            let p = t.extended_palette().background.weak;
            container::Style {
                background: Some(p.color.into()),
                text_color: Some(p.text),
                ..Default::default()
            }
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poll(votes: bool) -> tg::Poll {
        let option = |t: &str, chosen| tg::PollOption { text: t.into(), voters: 1, percent: 50, chosen, pending: false, who: None };
        tg::Poll {
            id: 1,
            question: "Which one?".into(),
            options: vec![option("First", votes), option("Second", false)],
            total_voters: 2,
            anonymous: true,
            closed: false,
            close_date: 0,
            kind: tg::PollKind::Regular { multiple: false },
            recent_voters: Vec::new(),
        }
    }

    #[test]
    fn a_poll_block_is_counted_in_the_height() {
        let (before, after) = (poll(false), poll(true));
        // Question, kind, two options, votes.
        let options = 2.0 * (LINE_H + 2.0 * POLL_OPTION_PAD + POLL_OPTION_GAP);
        assert_eq!(poll_height(&before, 500.0), POLL_GAP + LINE_H + POLL_META_H + options + POLL_META_H);
        // Results have a bar under each option.
        assert_eq!(poll_height(&after, 500.0), poll_height(&before, 500.0) + 2.0 * POLL_BAR_H);
        let long = tg::Poll { question: "word ".repeat(100), ..poll(false) };
        assert!(poll_height(&long, 300.0) > poll_height(&before, 300.0) + 3.0 * LINE_H);
        let multiple = tg::Poll { kind: tg::PollKind::Regular { multiple: true }, ..poll(false) };
        assert_eq!(poll_height(&multiple, 500.0), poll_height(&before, 500.0) + POLL_BUTTON_H + POLL_OPTION_GAP);
        // Who voted takes a line under each option.
        let mut shown = poll(true);
        shown.options[0].who = Some(vec!["Ann".into()]);
        shown.options[1].who = Some(Vec::new());
        assert_eq!(poll_height(&shown, 500.0), poll_height(&after, 500.0) + 2.0 * LINE_H);
    }

    #[test]
    fn voters_beyond_those_listed_are_counted() {
        let option = |voters, who: &[&str]| tg::PollOption {
            text: "a".into(),
            voters,
            percent: 0,
            chosen: false,
            pending: false,
            who: Some(who.iter().map(|&w| w.to_owned()).collect()),
        };
        assert_eq!(poll_who(&option(2, &["Ann", "Bob"])).as_deref(), Some("Ann, Bob"));
        assert_eq!(poll_who(&option(60, &["Ann"])).as_deref(), Some("Ann and 59 more"));
        assert_eq!(poll_who(&option(0, &[])).as_deref(), Some("No one"));
        assert_eq!(poll_who(&tg::PollOption { who: None, ..option(1, &[]) }), None);
    }

    #[test]
    fn bionic_heads_about_two_fifths() {
        fn split(text: &str) -> Vec<(&str, &str)> {
            bionic_words(text).into_iter().map(|(s, h, e)| (&text[s..h], &text[h..e])).collect()
        }
        assert_eq!(split("a to word reading"), [("a", ""), ("t", "o"), ("wo", "rd"), ("rea", "ding")]);
        assert_eq!(split("Привет, мир! 2026"), [("Пр", "ивет"), ("м", "ир"), ("20", "26")]);
        assert_eq!(split("—  ...  🙂"), []);
    }

    #[test]
    fn preview_description_fits_three_lines() {
        let width = 20.0 + 2.0 * PREVIEW_PAD + 10.0 * PREVIEW_TEXT * 0.6 * 2.0; // 20 letters a line
        let preview = |description: &str| Preview {
            url: String::new(),
            site: "Site".into(),
            title: String::new(),
            description: description.into(),
            photo: None,
        };
        assert_eq!(preview_description(&preview("short"), width), "short");
        assert_eq!(preview_description(&preview("a\n\nb\nc\nd"), width), "a\nb\nc");
        let long = preview_description(&preview(&"x".repeat(100)), width);
        assert_eq!(long.chars().count(), 60);
        assert!(long.ends_with('…'));
        // Site line plus three of the description.
        assert_eq!(preview_height(&preview(&"x".repeat(100)), width), 4.0 * PREVIEW_LINE_H + 2.0 * PREVIEW_PAD + MEDIA_GAP);
    }

    #[test]
    fn side_viewer_takes_half_of_the_chat_pane() {
        let size = Size::new(1416.0, 800.0);
        let input = Input::default();
        let (full, _) = messages_viewport(size, &input, false, false, false, 0, false, false, 0.0);
        let (side, _) = messages_viewport(size, &input, false, false, false, 0, true, false, 0.0);
        assert_eq!(side_width(size), 500.0);
        assert_eq!(full - side, 501.0);
    }

    #[test]
    fn caret_sits_between_letters_and_follows_wrapping() {
        let wide = f32::INFINITY;
        let x = |content: &str, at: usize, width: f32| caret(content, at, width).0;
        let (start, top, height, letter) = caret("hello world", 0, wide);
        assert_eq!((start, top), (0.0, 0.0));
        assert!(height > TEXT && letter > 0.0);
        let (mid, end) = (x("hello world", 5, wide), x("hello world", 11, wide));
        assert!(0.0 < mid && mid < end);
        assert_eq!(caret("hello world", 11, wide).3, 0.0);
        // The letters before the cursor are where they are without it.
        assert_eq!(x("hello", 5, wide), mid);
        let (at, y, _, _) = caret("hello\nworld", 9, wide);
        assert_eq!(y, height);
        assert_eq!(at, x("wor", 3, wide));
        // A word that no longer fits goes to the next line, the cursor in it too.
        let narrow = x("hello wor", 9, wide);
        let (at, y, _, _) = caret("hello world", 9, narrow);
        assert_eq!(y, height);
        assert_eq!(at, x("wor", 3, wide));
    }

    #[test]
    fn compose_moves_by_screen_lines() {
        // Lines of the text: the same column a line down and up.
        assert_eq!(compose_line_move("ab\ncd", 1, 500.0, true), Some(4));
        assert_eq!(compose_line_move("ab\ncd", 4, 500.0, false), Some(1));
        assert_eq!(compose_line_move("ab\ncd", 1, 500.0, false), None);
        assert_eq!(compose_line_move("ab\ncd", 4, 500.0, true), None);
        // One long line wrapped into several: down and back up again.
        let long = "word ".repeat(40);
        let down = compose_line_move(&long, 0, 200.0, true).unwrap();
        assert!(down > 0 && down < long.len(), "{down}");
        assert_eq!(compose_line_move(&long, down, 200.0, false), Some(0));
        assert_eq!(compose_line_move(&long, long.len(), 200.0, true), None);
    }

    #[test]
    fn compose_counts_wrapped_lines() {
        let width = 300.0;
        assert_eq!(compose_lines("", width), 1);
        assert_eq!(compose_lines("short\nlines", width), 2);
        assert_eq!(compose_lines("ends\n", width), 2, "the empty line after Enter");
        assert_eq!(compose_cursor_line("ends\n", 5, width), 1);
        // A long line wraps; this is what hid the end of a long message.
        let long = "word ".repeat(60);
        let lines = compose_lines(&long, width);
        assert!(lines > 2, "{lines}");
        assert_eq!(compose_lines(&format!("{long}\nend"), width), lines + 1);
        assert_eq!(compose_cursor_line(&long, 0, width), 0);
        assert_eq!(compose_cursor_line(&long, long.len() - 1, width), lines - 1);
    }

    fn msg_at(id: i64, date: i32) -> Msg {
        Msg {
            id,
            chat_id: 1,
            sender: Sender::User(1),
            outgoing: false,
            date,
            edited: false,
            text: "hi".into(),
            media: Vec::new(),
            album: 0,
            members: vec![id],
            reply_to: None,
            sending: false,
            scheduled: false,
            deleted: false,
            local_files: Vec::new(),
            reactions: Vec::new(),
            forward: None,
            links: Vec::new(),
            styles: Vec::new(),
            spoiler: false,
            preview: None,
            comments: None,
            thread: 0,
            versions: Vec::new(),
            bot_buttons: Vec::new(),
            poll: None,
            signature: String::new(),
        }
    }

    #[test]
    fn message_estimate_caps_current_text_and_versions() {
        let mut msg = msg_at(1, 0);
        msg.text = "x".repeat(32);
        msg.versions.push(Version { at: 0, text: "y".repeat(32) });
        let cap = 20.0 * TEXT * 0.6;
        let width = 800.0;
        assert_eq!(message_height(&msg, width, cap), message_height(&msg, width, width) + 2.0 * LINE_H);
        assert_eq!(message_height(&msg, 160.0, cap), message_height(&msg, 160.0, width));
    }

    #[test]
    fn days_are_separated() {
        let noon = Local::now().date_naive().and_hms_opt(12, 0, 0).unwrap();
        let unix = |dt: chrono::NaiveDateTime| dt.and_local_timezone(Local).unwrap().timestamp() as i32;
        let today = unix(noon);
        let yesterday = unix(noon - chrono::Duration::days(1));
        let msgs = [msg_at(1, yesterday), msg_at(2, yesterday + 60), msg_at(3, today), msg_at(4, today + 60)];
        let starts: Vec<bool> = (0..msgs.len()).map(|i| starts_day(&msgs, i)).collect();
        assert_eq!(starts, [true, false, true, false]);
        assert_eq!(fmt_day(today), "Today");
        assert_eq!(fmt_day(yesterday), "Yesterday");
        let long_ago = noon - chrono::Duration::days(800);
        assert!(fmt_day(unix(long_ago)).ends_with(&long_ago.format("%Y").to_string()), "older years show the year");
        // The separator is part of the height used for layout.
        let width = 500.0;
        assert_eq!(item_height(&msgs, 2, width, width), message_height(&msgs[2], width, width) + DAY_H);
        assert_eq!(item_height(&msgs, 3, width, width), message_height(&msgs[3], width, width));
        // A new day also shows the sender's avatar again.
        assert!(starts_run(&msgs, 2));
        assert!(!starts_run(&msgs, 3));
    }

    #[test]
    fn blocks_are_separated() {
        let noon = Local::now().date_naive().and_hms_opt(12, 0, 0).unwrap();
        let t = noon.and_local_timezone(Local).unwrap().timestamp() as i32;
        let chat = [msg_at(1, t), msg_at(2, t + 60), msg_at(3, t + 60 + 2 * 3600)];
        let starts: Vec<bool> = (0..chat.len()).map(|i| starts_block(&chat, i)).collect();
        assert_eq!(starts, [false, false, true], "an hour of silence starts a block");
        let width = 500.0;
        assert_eq!(item_height(&chat, 2, width, width), message_height(&chat[2], width, width) + BLOCK_H);
        // Every channel post is separated, but the first of a day gets the date only.
        let post = |id, date| Msg { sender: Sender::Chat(1), ..msg_at(id, date) };
        let channel = [post(1, t), post(2, t + 60)];
        assert_eq!([starts_block(&channel, 0), starts_block(&channel, 1)], [false, true]);
    }

    #[test]
    fn wave_levels_take_the_loudest() {
        assert_eq!(wave_levels(&[0, 31, 0, 0], 2), [1.0, 0.0]);
        assert_eq!(wave_levels(&[31, 0], 4), [1.0, 1.0, 0.0, 0.0]);
        assert_eq!(wave_levels(&[], 3), [0.0; 3]);
    }

    #[test]
    fn album_grid() {
        assert_eq!(album_layout(2, 1000.0).0, 2);
        assert_eq!(album_layout(4, 1000.0).0, 2);
        assert_eq!(album_layout(5, 1000.0).0, 3);
    }

    #[test]
    fn music_album_is_a_tracklist() {
        let track = Media::Audio { file: 1, size: 0, duration: 0, title: String::new(), performer: String::new() };
        let tracks = vec![track.clone(), track.clone(), track];
        let sizes = media_sizes(&tracks, 1000.0);
        assert!(sizes.iter().all(|s| s.height == AUDIO.height && s.width == AUDIO.width));
        assert_eq!(media_block_height(&tracks, 1000.0), 3.0 * AUDIO.height + 2.0 * ALBUM_GAP + MEDIA_GAP);
    }
}
