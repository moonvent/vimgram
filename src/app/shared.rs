//! The Media tab of the sidebar: everything the open chat holds besides
//! text, by kind.

use super::*;
use crate::tg::shared::{self, SharedKind, SharedPage};

/// Load more when the cursor gets this close to the end.
const PREFETCH_ITEMS: usize = 12;

pub struct SharedPanel {
    request: u64,
    chat_id: i64,
    thread: i64,
    pub focused: bool,
    pub kind: SharedKind,
    pub counts: [i32; SharedKind::ALL.len()],
    pub items: Vec<SharedItem>,
    /// Where the next page starts: 0 at first and once `done`.
    next: i64,
    pub done: bool,
    pub loading: bool,
    pub failed: bool,
    pub cursor: usize,
    /// First row on screen.
    pub top: usize,
}

/// One picture, file or link.
pub struct SharedItem {
    pub msg: Msg,
    /// Which of the message's media, or of its links.
    pub part: usize,
}

impl SharedItem {
    pub fn media(&self) -> Option<&Media> {
        self.msg.media.get(self.part)
    }
}

/// The media opened from the panel, once its message is loaded.
pub(super) struct OpenAfter {
    chat_id: i64,
    msg_id: i64,
    file: Option<i32>,
}

fn split(kind: SharedKind, msg: Msg) -> Vec<SharedItem> {
    let count = if kind == SharedKind::Links { msg.links.len() } else { msg.media.len() };
    (0..count).map(|part| SharedItem { msg: msg.clone(), part }).collect()
}

/// The first row to show for `cursor` to be on screen.
fn keep_in_view(top: usize, cursor_row: usize, rows: usize) -> usize {
    top.clamp((cursor_row + 1).saturating_sub(rows), cursor_row)
}

impl App {
    /// The Media tab, when it is what the sidebar shows.
    pub fn shared_panel(&self) -> Option<&SharedPanel> {
        self.shared.as_ref().filter(|_| self.profile_visible())
    }

    pub fn shared_focused(&self) -> bool {
        self.viewer.is_none() && self.confirm.is_none() && self.shared_panel().is_some_and(|panel| panel.focused)
    }

    /// `gm`, Alt-o
    pub(super) fn show_shared(&mut self) -> Task<Message> {
        let shown = self.show_profile();
        // It says itself why it can't.
        if !self.profile_visible() || self.profile_row.is_none() {
            return shown;
        }
        self.profile_row = None;
        // The media are the chat's, so its profile is beside them.
        self.person = None;
        self.mode = Mode::Normal;
        let kind = self.shared.as_ref().map_or(SharedKind::Media, |panel| panel.kind);
        if self.shared.is_none() {
            self.shared = Some(self.new_panel(kind));
        }
        if let Some(panel) = &mut self.shared {
            panel.focused = true;
        }
        self.sync_shared()
    }

    /// `:media [kind]`
    pub(super) fn media_command(&mut self, kind: Option<&str>) -> Task<Message> {
        let found = kind.map(|name| SharedKind::ALL.into_iter().find(|kind| kind.title().eq_ignore_ascii_case(name)));
        let kind = match found {
            Some(None) => {
                self.error("Usage: :media [media|files|links|music|voice|gifs]");
                return Task::none();
            }
            Some(kind) => kind,
            None => None,
        };
        let shown = self.show_shared();
        match kind.filter(|_| self.shared_panel().is_some()) {
            Some(kind) => Task::batch([shown, self.set_shared_kind(kind)]),
            None => shown,
        }
    }

    /// The voice message or music that plays, or is about to.
    pub fn playing_file(&self) -> Option<i32> {
        self.voice.as_ref().map(|voice| voice.file_id)
    }

    fn new_panel(&mut self, kind: SharedKind) -> SharedPanel {
        self.shared_request = self.shared_request.wrapping_add(1);
        SharedPanel {
            request: self.shared_request,
            chat_id: 0,
            thread: 0,
            focused: false,
            kind,
            counts: [-1; SharedKind::ALL.len()],
            items: Vec::new(),
            next: 0,
            done: false,
            loading: false,
            failed: false,
            cursor: 0,
            top: 0,
        }
    }

