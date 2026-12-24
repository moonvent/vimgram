//! Your own profile: the name, the bio and the photo.

use super::*;
use crate::tg::account::{self, NAME_MAX};

/// Rows of your own profile that can be changed, and with which command.
const EDITABLE: [(&str, &str); 3] = [("First name", "firstname"), ("Last name", "lastname"), ("About", "bio")];

impl App {
    pub fn is_me(&self, chat_id: i64) -> bool {
        self.me != 0 && self.chats.get(&chat_id).is_some_and(|chat| chat.kind == ChatKind::Private(self.me))
    }

    fn own_name(&self) -> (String, String) {
        self.users.get(&self.me).map(|user| (user.first_name.clone(), user.last_name.clone())).unwrap_or_default()
    }

    /// `:me`: your own profile, on the chat with yourself.
    pub(super) fn open_own_profile(&mut self) -> Task<Message> {
        if self.me == 0 {
            self.error("Not signed in yet");
            return Task::none();
        }
        Task::perform(tg::private_chat(self.me), Message::OwnChat)
    }

    pub(super) fn on_own_chat(&mut self, result: Result<i64, String>) -> Task<Message> {
        match result {
            Ok(chat_id) => {
                let opened = self.open_chat_at(chat_id, None);
                self.mode = Mode::Normal;
                self.shared = None;
                Task::batch([opened, self.show_profile()])
            }
            Err(e) => {
                self.error(e);
                Task::none()
            }
        }
    }

    pub fn own_row_editable(&self, row: ProfileRow) -> bool {
        self.open.as_ref().is_some_and(|open| self.is_me(open.id))
            && match row {
                ProfileRow::Photo => true,
                ProfileRow::Field(label) => EDITABLE.iter().any(|(name, _)| *name == label),
            }
    }

    /// `c` or Enter on a row of your own profile: change it.
    pub(super) fn edit_profile_row(&mut self, row: ProfileRow) -> Option<Task<Message>> {
        if !self.own_row_editable(row) {
            return None;
        }
        let label = match row {
            ProfileRow::Photo => return Some(self.pick_avatar()),
            ProfileRow::Field(label) => label,
        };
        let (_, command) = EDITABLE.iter().find(|(name, _)| *name == label)?;
        // Not over what is there but unknown yet.
        if *command == "bio" && !matches!(self.profile.as_ref().and_then(|p| p.details.as_ref()), Some(Ok(_))) {
            self.error("Your profile isn't loaded yet");
            return Some(Task::none());
        }
        let now = view::profile_fields(self)
            .into_iter()
            .find_map(|(name, value)| (name == label).then(|| value.ok()).flatten())
            .unwrap_or_default();
        self.cmdline.set(&format!("{command} {}", now.replace('\n', " ")));
        self.profile_row = None;
        self.mode = Mode::Command;
        self.refresh_completion();
        Some(Task::none())
    }

    /// `:firstname`, `:lastname`, `:bio`; `-` clears what may be empty.
    pub(super) fn account_command(&mut self, command: &str, arg: Option<&str>) -> Task<Message> {
        let Some(value) = arg else {
            self.error(match command {
                "firstname" => "Usage: :firstname Name",
                "lastname" => "Usage: :lastname Name, or - for none",
                _ => "Usage: :bio About you, or - for none",
            });
            return Task::none();
        };
        if self.me == 0 {
            self.error("Not signed in yet");
            return Task::none();
        }
        let value = if value == "-" { "" } else { value }.to_owned();
        if command == "bio" {
            return Task::perform(account::set_bio(value), |result| Message::AccountChanged("Bio", result));
        }
        if value.chars().count() > NAME_MAX {
            self.error(format!("A name has at most {NAME_MAX} characters"));
            return Task::none();
        }
        let (first, last) = self.own_name();
        let (first, last) = if command == "firstname" { (value, last) } else { (first, value) };
        if first.is_empty() {
            self.error("The first name can't be empty");
            return Task::none();
        }
        Task::perform(account::set_name(first, last), |result| Message::AccountChanged("Name", result))
    }

    pub(super) fn pick_avatar(&mut self) -> Task<Message> {
        Task::perform(
            async {
                rfd::AsyncFileDialog::new()
                    .set_title("Your new profile photo")
                    .add_filter("Pictures", &["jpg", "jpeg", "png", "webp"])
                    .pick_file()
                    .await
                    .map(|file| file.path().to_path_buf())
            },
            Message::AvatarPicked,
        )
    }

    pub(super) fn set_avatar(&mut self, path: PathBuf) -> Task<Message> {
        if !path.is_file() {
            self.error(format!("No such file: {}", path.display()));
            return Task::none();
        }
        self.info("Uploading the photo…");
        Task::perform(account::set_avatar(path), |result| Message::AccountChanged("Photo", result))
    }

    pub(super) fn on_account_changed(&mut self, what: &str, result: Result<(), String>) -> Task<Message> {
        match result {
            Ok(()) => {
                self.info(format!("{what} changed"));
                // Loaded anew by `sync_profile`.
                if self.open.as_ref().is_some_and(|open| self.is_me(open.id)) {
                    self.profile = None;
                }
                return self.load_settings();
            }
            Err(e) => self.error(format!("{what} not changed: {e}")),
        }
        Task::none()
    }
}
