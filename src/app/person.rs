//! Whose profile the Profile tab shows: the open chat's, or that of someone
//! who wrote in it (`gI`, `gr`).

use super::*;

impl App {
    /// The other side of a private chat, or the group or channel itself.
    fn chat_subject(&self, chat_id: i64) -> Sender {
        match self.chats.get(&chat_id).map(|chat| chat.kind) {
            Some(ChatKind::Private(user_id)) => Sender::User(user_id),
            _ => Sender::Chat(chat_id),
        }
    }

    /// Whose profile it is.
    pub fn profile_subject(&self) -> Option<Sender> {
        let open = self.open.as_ref()?;
        Some(self.person.unwrap_or_else(|| self.chat_subject(open.id)))
    }

    pub fn profile_user(&self) -> Option<&User> {
        match self.profile_subject()? {
            Sender::User(id) => self.users.get(&id),
            Sender::Chat(_) => None,
        }
    }

    pub fn profile_is_own(&self) -> bool {
        self.me != 0 && self.profile_subject() == Some(Sender::User(self.me))
    }

    /// The rows the cursor goes through.
    pub(super) fn profile_cursor_rows(&self) -> Vec<ProfileRow> {
        let fields = view::profile_fields(self);
        std::iter::once(ProfileRow::Photo)
            .chain(self.person.map(|_| ProfileRow::Chat))
            .chain(fields.into_iter().filter_map(|(label, value)| value.is_ok().then_some(ProfileRow::Field(label))))
            .collect()
    }

    /// Who wrote a message; for a post, the admin, when Telegram told.
    fn author(&self, m: &Msg) -> Sender {
        let admin = self.post_authors.get(&(m.chat_id, m.id)).copied().flatten();
        admin.map_or(m.sender, Sender::User)
    }

    /// `gI`, a click on the name or the picture.
    pub(super) fn show_author(&mut self) -> Task<Message> {
        match self.focused_message().map(|m| self.author(m)) {
            Some(who) => self.show_person(who),
            None => {
                self.error("Select a message first (l)");
                Task::none()
            }
        }
    }

    /// `gr`: who wrote what the message forwards or, if it doesn't, replies
    /// to, like `gf`.
    pub(super) fn show_source_author(&mut self) -> Task<Message> {
        let Some(m) = self.focused_message() else {
            self.error("Select a message first (l)");
            return Task::none();
        };
        match (&m.forward, m.reply_to) {
            (Some(tg::Forward { sender: Some(who), .. }), _) => {
                let who = *who;
                self.show_person(who)
            }
            (Some(forward), _) => {
                self.error(format!("{} hides their account", forward.name));
                Task::none()
            }
            (None, Some(reply_to)) => self.show_reply_author(m.id, reply_to),
            (None, None) => {
                self.error("Neither a forward nor a reply");
                Task::none()
            }
        }
    }

    /// Who wrote `reply_to`, which `msg_id` answers and which may be too old
    /// to be loaded.
    pub(super) fn show_reply_author(&mut self, msg_id: i64, reply_to: i64) -> Task<Message> {
        let Some(open) = &self.open else {
            return Task::none();
        };
        if let Some(i) = open.position(reply_to) {
            return self.show_person(self.author(&open.msgs[i]));
        }
        let from = (open.id, msg_id);
        Task::perform(tg::message_sender(open.id, reply_to), move |result| Message::ReplyAuthor { from, result })
    }

    pub(super) fn on_reply_author(&mut self, from: (i64, i64), result: Result<Sender, String>) -> Task<Message> {
        // Moved on in the meantime.
        if self.focused_message().map(|m| (m.chat_id, m.id)) != Some(from) || self.mode != Mode::Normal {
            return Task::none();
        }
        match result {
            Ok(who) => self.show_person(who),
            Err(e) => {
                self.error(format!("Can't find who wrote it: {e}"));
                Task::none()
            }
        }
    }

    fn show_person(&mut self, who: Sender) -> Task<Message> {
        let known = match who {
            Sender::User(id) => self.users.contains_key(&id),
            Sender::Chat(id) => self.chats.contains_key(&id),
        };
        if !known {
            self.error("Telegram doesn't say who it is");
            return Task::none();
        }
        let shown = self.show_profile();
        // It says itself why it can't.
        if !self.profile_visible() || self.profile_row.is_none() {
            return shown;
        }
        self.shared = None;
        self.profile_row = Some(ProfileRow::Photo);
        // The chat's own profile says more: how many messages, since when.
        let chat = self.open.as_ref().map(|open| self.chat_subject(open.id));
        self.person = Some(who).filter(|_| chat != Some(who));
        view::reveal_profile_row(ProfileRow::Photo)
    }

    /// `i` or Enter on "Open chat": the chat with the person; `Ctrl-o` comes
    /// back to the message.
    pub(super) fn open_person_chat(&mut self) -> Task<Message> {
        let (Some(who), Some(open)) = (self.person, &self.open) else {
            return Task::none();
        };
        let Some(from) = open.current().map(|m| (m.chat_id, m.id)) else {
            return Task::none();
        };
        let opened = move |result| Message::GoTo { from, msg_id: None, result };
        match who {
            Sender::User(id) => Task::perform(tg::private_chat(id), opened),
            Sender::Chat(id) => Task::perform(tg::load_chat(id), opened),
        }
    }
}