    /// The panel follows the open chat, and opens what was picked in it.
    pub(super) fn sync_shared(&mut self) -> Task<Message> {
        if self.shared.is_none() {
            return Task::none();
        }
        if !self.profile_open {
            self.shared = None;
            return Task::none();
        }
        let Some((chat_id, thread)) = self.open.as_ref().map(|open| (open.id, open.thread_root())) else {
            return Task::none();
        };
        let Some(panel) = self.shared.as_ref().filter(|panel| (panel.chat_id, panel.thread) != (chat_id, thread)) else {
            return Task::none();
        };
        let (kind, focused) = (panel.kind, panel.focused && panel.chat_id == 0);
        let panel = self.new_panel(kind);
        self.shared = Some(SharedPanel { chat_id, thread, focused, ..panel });
        let counts = Task::perform(shared::shared_counts(chat_id, thread), move |counts| Message::SharedCounts { chat_id, thread, counts });
        Task::batch([counts, self.load_shared()])
    }

    pub(super) fn on_shared_counts(&mut self, chat_id: i64, thread: i64, counts: [i32; SharedKind::ALL.len()]) {
        if let Some(panel) = self.shared.as_mut().filter(|panel| (panel.chat_id, panel.thread) == (chat_id, thread)) {
            panel.counts = counts;
        }
    }

    fn load_shared(&mut self) -> Task<Message> {
        let Some(panel) = self.shared.as_mut().filter(|panel| !panel.loading && !panel.done) else {
            return Task::none();
        };
        panel.loading = true;
        panel.failed = false;
        let request = panel.request;
        Task::perform(shared::shared(panel.chat_id, panel.thread, panel.kind, panel.next), move |result| {
            Message::SharedPage { request, result }
        })
    }

    pub(super) fn on_shared_page(&mut self, request: u64, result: Result<SharedPage, String>) -> Task<Message> {
        let Some(panel) = self.shared.as_mut().filter(|panel| panel.request == request) else {
            return Task::none();
        };
        panel.loading = false;
        match result {
            Ok(page) => {
                let kind = panel.kind;
                panel.items.extend(page.msgs.into_iter().flat_map(|msg| split(kind, msg)));
                panel.next = page.next;
                panel.done = page.next == 0;
                self.shared_near_end()
            }
            Err(e) => {
                panel.failed = true;
                self.error(e);
                Task::none()
            }
        }
    }

    /// Fetch the next page before the cursor or the screen reaches the end.
    fn shared_near_end(&mut self) -> Task<Message> {
        let (cols, rows) = view::shared_grid(self);
        let near = self.shared.as_ref().is_some_and(|panel| {
            let seen = panel.cursor.max((panel.top + rows) * cols);
            !panel.failed && seen + PREFETCH_ITEMS >= panel.items.len()
        });
        if near { self.load_shared() } else { Task::none() }
    }

    pub(super) fn set_shared_kind(&mut self, kind: SharedKind) -> Task<Message> {
        let Some(old) = self.shared.as_ref() else {
            return Task::none();
        };
        let (chat_id, thread, counts, same) = (old.chat_id, old.thread, old.counts, old.kind == kind);
        self.focus_shared();
        if same {
            return Task::none();
        }
        let panel = self.new_panel(kind);
        self.shared = Some(SharedPanel { chat_id, thread, counts, focused: true, ..panel });
        self.load_shared()
    }

    fn focus_shared(&mut self) {
        if let Some(panel) = &mut self.shared {
            panel.focused = true;
            self.viewer_focused = false;
            if matches!(self.mode, Mode::Insert | Mode::Text | Mode::Read) {
                self.reading = None;
                self.mode = Mode::Normal;
            }
        }
    }

    pub(super) fn click_shared(&mut self, index: usize) -> Task<Message> {
        self.focus_shared();
        match &mut self.shared {
            Some(panel) if index < panel.items.len() => panel.cursor = index,
            _ => return Task::none(),
        }
        self.open_shared()
    }

    pub(super) fn scroll_shared(&mut self, steps: isize) -> Task<Message> {
        let (cols, rows) = view::shared_grid(self);
        if let Some(panel) = &mut self.shared {
            let last = panel.items.len().div_ceil(cols).saturating_sub(rows);
            panel.top = panel.top.saturating_add_signed(steps).min(last);
        }
        self.shared_near_end()
    }

    pub(super) fn key_shared(&mut self, key: Option<NKey>) -> Task<Message> {
        let mut top = false;
        if let Some(typed) = key && (self.pending.prefixed() || typed == NKey::Char('g')) {
            if !self.pending.prefixed() {
                self.pending.clear();
            }
            match self.pending.feed(typed) {
                Some(Action::Top) => top = true,
                Some(Action::GoToSource) => return self.go_to_shared(),
                // Those that don't act on the message under the cursor.
                Some(action @ (Action::Shared | Action::Profile | Action::Emoji | Action::App | Action::BotCommands
                | Action::BotKeyboard | Action::JumpPlaying | Action::StopPlaying)) => return self.act(action),
                _ => return Task::none(),
            }
        }
        let (cols, rows) = view::shared_grid(self);
        let Some(panel) = &mut self.shared else {
            return Task::none();
        };
        let kind = SharedKind::ALL.iter().position(|&kind| kind == panel.kind).unwrap_or(0);
        let kinds = SharedKind::ALL.len();
        let last = panel.items.len().saturating_sub(1);
        let to = match key {
            _ if top => 0,
            Some(NKey::Esc) => {
                panel.focused = false;
                self.status = None;
                return Task::none();
            }
            Some(NKey::Tab | NKey::Char(']')) => return self.set_shared_kind(SharedKind::ALL[(kind + 1) % kinds]),
            Some(NKey::Char('[')) => return self.set_shared_kind(SharedKind::ALL[(kind + kinds - 1) % kinds]),
            Some(NKey::Char(n @ '1'..='6')) => return self.set_shared_kind(SharedKind::ALL[n as usize - '1' as usize]),
            Some(NKey::Enter) => return self.open_shared(),
            Some(NKey::Char('o')) => return self.go_to_shared(),
            Some(NKey::Char('y') | NKey::Ctrl('c')) => return self.copy_shared(),
            // The command line, as everywhere.
            Some(NKey::Char(':')) => {
                panel.focused = false;
                return self.act(Action::Command);
            }
            Some(NKey::Char('j') | NKey::Down) => panel.cursor + cols,
            Some(NKey::Char('k') | NKey::Up) => panel.cursor.checked_sub(cols).unwrap_or(panel.cursor),
            Some(NKey::Char('l') | NKey::Right) => panel.cursor + 1,
            Some(NKey::Char('h') | NKey::Left) => panel.cursor.saturating_sub(1),
            Some(NKey::Ctrl('d')) => panel.cursor + cols * (rows / 2).max(1),
            Some(NKey::Ctrl('u')) => panel.cursor.saturating_sub(cols * (rows / 2).max(1)),
            Some(NKey::Char('G')) => last,
            _ => return Task::none(),
        };
        panel.cursor = to.min(last);
        panel.top = keep_in_view(panel.top, panel.cursor / cols, rows);
        // A page that failed is asked for again.
        panel.failed = false;
        self.status = None;
        self.shared_near_end()
    }

    fn shared_item(&self) -> Option<&SharedItem> {
        let panel = self.shared.as_ref()?;
        panel.items.get(panel.cursor)
    }

    fn copy_shared(&mut self) -> Task<Message> {
        let text = self.shared_item().and_then(|item| match item.media() {
            _ if !item.msg.links.is_empty() => item.msg.links.get(item.part).or(item.msg.links.first()).map(|link| link.url.clone()),
            Some(Media::Document { name, .. }) => Some(name.clone()),
            _ => Some(item.msg.text.clone()).filter(|text| !text.is_empty()),
        });
        match text {
            Some(text) => {
                self.info("Copied to clipboard");
                iced::clipboard::write(text)
            }
            None => {
                self.error("Nothing to copy");
                Task::none()
            }
        }
    }

    /// Enter or a click: look at it, play it, save it or follow the link.
    fn open_shared(&mut self) -> Task<Message> {
        let Some(panel) = &self.shared else {
            return Task::none();
        };
        let Some(item) = panel.items.get(panel.cursor) else {
            return Task::none();
        };
        let (chat_id, msg_id, sender) = (panel.chat_id, item.msg.id, item.msg.sender);
        if panel.kind == SharedKind::Links {
            let url = item.msg.links.get(item.part).map(|link| link.url.clone());
            return url.map_or_else(Task::none, |url| self.open_link(url));
        }
        let Some(media) = item.media() else {
            return Task::none();
        };
        if let Some(file) = media.audible() {
            let kind = audio_kind(media);
            if self.voice.as_ref().is_some_and(|voice| voice.file_id == file) {
                return self.toggle_voice(msg_id, file, kind);
            }
            return self.play_audio(chat_id, msg_id, sender, file, kind);
        }
        if let Media::Document { file, name, .. } = media {
            let (file, name) = (*file, name.clone());
            let saved = self.unsaved(&Media::Document { file, name: name.clone(), size: 0 }).is_none();
            return self.save_file(file, name, saved.then_some(document::Action::Open));
        }
        if !media.viewable() {
            return self.go_to_shared();
        }
        // The viewer goes through the chat's own messages.
        self.open_after = Some(OpenAfter { chat_id, msg_id, file: media.files().first().map(|f| f.0) });
        self.jump_to_shared(chat_id, msg_id)
    }

    /// `o`: the message it is in.
    fn go_to_shared(&mut self) -> Task<Message> {
        let Some((chat_id, msg_id)) = self.shared_item().map(|item| (item.msg.chat_id, item.msg.id)) else {
            return Task::none();
        };
        if let Some(panel) = &mut self.shared {
            panel.focused = false;
        }
        self.jump_to_shared(chat_id, msg_id)
    }

    fn jump_to_shared(&mut self, chat_id: i64, msg_id: i64) -> Task<Message> {
        if let Some(from) = self.open.as_ref().and_then(OpenChat::current).map(|m| (m.chat_id, m.id))
            && from != (chat_id, msg_id)
        {
            self.remember_jump(from);
        }
        self.jump_to_message(msg_id)
    }

    /// The message of the picture picked in the panel is here: show it.
    pub(super) fn open_awaited(&mut self) -> Task<Message> {
        let Some(after) = &self.open_after else {
            return Task::none();
        };
        let Some(open) = self.open.as_ref().filter(|open| open.id == after.chat_id) else {
            self.open_after = None;
            return Task::none();
        };
        let Some(i) = open.position(after.msg_id) else {
            // Not there although nothing is on its way any more.
            if !open.loading {
                self.open_after = None;
            }
            return Task::none();
        };
        let msg = &open.msgs[i];
        let item = msg.media.iter().position(|media| media.files().first().map(|f| f.0) == after.file).unwrap_or(0);
        let msg_id = msg.id;
        self.open_after = None;
        self.open_viewer(Viewer { msg_id, item })
    }

    /// The small pictures the panel shows now.
    pub(super) fn shared_thumbs(&self) -> Vec<i32> {
        let Some(panel) = self.shared_panel() else {
            return Vec::new();
        };
        let (cols, rows) = view::shared_grid(self);
        // And a screen more, about to be scrolled to.
        let shown = panel.items.iter().skip(panel.top.saturating_sub(1) * cols).take(cols * (rows * 2 + 1));
        shown.filter_map(|item| view::shared_thumb(panel.kind, item)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::keep_in_view;

    #[test]
    fn the_panel_scrolls_only_as_far_as_the_cursor_needs() {
        assert_eq!(keep_in_view(0, 3, 5), 0);
        assert_eq!(keep_in_view(0, 5, 5), 1);
        assert_eq!(keep_in_view(4, 2, 5), 2);
        assert_eq!(keep_in_view(0, 0, 1), 0);
    }
}
