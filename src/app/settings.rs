//! The settings screen (`g,`, `:settings`): your profile, folders, two-step
//! verification, blocked people, devices, Premium and Stars.

use tdlib_rs::enums::InternalLinkType;
use tdlib_rs::types::{ChatFolder, Session, Sessions};

use super::*;
use crate::tg::account::{self, NAME_MAX};
use crate::tg::settings::{
    self as api, Birthday, FOLDER_NAME_MAX, FolderEdit, FolderRule, OwnProfile, PasswordInfo, Premium, StarPlan, StarsPage,
};
use crate::tg::stars::fmt_stars;

/// What Vimgram offers to end idle sessions after, in days.
const IDLE_DAYS: [i32; 5] = [7, 30, 91, 182, 365];
const PREMIUM_SITE: &str = "https://telegram.org/premium";
/// Telegram's own shop for Stars.
const STARS_SHOP: &str = "https://fragment.com/stars";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Profile,
    Folders,
    Security,
    Blocked,
    Devices,
    Premium,
    Stars,
}

impl Tab {
    pub const ALL: [Self; 7] =
        [Self::Profile, Self::Folders, Self::Security, Self::Blocked, Self::Devices, Self::Premium, Self::Stars];

    pub fn title(self) -> &'static str {
        match self {
            Self::Profile => "Profile",
            Self::Folders => "Folders",
            Self::Security => "Security",
            Self::Blocked => "Blocked",
            Self::Devices => "Devices",
            Self::Premium => "Premium",
            Self::Stars => "Stars",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        let name = name.to_lowercase();
        Self::ALL.into_iter().find(|tab| !name.is_empty() && tab.title().to_lowercase().starts_with(&name))
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|&tab| tab == self).unwrap_or(0)
    }
}

/// Never printed.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Secret(String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("…")
    }
}

/// What lets the password be changed: the old one (empty: there is none),
/// or the code sent to the recovery email.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Proof {
    Old(Secret),
    Code(Secret),
}

/// What the password is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Change,
    TurnOff,
    Email,
}

/// Something typed in; most of the password ones lead to the next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    FirstName,
    LastName,
    Bio,
    Username,
    Birthday,
    NewFolder,
    RenameFolder(i32),
    Password(Purpose),
    NewPassword(Proof),
    RepeatPassword(Proof, Secret),
    PasswordHint(Proof, Secret),
    /// With the first password; may stay empty.
    FirstEmail { new: Secret, hint: String },
    NewEmail(Secret),
    /// Where the code went.
    EmailCode(String),
    ForgotCode(String),
    LoginEmail,
    LoginCode(String),
    NewDevice,
}

impl Ask {
    pub fn title(&self) -> &'static str {
        match self {
            Self::FirstName => "First name",
            Self::LastName => "Last name",
            Self::Bio => "About you",
            Self::Username => "Username",
            Self::Birthday => "Birthday",
            Self::NewFolder => "New folder",
            Self::RenameFolder(_) => "Name of the folder",
            Self::Password(_) => "Your password now",
            Self::NewPassword(_) => "New password",
            Self::RepeatPassword(..) => "The new password again",
            Self::PasswordHint(..) => "Hint for the password",
            Self::FirstEmail { .. } | Self::NewEmail(_) => "Recovery email",
            Self::EmailCode(_) | Self::ForgotCode(_) | Self::LoginCode(_) => "Code from the email",
            Self::LoginEmail => "Login email",
            Self::NewDevice => "Sign in on a new device",
        }
    }

    pub fn about(&self) -> String {
        match self {
            Self::FirstName => format!("Up to {NAME_MAX} characters."),
            Self::LastName => format!("Up to {NAME_MAX} characters; empty: none."),
            Self::Bio => "A line about you; empty: none.".into(),
            Self::Username => {
                "5 to 32 characters: a–z, 0–9 and _. People find you by it without your phone number. Empty: none.".into()
            }
            Self::Birthday => "Day, month and year: 31.12.1990. Without the year nobody learns it. Empty: none.".into(),
            Self::NewFolder => format!("Its name, up to {FOLDER_NAME_MAX} characters. Then you pick the chats."),
            Self::RenameFolder(_) => format!("Up to {FOLDER_NAME_MAX} characters."),
            Self::Password(Purpose::Change) => "To change it.".into(),
            Self::Password(Purpose::TurnOff) => "To turn two-step verification off.".into(),
            Self::Password(Purpose::Email) => "To change the recovery email.".into(),
            Self::NewPassword(_) => "Asked after the login code whenever you sign in on a new device.".into(),
            Self::RepeatPassword(..) => "To be sure there is no typo in it.".into(),
            Self::PasswordHint(..) => "Shown to anyone who is asked for the password; may be empty.".into(),
            Self::FirstEmail { .. } => {
                "A forgotten password is reset through it. Empty: none, and then a forgotten password can't be restored.".into()
            }
            Self::NewEmail(_) => "A forgotten password is reset through it.".into(),
            Self::EmailCode(at) | Self::ForgotCode(at) | Self::LoginCode(at) => format!("Sent to {at}"),
            Self::LoginEmail => "Login codes come there instead of SMS.".into(),
            Self::NewDevice => "On the new device open Telegram, choose to log in by QR code, and take a picture or a \
                                screenshot of the code. Paste it here with Ctrl-V, or type the path of the picture. \
                                The link in the code (tg://login?token=…) will do too."
                .into(),
        }
    }

    pub fn masked(&self) -> bool {
        matches!(self, Self::Password(_) | Self::NewPassword(_) | Self::RepeatPassword(..))
    }

    fn may_be_empty(&self) -> bool {
        matches!(
            self,
            Self::LastName | Self::Bio | Self::Username | Self::Birthday | Self::PasswordHint(..) | Self::FirstEmail { .. }
        )
    }
}

pub struct Prompt {
    pub ask: Ask,
    pub input: Input,
    pub error: Option<String>,
    /// Telegram is answering.
    pub busy: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickFor {
    Channel,
    Block,
    NewFolder(String),
    Include(i32),
    Exclude(i32),
}

/// Choosing chats from a list narrowed by typing.
pub struct ChatPicker {
    pub purpose: PickFor,
    pub filter: Input,
    /// All there is to choose from; what was marked at first comes first.
    chats: Vec<i64>,
    pub marked: Vec<i64>,
    pub cursor: usize,
    pub top: usize,
}

impl ChatPicker {
    pub fn many(&self) -> bool {
        matches!(self.purpose, PickFor::NewFolder(_) | PickFor::Include(_) | PickFor::Exclude(_))
    }

    pub fn title(&self) -> String {
        match &self.purpose {
            PickFor::Channel => "The channel shown in your profile".into(),
            PickFor::Block => "Whom to block".into(),
            PickFor::NewFolder(name) => format!("Chats in “{name}”"),
            PickFor::Include(_) => "Chats always in the folder".into(),
            PickFor::Exclude(_) => "Chats never in the folder".into(),
        }
    }
}

type Load<T> = Option<Result<T, String>>;

/// A folder opened to change what is in it.
pub struct FolderPage {
    pub id: i32,
    data: Load<ChatFolder>,
}

pub struct Settings {
    pub tab: Tab,
    /// Among `App::settings_rows`.
    pub cursor: usize,
    pub top: usize,
    pub prompt: Option<Prompt>,
    pub picker: Option<ChatPicker>,
    pub folder: Option<FolderPage>,
    /// Answers to older questions are dropped.
    request: u64,
    serial: u64,
    /// Asked once what there is now is loaded.
    waiting: Option<Ask>,
    pub loading: bool,
    profile: Load<OwnProfile>,
    /// And whether a login email may be set though there is none.
    security: Load<(PasswordInfo, bool)>,
    blocked: Load<(usize, Vec<Sender>)>,
    devices: Load<Sessions>,
    premium: Load<Premium>,
    stars: Load<StarsPage>,
    plans: Load<Vec<StarPlan>>,
}

impl Settings {
    fn new(tab: Tab, request: u64) -> Self {
        Self {
            tab,
            cursor: 0,
            top: 0,
            prompt: None,
            picker: None,
            folder: None,
            request,
            serial: request,
            waiting: None,
            loading: false,
            profile: None,
            security: None,
            blocked: None,
            devices: None,
            premium: None,
            stars: None,
            plans: None,
        }
    }

    /// Something is being typed.
    pub fn typing(&self) -> bool {
        self.prompt.is_some() || self.picker.is_some()
    }
}

#[derive(Debug, Clone)]
pub enum Loaded {
    Profile(Result<OwnProfile, String>),
    Folder(i32, Result<ChatFolder, String>),
    Security(Result<(PasswordInfo, bool), String>),
    Blocked(usize, Result<(usize, Vec<Sender>), String>),
    Devices(Result<Sessions, String>),
    Premium(Result<Premium, String>),
    Stars(bool, Result<StarsPage, String>),
    Plans(Result<Vec<StarPlan>, String>),
    Channels(Result<Vec<i64>, String>),
}

/// How a question went.
#[derive(Debug, Clone)]
pub enum Outcome {
    Next(Ask),
    Done(String),
    /// The link in the code of a new device.
    Device(String),
}

#[derive(Debug, Clone)]
pub enum Event {
    Open(Tab),
    Close,
    /// A click on a row, then on one of its buttons.
    Row(usize),
    Act(Act),
    Submit,
    PickRow(usize),
    /// The picker is done.
    Save,
    Loaded { request: u64, what: Loaded },
    Asked { serial: u64, result: Result<Outcome, String> },
    /// Something was changed: what to say.
    Did(Result<String, String>),
    FolderMade(Result<i32, String>),
}

/// What a row or a key of the screen does.
#[derive(Debug, Clone)]
pub enum Act {
    Ask(Ask),
    /// As if typed.
    Put(Ask, String),
    Photo,
    Copy(String),
    /// First a question; only `y` answers it.
    Sure { question: String, yes: &'static str, then: Box<Act> },
    PickChannel,
    NoChannel,
    PickBlocked,
    PickIncluded,
    PickExcluded,
    Folder(i32),
    DeleteFolder(i32),
    MoveFolder { index: usize, down: bool },
    EditFolder(FolderEdit),
    OpenChat(i64),
    Block(Sender, bool),
    More,
    ConfirmSession(i64),
    EndSession(i64),
    EndOthers,
    Calls(i64, bool),
    IdleDays(i32),
    AcceptDevice(String),
    ForgotPassword,
    ResendCode,
    ForgetEmail,
    Pay(InternalLinkType),
    Web(&'static str),
    CancelPlan(String, bool),
    Reload,
}

/// Enter among the keys of a row.
pub const ENTER: char = '\n';

/// A key, what it does in a word, and that.
pub type RowKey = (char, &'static str, Act);

/// A line of the screen.
#[derive(Default)]
pub struct Row {
    pub header: bool,
    pub title: String,
    pub value: String,
    pub avatar: Option<Sender>,
    /// The value is something bad.
    pub warn: bool,
    pub keys: Vec<RowKey>,
}

impl Row {
    fn header(title: impl Into<String>) -> Self {
        Self { header: true, title: title.into(), ..Self::default() }
    }

    fn new(title: impl Into<String>, value: impl Into<String>) -> Self {
        Self { title: title.into(), value: value.into(), ..Self::default() }
    }

    fn of(sender: Sender, title: &str, value: impl Into<String>) -> Self {
        Self { avatar: Some(sender), ..Self::new(title, value) }
    }

    fn key(mut self, key: char, verb: &'static str, act: Act) -> Self {
        self.keys.push((key, verb, act));
        self
    }

    fn key_if(self, on: bool, key: char, verb: &'static str, act: Act) -> Self {
        if on { self.key(key, verb, act) } else { self }
    }

    fn error(e: &str) -> Self {
        Self { warn: true, ..Self::new("Could not load", e) }.key(ENTER, "try again", Act::Reload)
    }
}

fn sure(question: String, yes: &'static str, then: Act) -> Act {
    Act::Sure { question, yes, then: Box::new(then) }
}

/// The error or "Loading…" of what isn't there, or what is.
fn loaded<'a, T>(data: &'a Load<T>, rows: &mut Vec<Row>) -> Option<&'a T> {
    match data {
        Some(Ok(data)) => Some(data),
        Some(Err(e)) => {
            rows.push(Row::error(e));
            None
        }
        None => {
            rows.push(Row::new("Loading…", ""));
            None
        }
    }
}

/// The next number of days `end idle sessions` offers.
fn next_idle(days: i32) -> i32 {
    IDLE_DAYS.into_iter().find(|&d| d > days).unwrap_or(IDLE_DAYS[0])
}

fn days(n: i32) -> String {
    match n {
        7 => "a week".into(),
        30 | 31 => "a month".into(),
        90..=92 => "3 months".into(),
        180..=183 => "6 months".into(),
        365 | 366 => "a year".into(),
        1 => "a day".into(),
        n => format!("{n} days"),
    }
}

fn months(n: i32) -> String {
    match n {
        1 => "1 month".into(),
        12 => "1 year".into(),
        n if n % 12 == 0 => format!("{} years", n / 12),
        n => format!("{n} months"),
    }
}

/// `@name`, `t.me/name` and `https://t.me/name` are all `name`.
fn bare_username(text: &str) -> &str {
    let text = text.trim();
    let text = text.strip_prefix("https://").unwrap_or(text);
    text.strip_prefix("t.me/").unwrap_or(text).trim_start_matches('@').trim_end_matches('/')
}

fn device_row(s: &Session) -> Row {
    let app = format!("{} {}", s.application_name, s.application_version);
    let mut title = app.trim().to_owned();
    for more in [&s.device_model, &s.system_version] {
        if !more.is_empty() {
            title.push_str(" · ");
            title.push_str(more);
        }
    }
    let mut value = Vec::new();
    if s.is_unconfirmed {
        value.push("New, was it you?".to_owned());
    }
    if s.is_password_pending {
        value.push("Stopped at the password".to_owned());
    }
    value.push(if s.is_current { "This device".into() } else { view::fmt_datetime(s.last_active_date) });
    value.extend([&s.location, &s.ip_address].into_iter().filter(|v| !v.is_empty()).cloned());
    if !s.is_official_application {
        value.push("unofficial app".into());
    }
    if !s.can_accept_calls {
        value.push("no calls".into());
    }
    let calls = if s.can_accept_calls { "no calls" } else { "take calls" };
    let end = sure(format!("Sign out {title}?"), "sign it out", Act::EndSession(s.id));
    Row { warn: s.is_unconfirmed || s.is_password_pending, ..Row::new(title, value.join(" · ")) }
        .key_if(s.is_unconfirmed, ENTER, "it was me", Act::ConfirmSession(s.id))
        .key('c', calls, Act::Calls(s.id, !s.can_accept_calls))
        .key_if(!s.is_current, 'd', "sign out", end)
}

impl App {
    // ---- what is on the screen -----------------------------------------

    fn person(&self, sender: Sender, value: impl Into<String>) -> Row {
        Row::of(sender, self.sender_name(sender), value)
    }

    fn chat_row(&self, chat_id: i64) -> Row {
        let kind = match self.chats.get(&chat_id).map(|chat| chat.kind) {
            Some(ChatKind::Private(id)) if id == self.me => "Saved Messages",
            Some(ChatKind::Private(id)) if self.users.get(&id).is_some_and(|user| user.bot) => "Bot",
            Some(ChatKind::Private(_)) => "Person",
            Some(ChatKind::Channel) => "Channel",
            Some(_) => "Group",
            None => "",
        };
        let name = self.chat_username(chat_id).map(|name| format!(" · @{name}")).unwrap_or_default();
        self.person(Sender::Chat(chat_id), format!("{kind}{name}"))
    }

    /// What is on the chosen tab.
    pub fn settings_rows(&self) -> Vec<Row> {
        let Some(s) = &self.settings else { return Vec::new() };
        let mut rows = Vec::new();
        match s.tab {
            Tab::Profile => self.profile_rows(s, &mut rows),
            Tab::Folders => match &s.folder {
                Some(page) => self.folder_rows(page, &mut rows),
                None => self.folder_list_rows(&mut rows),
            },
            Tab::Security => security_rows(s, &mut rows),
            Tab::Blocked => {
                if let Some((total, senders)) = loaded(&s.blocked, &mut rows) {
                    for &who in senders {
                        rows.push(self.person(who, self.sender_username(who)).key('d', "unblock", Act::Block(who, false)));
                    }
                    if senders.is_empty() {
                        rows.push(Row::new("Nobody is blocked", "Blocked people can't write to you or call you"));
                    } else if senders.len() < *total {
                        rows.push(Row::new("More…", format!("{} of {total}", senders.len())).key(ENTER, "show", Act::More));
                    }
                }
            }
            Tab::Devices => {
                if let Some(found) = loaded(&s.devices, &mut rows) {
                    let others = found.sessions.iter().filter(|s| !s.is_current).count();
                    for (i, session) in found.sessions.iter().enumerate() {
                        if i == 1 {
                            rows.push(Row::header("Other devices"));
                        }
                        rows.push(device_row(session));
                    }
                    rows.push(Row::header("All of them"));
                    if others > 0 {
                        let all = sure(format!("Sign out all other devices ({others})?"), "sign them out", Act::EndOthers);
                        rows.push(Row::new("Sign out all others", "Only this device stays").key(ENTER, "sign out", all));
                    }
                    let idle = found.inactive_session_ttl_days;
                    let next = Act::IdleDays(next_idle(idle));
                    rows.push(Row::new("Sign out idle devices after", days(idle)).key(ENTER, "change", next));
                }
            }
            Tab::Premium => self.premium_rows(s, &mut rows),
            Tab::Stars => self.star_rows(s, &mut rows),
        }
        rows
    }

    fn sender_username(&self, who: Sender) -> String {
        let name = match who {
            Sender::User(id) => self.users.get(&id).and_then(|user| user.username.as_deref()),
            Sender::Chat(id) => self.chat_username(id),
        };
        name.map(|name| format!("@{name}")).unwrap_or_default()
    }

    fn profile_rows(&self, s: &Settings, rows: &mut Vec<Row>) {
        let Some(user) = self.users.get(&self.me) else {
            rows.push(Row::new("Loading…", ""));
            return;
        };
        let or_none = |text: &str| if text.is_empty() { "Not set".to_owned() } else { text.to_owned() };
        let premium = if user.premium { "Telegram Premium" } else { "" };
        rows.push(Row::of(Sender::User(self.me), &user.name, premium).key(ENTER, "change the photo", Act::Photo));
        rows.push(Row::new("First name", &user.first_name).key(ENTER, "change", Act::Ask(Ask::FirstName)));
        rows.push(
            Row::new("Last name", or_none(&user.last_name))
                .key(ENTER, "change", Act::Ask(Ask::LastName))
                .key_if(!user.last_name.is_empty(), 'x', "clear", Act::Put(Ask::LastName, String::new())),
        );
        if !user.phone.is_empty() {
            let phone = format!("+{}", user.phone.trim_start_matches('+'));
            rows.push(Row::new("Phone", phone.as_str()).key('y', "copy", Act::Copy(phone.clone())));
        }
        let Some(own) = loaded(&s.profile, rows) else { return };
        rows.push(
            Row::new("About", or_none(&own.bio))
                .key(ENTER, "change", Act::Ask(Ask::Bio))
                .key_if(!own.bio.is_empty(), 'x', "clear", Act::Put(Ask::Bio, String::new())),
        );
        let (shown, link) = match own.username.as_str() {
            "" => ("Not set".into(), String::new()),
            name => (format!("@{name} · t.me/{name}"), format!("https://t.me/{name}")),
        };
        let mut username = Row::new("Username", shown).key(ENTER, "change", Act::Ask(Ask::Username));
        if let Some(drop) = self.drop_username() {
            username = username.key('y', "copy the link", Act::Copy(link)).key('x', "remove", drop);
        }
        rows.push(username);
        let birthday = own.birthday.map_or_else(|| "Not set".into(), |day| day.to_string());
        rows.push(
            Row::new("Birthday", birthday)
                .key(ENTER, "change", Act::Ask(Ask::Birthday))
                .key_if(own.birthday.is_some(), 'x', "clear", Act::Put(Ask::Birthday, String::new())),
        );
        let channel = match own.channel {
            Some(id) => self.sender_name(Sender::Chat(id)),
            None => "Not set",
        };
        rows.push(
            Row { avatar: own.channel.map(Sender::Chat), ..Row::new("Channel in the profile", channel) }
                .key(ENTER, "choose", Act::PickChannel)
                .key_if(own.channel.is_some(), 'x', "clear", Act::NoChannel),
        );
    }

    fn folder_list_rows(&self, rows: &mut Vec<Row>) {
        for (index, folder) in self.folders.iter().enumerate() {
            let unread = self.folder_unread.get(&folder.key).copied().unwrap_or(0);
            let unread = if unread > 0 { format!("{unread} unread") } else { "Nothing unread".to_owned() };
            let name = format!("{} {}", folder.icon, folder.name);
            let row = match folder.key {
                ListKey::Archive => continue,
                ListKey::Main => Row::new(name, format!("{unread} · every chat but the archived")),
                ListKey::Folder(id) => {
                    let delete = sure(
                        format!("Delete the folder {}? Its chats stay.", folder.name),
                        "delete",
                        Act::DeleteFolder(id),
                    );
                    Row::new(name, unread)
                        .key(ENTER, "chats", Act::Folder(id))
                        .key('r', "rename", Act::Ask(Ask::RenameFolder(id)))
                        .key('d', "delete", delete)
                }
            };
            rows.push(row.key('J', "down", Act::MoveFolder { index, down: true }).key('K', "up", Act::MoveFolder { index, down: false }));
        }
        if rows.len() < 2 {
            rows.push(Row::new("No folders yet", "A folder is a list of chats of its own").key(ENTER, "new folder", Act::Ask(Ask::NewFolder)));
        }
    }

    fn folder_rows(&self, page: &FolderPage, rows: &mut Vec<Row>) {
        let Some(folder) = loaded(&page.data, rows) else { return };
        let rule = |rule: FolderRule| {
            let on = rule.is_on(folder);
            Row::new(format!("{} {}", if on { "✓" } else { "·" }, rule.title()), if on { "On" } else { "Off" })
                .key(ENTER, if on { "turn off" } else { "turn on" }, Act::EditFolder(FolderEdit::Toggle(rule)))
        };
        let chat = |id: i64| {
            self.chat_row(id).key(ENTER, "open", Act::OpenChat(id)).key('d', "take out", Act::EditFolder(FolderEdit::Forget(id)))
        };
        let chosen = api::picked(folder);
        rows.push(Row::header(format!("Chats in it · {}", chosen.len())));
        rows.extend(chosen.into_iter().map(chat));
        rows.push(Row::new("Choose chats", "").key(ENTER, "choose", Act::PickIncluded));
        rows.push(Row::header("And all of these"));
        rows.extend(FolderRule::TAKES.map(rule));
        rows.push(Row::header("But without"));
        rows.extend(FolderRule::LEAVES.map(rule));
        rows.extend(folder.excluded_chat_ids.iter().copied().map(chat));
        rows.push(Row::new("Choose chats to leave out", "").key(ENTER, "choose", Act::PickExcluded));
    }

    fn premium_rows(&self, s: &Settings, rows: &mut Vec<Row>) {
        let have = self.users.get(&self.me).is_some_and(|user| user.premium);
        let Some(premium) = loaded(&s.premium, rows) else { return };
        let state = match premium.state.trim() {
            _ if !have => "You don't have it",
            "" => "You have it",
            state => state,
        };
        let first = Row::new("Telegram Premium", state);
        rows.push(match &premium.link {
            Some(link) if !have && premium.plans.iter().all(|plan| plan.link.is_none()) => {
                first.key(ENTER, "subscribe", Act::Pay(link.clone()))
            }
            _ => first.key(ENTER, "about it", Act::Web(PREMIUM_SITE)),
        });
        if !premium.plans.is_empty() {
            rows.push(Row::header("Subscribe"));
        }
        for plan in &premium.plans {
            let mut value = plan.price.clone();
            if plan.discount > 0 {
                value.push_str(&format!(" · {}% off", plan.discount));
            }
            if plan.current {
                value.push_str(" · yours now");
            }
            let row = Row::new(months(plan.months), value);
            rows.push(match &plan.link {
                Some(link) => row.key(ENTER, "subscribe", Act::Pay(link.clone())),
                None => row,
            });
        }
        rows.push(Row::header("What it gives"));
        rows.extend(premium.features.iter().map(|(title, about)| Row::new(*title, *about)));
        rows.push(Row::header("Without it, and with it"));
        rows.extend(premium.limits.iter().map(|(title, without, with)| {
            Row::new(*title, format!("{} → {}", tg::fmt_count(without), tg::fmt_count(with)))
        }));
    }

    fn star_rows(&self, s: &Settings, rows: &mut Vec<Row>) {
        let Some(page) = loaded(&s.stars, rows) else { return };
        rows.push(Row::new(format!("⭐ {}", page.balance), "Your Stars").key(ENTER, "buy on fragment.com", Act::Web(STARS_SHOP)));
        match &s.plans {
            Some(Ok(plans)) if plans.is_empty() => {}
            plans => {
                rows.push(Row::header("Subscriptions"));
                for plan in loaded(plans, rows).into_iter().flatten() {
                    let until = view::fmt_datetime(plan.until);
                    let state = match plan {
                        _ if plan.ended_by_bot => format!("ended by the bot, works until {until}"),
                        _ if plan.canceled => format!("canceled, works until {until}"),
                        _ if plan.short => format!("too few Stars for {until}"),
                        _ => format!("next on {until}"),
                    };
                    let name = self.sender_name(Sender::Chat(plan.chat)).to_owned();
                    let title = if plan.title.is_empty() { name } else { format!("{} · {name}", plan.title) };
                    let price = format!("{} {}", fmt_stars(plan.stars), plan.period);
                    let row = Row {
                        warn: plan.short && !plan.canceled,
                        ..Row::of(Sender::Chat(plan.chat), &title, format!("{price} · {state}"))
                    };
                    let cancel = sure(
                        format!("Cancel {title}? It works until {until}."),
                        "cancel it",
                        Act::CancelPlan(plan.id.clone(), true),
                    );
                    let renew = sure(format!("Renew {title} for {price}?"), "renew", Act::CancelPlan(plan.id.clone(), false));
                    rows.push(match plan.canceled {
                        _ if plan.ended_by_bot => row,
                        true => row.key('r', "renew", renew),
                        false => row.key('x', "cancel", cancel),
                    });
                }
            }
        }
        rows.push(Row::header("History"));
        for m in &page.moves {
            let sign = if m.gained { "+" } else { "−" };
            let refund = if m.refund { " · refund" } else { "" };
            let mut value = m.who.map(|who| format!("{} · ", self.sender_name(who))).unwrap_or_default();
            value.push_str(&format!("{}{refund}", view::fmt_datetime(m.date)));
            rows.push(Row { avatar: m.who, ..Row::new(format!("{sign}{}  {}", m.amount, m.what), value) });
        }
        if page.moves.is_empty() {
            rows.push(Row::new("Nothing yet", "Stars you get and spend show up here"));
        }
        if !page.next.is_empty() {
            rows.push(Row::new("Older…", "").key(ENTER, "show", Act::More));
        }
    }

    /// Keys that work on any row of the tab.
    pub fn settings_keys(&self) -> Vec<RowKey> {
        let Some(s) = &self.settings else { return Vec::new() };
        match (s.tab, &s.folder) {
            (Tab::Folders, Some(page)) => vec![
                ('a', "choose chats", Act::PickIncluded),
                ('e', "leave out", Act::PickExcluded),
                ('r', "rename", Act::Ask(Ask::RenameFolder(page.id))),
            ],
            (Tab::Folders, None) => vec![('a', "new folder", Act::Ask(Ask::NewFolder))],
            (Tab::Blocked, _) => vec![('a', "block someone", Act::PickBlocked)],
            (Tab::Devices, _) => vec![('a', "sign in a new device", Act::Ask(Ask::NewDevice))],
            _ => Vec::new(),
        }
    }

    /// The name of the open folder, or of the tab.
    pub fn settings_title(&self) -> &str {
        let Some(s) = &self.settings else { return "" };
        let folder = s.folder.as_ref().and_then(|page| self.folders.iter().find(|f| f.key == ListKey::Folder(page.id)));
        folder.map_or(s.tab.title(), |folder| &folder.name)
    }

    /// The chats of the picker its filter lets through.
    pub fn picker_chats(&self) -> Vec<i64> {
        let Some(picker) = self.settings.as_ref().and_then(|s| s.picker.as_ref()) else { return Vec::new() };
        let filter = picker.filter.as_str().trim().trim_start_matches('@').to_lowercase();
        let fits = |id: i64| {
            self.sender_name(Sender::Chat(id)).to_lowercase().contains(&filter)
                || self.chat_username(id).is_some_and(|name| name.to_lowercase().contains(&filter))
        };
        picker.chats.iter().copied().filter(|&id| filter.is_empty() || fits(id)).collect()
    }

    /// Photos of the rows on screen.
    pub(super) fn settings_avatars(&self) -> Vec<i32> {
        let Some(s) = &self.settings else { return Vec::new() };
        let fit = view::settings_fit(self);
        if let Some(picker) = &s.picker {
            let shown = self.picker_chats().into_iter().skip(picker.top).take(fit);
            return shown.filter_map(|id| self.sender_avatar(Sender::Chat(id))).collect();
        }
        let rows = self.settings_rows();
        rows.iter().skip(s.top).take(fit).filter_map(|row| self.sender_avatar(row.avatar?)).collect()
    }

    // ---- opening and loading -------------------------------------------

    pub(super) fn open_settings(&mut self, tab: Tab) -> Task<Message> {
        if self.auth != Auth::Ready || self.me == 0 {
            self.error("Not signed in yet");
            return Task::none();
        }
        if self.settings.as_ref().is_some_and(|s| s.tab == tab && s.folder.is_none() && !s.typing()) {
            return Task::none();
        }
        self.settings_request += 1;
        self.settings = Some(Settings::new(tab, self.settings_request));
        self.pending.clear();
        self.status = None;
        self.mode = Mode::Normal;
        self.profile_row = None;
        self.close_emoji();
        if let Some(panel) = &mut self.shared {
            panel.focused = false;
        }
        if self.viewer.is_some() {
            self.close_viewer();
        }
        self.load_settings()
    }

    /// `:settings [tab]`
    pub(super) fn settings_command(&mut self, tab: Option<&str>) -> Task<Message> {
        match tab.map_or(Some(Tab::Profile), Tab::named) {
            Some(tab) => self.open_settings(tab),
            None => {
                let names: Vec<&str> = Tab::ALL.iter().map(|tab| tab.title()).collect();
                self.error(format!("Usage: :settings [{}]", names.join("|").to_lowercase()));
                Task::none()
            }
        }
    }

    /// `:username name`, `:birthday 31.12.1990`: as typed in the settings.
    pub(super) fn put_in_settings(&mut self, ask: Ask, value: Option<&str>) -> Task<Message> {
        let opened = self.open_settings(Tab::Profile);
        if self.settings.is_none() {
            return opened;
        }
        let done = match value {
            Some(value) => self.settings_act(Act::Put(ask, if value == "-" { String::new() } else { value.to_owned() })),
            None => self.settings_act(Act::Ask(ask)),
        };
        Task::batch([opened, done])
    }

    pub(super) fn close_settings(&mut self) -> Task<Message> {
        self.forget_question();
        self.settings = None;
        self.pending.clear();
        self.view_visible()
    }

    /// The question of the settings goes with what it was asked about.
    fn forget_question(&mut self) {
        if matches!(self.confirm, Some(Confirm::Settings { .. })) {
            self.confirm = None;
        }
    }

    fn settings_task<T: Send + 'static>(
        &self,
        task: impl Future<Output = T> + Send + 'static,
        what: impl Fn(T) -> Loaded + Send + 'static,
    ) -> Task<Message> {
        let request = self.settings.as_ref().map_or(0, |s| s.request);
        Task::perform(task, move |result| Message::Settings(Event::Loaded { request, what: what(result) }))
    }

    /// Load what the tab shows, keeping what is there until it comes.
    pub(super) fn load_settings(&mut self) -> Task<Message> {
        let me = self.me;
        self.settings_request += 1;
        let Some(s) = &mut self.settings else { return Task::none() };
        s.request = self.settings_request;
        let folder = s.folder.as_ref().map(|page| page.id);
        s.loading = s.tab != Tab::Folders || folder.is_some();
        match s.tab {
            Tab::Profile => self.settings_task(api::own_profile(me), Loaded::Profile),
            Tab::Folders => match folder {
                Some(id) => self.settings_task(api::folder(id), move |result| Loaded::Folder(id, result)),
                None => Task::none(),
            },
            Tab::Security => {
                let load = async {
                    let info = api::password_info().await?;
                    let wanted = info.login_email.is_empty() && api::login_email_wanted().await;
                    Ok((info, wanted))
                };
                self.settings_task(load, Loaded::Security)
            }
            Tab::Blocked => self.settings_task(api::blocked(0), |result| Loaded::Blocked(0, result)),
            Tab::Devices => self.settings_task(api::devices(), Loaded::Devices),
            Tab::Premium => self.settings_task(api::premium(), Loaded::Premium),
            Tab::Stars => Task::batch([
                self.settings_task(api::stars_page(me, String::new()), |result| Loaded::Stars(false, result)),
                self.settings_task(api::star_plans(), Loaded::Plans),
            ]),
        }
    }

    fn on_settings_loaded(&mut self, request: u64, what: Loaded) -> Task<Message> {
        let Some(s) = self.settings.as_mut().filter(|s| s.request == request) else {
            return Task::none();
        };
        s.loading = false;
        match what {
            Loaded::Profile(result) => {
                let ask = s.waiting.take().filter(|_| result.is_ok() && !s.typing());
                s.profile = Some(result);
                if let Some(ask) = ask {
                    self.ask_setting(ask);
                }
            }
            Loaded::Folder(id, result) => {
                if let Some(page) = s.folder.as_mut().filter(|page| page.id == id) {
                    page.data = Some(result);
                }
            }
            Loaded::Security(result) => s.security = Some(result),
            Loaded::Blocked(0, result) => s.blocked = Some(result),
            Loaded::Blocked(from, Ok((total, more))) => {
                if let Some(Ok((all, senders))) = &mut s.blocked
                    && senders.len() == from
                {
                    // Nothing more came: then that was all.
                    *all = if more.is_empty() { from } else { total };
                    senders.extend(more);
                }
            }
            Loaded::Devices(result) => s.devices = Some(result),
            Loaded::Premium(result) => s.premium = Some(result),
            Loaded::Stars(false, result) => {
                if let Ok(page) = &result {
                    self.stars = Some(page.count);
                }
                s.stars = Some(result);
            }
            Loaded::Stars(true, Ok(more)) => {
                if let Some(Ok(page)) = &mut s.stars {
                    page.next = if more.next == page.next { String::new() } else { more.next };
                    page.moves.extend(more.moves);
                }
            }
            Loaded::Plans(result) => s.plans = Some(result),
            Loaded::Channels(Ok(chats)) if chats.is_empty() => {
                self.info("You have no public channel of your own to show");
            }
            Loaded::Channels(Ok(chats)) => {
                let now = s.profile.as_ref().and_then(|own| own.as_ref().ok()?.channel);
                self.pick_chats(PickFor::Channel, chats, now.into_iter().collect());
            }
            Loaded::Blocked(_, Err(e)) | Loaded::Stars(true, Err(e)) | Loaded::Channels(Err(e)) => self.error(e),
        }
        self.settle_settings();
        Task::none()
    }

    // ---- moving ----------------------------------------------------------

    /// Keep the cursor on a row there is, and that row on the screen.
    pub(super) fn settle_settings(&mut self) {
        if self.settings.is_none() {
            return;
        }
        let headers: Vec<bool> = self.settings_rows().iter().map(|row| row.header).collect();
        let fit = view::settings_fit(self).max(1);
        let Some(s) = &mut self.settings else { return };
        s.cursor = s.cursor.min(headers.len().saturating_sub(1));
        let row = |i: &usize| !headers[*i];
        if let Some(i) = (s.cursor..headers.len()).find(row).or_else(|| (0..s.cursor).rev().find(row)) {
            s.cursor = i;
        }
        // With the heading above it.
        let from = if s.cursor > 0 && headers[s.cursor - 1] { s.cursor - 1 } else { s.cursor };
        s.top = s.top.min(from).max((s.cursor + 1).saturating_sub(fit)).min(headers.len().saturating_sub(fit));
    }

    fn step_settings(&mut self, by: isize) {
        let headers: Vec<bool> = self.settings_rows().iter().map(|row| row.header).collect();
        let Some(s) = &mut self.settings else { return };
        for _ in 0..by.unsigned_abs() {
            let next = if by > 0 {
                (s.cursor + 1..headers.len()).find(|&i| !headers[i])
            } else {
                (0..s.cursor.min(headers.len())).rev().find(|&i| !headers[i])
            };
            match next {
                Some(i) => s.cursor = i,
                None => break,
            }
        }
        self.settle_settings();
    }

    fn step_picker(&mut self, by: isize) {
        let (count, fit) = (self.picker_chats().len(), view::settings_fit(self).max(1));
        if let Some(picker) = self.settings.as_mut().and_then(|s| s.picker.as_mut()) {
            picker.cursor = picker.cursor.saturating_add_signed(by).min(count.saturating_sub(1));
            picker.top = picker.top.min(picker.cursor).max((picker.cursor + 1).saturating_sub(fit));
        }
    }

    pub(super) fn scroll_settings(&mut self, steps: isize) {
        match &self.settings {
            Some(s) if s.picker.is_some() => self.step_picker(steps * 3),
            Some(s) if s.prompt.is_none() => self.step_settings(steps * 2),
            _ => {}
        }
    }

    // ---- keys --------------------------------------------------------------

    pub(super) fn key_settings(&mut self, key: &Key, physical: Physical, mods: Modifiers, text: Option<&str>) -> Task<Message> {
        let Some(s) = &mut self.settings else { return Task::none() };
        let plain = normalize(key, physical, mods);
        match plain {
            Some(NKey::Alt('a')) => return self.answer_call(),
            Some(NKey::Alt('x')) => return self.hang_up_call(None),
            Some(NKey::Alt('m')) => return self.toggle_call_mic(),
            Some(NKey::Alt('p')) => return self.toggle_pause(),
            _ => {}
        }
        if let Some(prompt) = &mut s.prompt {
            // Not changed under an answer on its way; Esc still leaves.
            if prompt.busy && plain != Some(NKey::Esc) {
                return Task::none();
            }
            match edit(&mut prompt.input, key, physical, mods, text) {
                Edit::Submit => return self.submit_prompt(),
                Edit::Cancel => self.drop_prompt(),
                Edit::Paste => return self.read_clipboard(PasteTarget::Settings),
                Edit::Changed => prompt.error = None,
                Edit::Ignored => {}
            }
            return Task::none();
        }
        if let Some(picker) = &mut s.picker {
            match plain {
                Some(NKey::Down | NKey::Ctrl('n')) => self.step_picker(1),
                Some(NKey::Up | NKey::Ctrl('p')) => self.step_picker(-1),
                Some(NKey::Ctrl('d')) => self.step_picker(8),
                Some(NKey::Tab) => {
                    self.mark_picked();
                    self.step_picker(1);
                }
                _ => match edit(&mut picker.filter, key, physical, mods, text) {
                    Edit::Submit => return self.finish_picker(),
                    Edit::Cancel => s.picker = None,
                    Edit::Paste => return self.read_clipboard(PasteTarget::Settings),
                    Edit::Changed => {
                        (picker.cursor, picker.top) = (0, 0);
                    }
                    Edit::Ignored => {}
                },
            }
            return Task::none();
        }
        let Some(key) = plain else { return Task::none() };
        self.status = None;
        let page = (view::settings_fit(self) / 2).max(1) as isize;
        // The row's own keys win over those of the tab.
        let wanted = match key {
            NKey::Enter | NKey::Char('o') => Some(ENTER),
            NKey::Char(c) => Some(c),
            _ => None,
        };
        let row = self.settings_row();
        let found = row.into_iter().flat_map(|row| row.keys).chain(self.settings_keys()).find(|(key, ..)| Some(*key) == wanted);
        if let Some((_, _, act)) = found {
            return self.settings_act(act);
        }
        match key {
            NKey::Char(c @ '1'..='7') => return self.settings_tab(Tab::ALL[c as usize - '1' as usize]),
            NKey::Tab | NKey::Char('l') | NKey::Right => return self.cycle_settings(1),
            NKey::Char('h') | NKey::Left if self.settings_back() => {}
            NKey::Char('h') | NKey::Left => return self.cycle_settings(-1),
            NKey::Char('j') | NKey::Down | NKey::Ctrl('n') => self.step_settings(1),
            NKey::Char('k') | NKey::Up | NKey::Ctrl('p') => self.step_settings(-1),
            NKey::Ctrl('d') => self.step_settings(page),
            NKey::Ctrl('u') => self.step_settings(-page),
            NKey::Char('g') => self.step_settings(isize::MIN + 1),
            NKey::Char('G') => self.step_settings(isize::MAX),
            NKey::Char('R') => return self.load_settings(),
            NKey::Char('y') => {
                if let Some(value) = self.settings_row().map(|row| row.value).filter(|value| !value.is_empty()) {
                    return self.settings_act(Act::Copy(value));
                }
            }
            NKey::Char(':') => return self.act(Action::Command),
            NKey::Esc | NKey::Char('q') if !self.settings_back() => return self.close_settings(),
            _ => {}
        }
        Task::none()
    }

    fn settings_row(&self) -> Option<Row> {
        let cursor = self.settings.as_ref()?.cursor;
        self.settings_rows().into_iter().nth(cursor)
    }

    /// The keys that do something now, for the status line.
    pub fn settings_hint(&self) -> Vec<(String, &'static str)> {
        let Some(s) = &self.settings else { return Vec::new() };
        let own = |keys: &[(&str, &'static str)]| keys.iter().map(|(key, what)| ((*key).to_owned(), *what)).collect();
        if s.prompt.is_some() {
            return own(&[("Enter", "go on"), ("Ctrl-V", "paste"), ("Esc", "cancel")]);
        }
        if let Some(picker) = &s.picker {
            return if picker.many() {
                own(&[("type", "to find"), ("↑/↓", "move"), ("Tab", "mark"), ("Enter", "save"), ("Esc", "cancel")])
            } else {
                own(&[("type", "to find"), ("↑/↓", "move"), ("Enter", "choose"), ("Esc", "cancel")])
            };
        }
        let mut keys: Vec<(String, &str)> = own(&[("j/k", "move"), ("h/l", "tab")]);
        keys.extend(
            self.settings_row().into_iter().flat_map(|row| row.keys).chain(self.settings_keys()).map(|(key, verb, _)| (key_name(key), verb)),
        );
        keys.push(("Esc".into(), if s.folder.is_some() { "back" } else { "close" }));
        keys
    }

    fn settings_tab(&mut self, tab: Tab) -> Task<Message> {
        self.forget_question();
        let Some(s) = &mut self.settings else { return self.open_settings(tab) };
        if s.tab == tab && s.folder.is_none() && !s.typing() {
            return Task::none();
        }
        (s.tab, s.cursor, s.top) = (tab, 0, 0);
        (s.prompt, s.picker, s.folder) = (None, None, None);
        s.serial += 1;
        let load = self.load_settings();
        self.settle_settings();
        load
    }

    fn cycle_settings(&mut self, by: isize) -> Task<Message> {
        let Some(tab) = self.settings.as_ref().map(|s| s.tab) else { return Task::none() };
        let next = (tab.index() as isize + by).rem_euclid(Tab::ALL.len() as isize) as usize;
        self.settings_tab(Tab::ALL[next])
    }

    /// From a folder back to all of them; false: nowhere to go back to.
    fn settings_back(&mut self) -> bool {
        let Some(id) = self.settings.as_mut().and_then(|s| s.folder.take()).map(|page| page.id) else {
            return false;
        };
        let at = self.folders.iter().filter(|f| f.key != ListKey::Archive).position(|f| f.key == ListKey::Folder(id));
        if let Some(s) = &mut self.settings {
            (s.cursor, s.top) = (at.unwrap_or(0), 0);
        }
        self.settle_settings();
        true
    }

    // ---- events ------------------------------------------------------------

    pub(super) fn on_settings(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::Open(tab) => return self.settings_tab(tab),
            Event::Close => return self.close_settings(),
            Event::Row(index) => {
                self.status = None;
                if let Some(s) = &mut self.settings {
                    s.cursor = index;
                }
                self.settle_settings();
            }
            // Not past a question waiting for its answer.
            Event::Act(act) if self.confirm.is_none() => return self.settings_act(act),
            Event::Act(_) => {}
            Event::Submit => return self.submit_prompt(),
            Event::Save => return self.finish_picker(),
            Event::PickRow(index) => {
                let many = self.settings.as_mut().and_then(|s| s.picker.as_mut()).map(|picker| {
                    picker.cursor = index;
                    picker.many()
                });
                match many {
                    Some(true) => self.mark_picked(),
                    Some(false) => return self.finish_picker(),
                    None => {}
                }
            }
            Event::Loaded { request, what } => return self.on_settings_loaded(request, what),
            Event::Asked { serial, result } => return self.on_asked(serial, result),
            Event::Did(Ok(words)) => {
                self.info(words);
                return self.load_settings();
            }
            Event::Did(Err(e)) => {
                self.error(e);
                // What was shown may have been old.
                return self.load_settings();
            }
            Event::FolderMade(Ok(id)) => {
                self.info("Folder created");
                return self.settings_act(Act::Folder(id));
            }
            Event::FolderMade(Err(e)) => self.error(format!("Folder not created: {e}")),
        }
        Task::none()
    }

    /// Runs something and says how it went.
    fn settings_did(&self, task: impl Future<Output = Result<(), String>> + Send + 'static, words: impl Into<String>) -> Task<Message> {
        let words = words.into();
        Task::perform(task, move |result| Message::Settings(Event::Did(result.map(|()| words.clone()))))
    }

    pub(super) fn settings_act(&mut self, act: Act) -> Task<Message> {
        let Some(s) = &mut self.settings else { return Task::none() };
        match act {
            Act::Ask(ask) => self.ask_setting(ask),
            Act::Put(ask, value) => return self.answer_setting(ask, &value),
            Act::Photo => return self.pick_avatar(),
            Act::Copy(text) => {
                self.info(format!("Copied {text}"));
                return iced::clipboard::write(text);
            }
            Act::Sure { question, yes, then } => {
                self.status = None;
                self.confirm = Some(Confirm::Settings { question, yes, then });
            }
            Act::PickChannel => {
                self.info("Looking for your channels…");
                return self.settings_task(api::own_channels(), Loaded::Channels);
            }
            Act::NoChannel => return self.settings_did(api::set_channel(None), "No channel in your profile now"),
            Act::PickBlocked => {
                let blocked: Vec<Sender> = match &s.blocked {
                    Some(Ok((_, senders))) => senders.clone(),
                    _ => Vec::new(),
                };
                let me = self.me;
                let people = self.all_chats().into_iter().filter(|id| match self.chats[id].kind {
                    ChatKind::Private(user) => user != me && !blocked.contains(&Sender::User(user)),
                    _ => false,
                });
                let people = people.collect();
                self.pick_chats(PickFor::Block, people, Vec::new());
            }
            Act::PickIncluded | Act::PickExcluded => {
                let Some(FolderPage { id, data: Some(Ok(folder)) }) = &s.folder else { return Task::none() };
                let (purpose, marked) = if matches!(act, Act::PickIncluded) {
                    (PickFor::Include(*id), api::picked(folder))
                } else {
                    (PickFor::Exclude(*id), folder.excluded_chat_ids.clone())
                };
                self.pick_chats(purpose, self.all_chats(), marked);
            }
            Act::Folder(id) => {
                s.folder = Some(FolderPage { id, data: None });
                (s.cursor, s.top) = (0, 0);
                return self.load_settings();
            }
            Act::DeleteFolder(id) => return self.settings_did(api::delete_folder(id), "Folder deleted, its chats stay"),
            Act::MoveFolder { index, down } => return self.move_folder(index, down),
            Act::EditFolder(edit) => {
                let Some(id) = s.folder.as_ref().map(|page| page.id) else { return Task::none() };
                return self.edit_folder(id, edit);
            }
            Act::OpenChat(id) => {
                self.settings = None;
                return self.open_chat_at(id, None);
            }
            Act::Block(who, block) => {
                let words = format!("{} is {}", self.sender_name(who), if block { "blocked" } else { "not blocked any more" });
                return self.settings_did(api::set_blocked(who, block), words);
            }
            Act::More => {
                s.loading = true;
                let me = self.me;
                return match (s.tab, &s.blocked, &s.stars) {
                    (Tab::Blocked, Some(Ok((_, senders))), _) => {
                        let from = senders.len();
                        self.settings_task(api::blocked(from), move |result| Loaded::Blocked(from, result))
                    }
                    (Tab::Stars, _, Some(Ok(page))) => {
                        let next = page.next.clone();
                        self.settings_task(api::stars_page(me, next), |result| Loaded::Stars(true, result))
                    }
                    _ => Task::none(),
                };
            }
            Act::ConfirmSession(id) => return self.settings_did(api::confirm_session(id), "Good: the device stays signed in"),
            Act::EndSession(id) => return self.settings_did(api::end_session(id), "Signed out"),
            Act::EndOthers => return self.settings_did(api::end_other_sessions(), "Only this device is signed in now"),
            Act::Calls(id, on) => {
                let words = if on { "Calls ring there" } else { "Calls don't ring there" };
                return self.settings_did(api::session_calls(id, on), words);
            }
            Act::IdleDays(n) => {
                return self.settings_did(api::set_idle_days(n), format!("Idle devices are signed out after {}", days(n)));
            }
            Act::AcceptDevice(link) => {
                self.info("Signing the device in…");
                return Task::perform(api::accept_device(link), |result| {
                    Message::Settings(Event::Did(result.map(|device| format!("Signed in: {device}"))))
                });
            }
            Act::ForgotPassword => {
                self.info("Asking for a code…");
                return self.asked(async { api::ask_recovery().await.map(|at| Outcome::Next(Ask::ForgotCode(at))) });
            }
            Act::ResendCode => return self.settings_did(api::resend_recovery_code(), "Another code is on its way"),
            Act::ForgetEmail => return self.settings_did(api::cancel_recovery_email(), "The new email is dropped"),
            Act::Pay(link) => {
                self.info("Opening the payment…");
                return Task::perform(api::payment_link(link), |result| Message::LinkResolved { from: None, result });
            }
            Act::Web(url) => match open_external(url) {
                Ok(()) => self.info(format!("Opened {url}")),
                Err(e) => self.error(format!("Can't open {url}: {e}")),
            },
            Act::CancelPlan(id, cancel) => {
                let words = if cancel { "Subscription canceled" } else { "Subscription renewed" };
                return self.settings_did(api::cancel_star_plan(id, cancel), words);
            }
            Act::Reload => return self.load_settings(),
        }
        Task::none()
    }

    // ---- folders -------------------------------------------------------------

    fn edit_folder(&mut self, id: i32, edit: FolderEdit) -> Task<Message> {
        self.settings_task(api::edit_folder(id, edit), move |result| Loaded::Folder(id, result)).map(|message| match message {
            // What is there stays when it can't be changed.
            Message::Settings(Event::Loaded { what: Loaded::Folder(_, Err(e)), .. }) => {
                Message::Settings(Event::Did(Err(format!("Folder not changed: {e}"))))
            }
            message => message,
        })
    }

    fn move_folder(&mut self, index: usize, down: bool) -> Task<Message> {
        let mut keys: Vec<ListKey> = self.folders.iter().map(|f| f.key).filter(|&key| key != ListKey::Archive).collect();
        let to = if down { index + 1 } else { index.wrapping_sub(1) };
        if index >= keys.len() || to >= keys.len() {
            return Task::none();
        }
        keys.swap(index, to);
        let main = keys.iter().position(|&key| key == ListKey::Main).unwrap_or(0);
        if main != 0 && !self.users.get(&self.me).is_some_and(|user| user.premium) {
            self.error("Only with Telegram Premium can a folder stand before all chats");
            return Task::none();
        }
        let ids = keys.iter().filter_map(|key| if let ListKey::Folder(id) = key { Some(*id) } else { None }).collect();
        if let Some(s) = &mut self.settings {
            s.cursor = to;
        }
        self.settle_settings();
        self.settings_did(api::order_folders(ids, main as i32), "Moved")
    }

    /// Every chat in a list, the latest first, the archive last.
    fn all_chats(&self) -> Vec<i64> {
        let place = |chat: &Chat| {
            let main = chat.order(ListKey::Main);
            Some((main.is_some(), main.or_else(|| chat.positions.values().copied().max())?))
        };
        let mut chats: Vec<_> = self.chats.values().filter_map(|chat| Some((place(chat)?, chat.id))).collect();
        chats.sort_unstable_by_key(|&chat| std::cmp::Reverse(chat));
        chats.into_iter().map(|(_, id)| id).collect()
    }

    fn pick_chats(&mut self, purpose: PickFor, all: Vec<i64>, marked: Vec<i64>) {
        let Some(s) = &mut self.settings else { return };
        let mut chats = marked.clone();
        chats.extend(all.into_iter().filter(|id| !marked.contains(id)));
        s.prompt = None;
        s.picker = Some(ChatPicker { purpose, filter: Input::default(), chats, marked, cursor: 0, top: 0 });
        self.status = None;
    }

    /// The most chats a folder holds without Premium, or with it, is for
    /// Telegram to say.
    fn mark_picked(&mut self) {
        let chats = self.picker_chats();
        let Some(picker) = self.settings.as_mut().and_then(|s| s.picker.as_mut()).filter(|p| p.many()) else { return };
        let Some(&id) = chats.get(picker.cursor) else { return };
        match picker.marked.iter().position(|&marked| marked == id) {
            Some(i) => {
                picker.marked.remove(i);
            }
            None => picker.marked.push(id),
        }
    }

    fn finish_picker(&mut self) -> Task<Message> {
        let chats = self.picker_chats();
        let Some(s) = &mut self.settings else { return Task::none() };
        let Some(picker) = &s.picker else { return Task::none() };
        let under = chats.get(picker.cursor).copied();
        let marked = picker.marked.clone();
        let purpose = picker.purpose.clone();
        if matches!(purpose, PickFor::NewFolder(_)) && marked.is_empty() {
            self.error("Mark at least one chat with Tab");
            return Task::none();
        }
        if matches!(purpose, PickFor::Channel | PickFor::Block) && under.is_none() {
            return Task::none();
        }
        s.picker = None;
        match (purpose, under) {
            (PickFor::Channel, Some(id)) => {
                let words = format!("{} is in your profile", self.sender_name(Sender::Chat(id)));
                self.settings_did(api::set_channel(Some(id)), words)
            }
            (PickFor::Block, Some(id)) => {
                let Some(ChatKind::Private(user)) = self.chats.get(&id).map(|chat| chat.kind) else { return Task::none() };
                let question = format!("Block {}? They won't be able to write to you.", self.sender_name(Sender::User(user)));
                self.settings_act(sure(question, "block", Act::Block(Sender::User(user), true)))
            }
            (PickFor::NewFolder(name), _) => {
                self.info("Creating the folder…");
                Task::perform(api::create_folder(name, marked), |result| Message::Settings(Event::FolderMade(result)))
            }
            (PickFor::Include(id), _) => self.edit_folder(id, FolderEdit::Include(marked)),
            (PickFor::Exclude(id), _) => self.edit_folder(id, FolderEdit::Exclude(marked)),
            _ => Task::none(),
        }
    }

    // ---- questions -------------------------------------------------------------

    fn ask_setting(&mut self, ask: Ask) {
        let user = self.users.get(&self.me);
        let folder = |id: i32| self.folders.iter().find(|f| f.key == ListKey::Folder(id)).map(|f| f.name.clone());
        let Some(s) = &self.settings else { return };
        let own = s.profile.as_ref().and_then(|own| own.as_ref().ok());
        // An empty field would look like nothing is set, and clear it.
        if own.is_none() && matches!(ask, Ask::Bio | Ask::Username | Ask::Birthday) {
            if let Some(s) = &mut self.settings {
                s.waiting = Some(ask);
            }
            return;
        }
        let now = match &ask {
            Ask::FirstName => user.map(|user| user.first_name.clone()),
            Ask::LastName => user.map(|user| user.last_name.clone()),
            Ask::Bio => own.map(|own| own.bio.replace('\n', " ")),
            Ask::Username => own.map(|own| own.username.clone()),
            Ask::Birthday => own.and_then(|own| own.birthday).map(Birthday::typed),
            Ask::RenameFolder(id) => folder(*id),
            _ => None,
        };
        let mut input = Input::default();
        input.set(&now.unwrap_or_default());
        self.status = None;
        if let Some(s) = &mut self.settings {
            s.picker = None;
            s.prompt = Some(Prompt { ask, input, error: None, busy: false });
        }
    }

    /// Asked about first: someone else may take it.
    fn drop_username(&self) -> Option<Act> {
        let own = self.settings.as_ref()?.profile.as_ref()?.as_ref().ok()?;
        let question = format!("Remove @{}? Anyone may take it then.", own.username);
        (!own.username.is_empty()).then(|| sure(question, "remove", Act::Put(Ask::Username, String::new())))
    }

    fn drop_prompt(&mut self) {
        if let Some(s) = &mut self.settings {
            s.prompt = None;
            s.serial += 1;
        }
    }

    fn submit_prompt(&mut self) -> Task<Message> {
        let Some(prompt) = self.settings.as_mut().and_then(|s| s.prompt.as_mut()).filter(|p| !p.busy) else {
            return Task::none();
        };
        let (ask, value) = (prompt.ask.clone(), prompt.input.as_str().to_owned());
        if ask == Ask::Username && bare_username(&value).is_empty() {
            self.drop_prompt();
            return self.drop_username().map_or_else(Task::none, |act| self.settings_act(act));
        }
        self.answer_setting(ask, &value)
    }

    fn asked(&mut self, task: impl Future<Output = Result<Outcome, String>> + Send + 'static) -> Task<Message> {
        let Some(s) = &mut self.settings else { return Task::none() };
        if let Some(prompt) = &mut s.prompt {
            (prompt.busy, prompt.error) = (true, None);
        }
        let serial = s.serial;
        Task::perform(task, move |result| Message::Settings(Event::Asked { serial, result }))
    }

    fn on_asked(&mut self, serial: u64, result: Result<Outcome, String>) -> Task<Message> {
        // Dismissed meanwhile: nothing more is asked, but what was done is said.
        let current = self.settings.as_ref().is_some_and(|s| s.serial == serial);
        match result {
            Ok(Outcome::Next(ask)) if current => self.ask_setting(ask),
            Ok(Outcome::Device(link)) if current => {
                self.drop_prompt();
                let question = "Let the device that shows this code into your account?".to_owned();
                return self.settings_act(sure(question, "let it in", Act::AcceptDevice(link)));
            }
            Ok(Outcome::Done(words)) => {
                if current {
                    self.drop_prompt();
                }
                self.info(words);
                // Loaded anew by `sync_profile`.
                if self.open.as_ref().is_some_and(|open| self.is_me(open.id)) {
                    self.profile = None;
                }
                return self.load_settings();
            }
            Ok(_) => {}
            Err(e) if current => match self.settings.as_mut().and_then(|s| s.prompt.as_mut()) {
                Some(prompt) => (prompt.busy, prompt.error) = (false, Some(e)),
                None => self.error(e),
            },
            Err(e) => self.error(e),
        }
        Task::none()
    }

    /// A question has its answer: check it, then change something or go on.
    fn answer_setting(&mut self, ask: Ask, value: &str) -> Task<Message> {
        // Spaces around a password belong to it.
        let value = if ask.masked() { value } else { value.trim() }.to_owned();
        if value.is_empty() && !ask.may_be_empty() {
            return Task::none();
        }
        match self.answer(ask, value) {
            Ok(task) => task,
            Err(e) => {
                match self.settings.as_mut().and_then(|s| s.prompt.as_mut()) {
                    Some(prompt) => prompt.error = Some(e),
                    None => self.error(e),
                }
                Task::none()
            }
        }
    }

    fn answer(&mut self, ask: Ask, value: String) -> Result<Task<Message>, String> {
        let done = |words: &str| {
            let words = words.to_owned();
            move |()| Outcome::Done(words)
        };
        /// After a password or an email is set: a code may have to confirm it.
        fn confirmed(info: PasswordInfo, words: &str) -> Outcome {
            info.unconfirmed.map_or_else(|| Outcome::Done(words.to_owned()), |at| Outcome::Next(Ask::EmailCode(at)))
        }
        let length = |max: usize| {
            (value.chars().count() <= max).then_some(()).ok_or_else(|| format!("At most {max} characters"))
        };
        Ok(match ask {
            Ask::FirstName | Ask::LastName => {
                length(NAME_MAX)?;
                let user = self.users.get(&self.me).ok_or("Your profile isn't loaded yet")?;
                let (first, last) = match ask {
                    Ask::FirstName => (value, user.last_name.clone()),
                    _ => (user.first_name.clone(), value),
                };
                let done = done("Name changed");
                self.asked(async { account::set_name(first, last).await.map(done) })
            }
            Ask::Bio => {
                let done = done("Bio changed");
                self.asked(async { account::set_bio(value).await.map(done) })
            }
            Ask::Username => {
                let name = bare_username(&value).to_owned();
                let done = done(&if name.is_empty() { "You have no username now".into() } else { format!("You are @{name}") });
                let me = self.me;
                self.asked(async move { api::set_username(me, name).await.map(done) })
            }
            Ask::Birthday => {
                let day = match value.as_str() {
                    "" => None,
                    text => Some(Birthday::parse(text).ok_or("Type it like 31.12.1990, or 31.12 without the year")?),
                };
                let done = done("Birthday changed");
                self.asked(async move { api::set_birthday(day).await.map(done) })
            }
            Ask::NewFolder => {
                length(FOLDER_NAME_MAX)?;
                self.pick_chats(PickFor::NewFolder(value), self.all_chats(), Vec::new());
                Task::none()
            }
            Ask::RenameFolder(id) => {
                length(FOLDER_NAME_MAX)?;
                let done = done("Folder renamed");
                self.asked(async move { api::edit_folder(id, FolderEdit::Rename(value)).await.map(|_| done(())) })
            }
            Ask::Password(Purpose::TurnOff) => self.asked(async {
                let off = api::set_password(value, String::new(), String::new(), None).await;
                off.map(|_| Outcome::Done("Two-step verification is off".into()))
            }),
            Ask::Password(purpose) => self.asked(async move {
                api::check_own_password(value.clone()).await?;
                Ok(Outcome::Next(match purpose {
                    Purpose::Email => Ask::NewEmail(Secret(value)),
                    _ => Ask::NewPassword(Proof::Old(Secret(value))),
                }))
            }),
            Ask::NewPassword(proof) => {
                self.ask_setting(Ask::RepeatPassword(proof, Secret(value)));
                Task::none()
            }
            Ask::RepeatPassword(proof, new) => {
                if new.0 != value {
                    return Err("That is not the same password".into());
                }
                self.ask_setting(Ask::PasswordHint(proof, new));
                Task::none()
            }
            Ask::PasswordHint(_, new) if new.0 == value => return Err("The hint can't be the password itself".into()),
            Ask::PasswordHint(Proof::Old(old), new) if old.0.is_empty() => {
                self.ask_setting(Ask::FirstEmail { new, hint: value });
                Task::none()
            }
            Ask::PasswordHint(proof, new) => self.asked(async {
                match proof {
                    Proof::Old(old) => api::set_password(old.0, new.0, value, None).await,
                    Proof::Code(code) => api::recover_password(code.0, new.0, value).await,
                }
                .map(|_| Outcome::Done("Password changed".into()))
            }),
            Ask::FirstEmail { new, hint } => self.asked(async {
                let email = (!value.is_empty()).then_some(value);
                let set = api::set_password(String::new(), new.0, hint, email).await;
                set.map(|info| confirmed(info, "Two-step verification is on"))
            }),
            Ask::NewEmail(password) => self.asked(async {
                api::set_recovery_email(password.0, value).await.map(|info| confirmed(info, "Recovery email changed"))
            }),
            Ask::EmailCode(_) => {
                self.asked(async { api::check_recovery_code(value).await.map(|_| Outcome::Done("Recovery email confirmed".into())) })
            }
            Ask::ForgotCode(_) => self.asked(async {
                api::check_forgot_code(value.clone()).await?;
                Ok(Outcome::Next(Ask::NewPassword(Proof::Code(Secret(value)))))
            }),
            Ask::LoginEmail => {
                self.asked(async { api::set_login_email(value).await.map(|at| Outcome::Next(Ask::LoginCode(at))) })
            }
            Ask::LoginCode(_) => {
                let done = done("Login email changed");
                self.asked(async { api::check_login_code(value).await.map(done) })
            }
            Ask::NewDevice => match api::login_link(&value) {
                Some(link) => {
                    let link = link.to_owned();
                    self.asked(async { Ok(Outcome::Device(link)) })
                }
                None if value.contains("://") && !value.starts_with("file://") => {
                    return Err("That is not the code of a device that wants to sign in".into());
                }
                None => self.read_device_code(expand_home(value.strip_prefix("file://").unwrap_or(&value))),
            },
        })
    }

    fn read_device_code(&mut self, path: PathBuf) -> Task<Message> {
        self.asked(async { api::read_qr(path).await.map(Outcome::Device) })
    }

    /// Files pasted: a picture of a code, or their paths as text.
    pub(super) fn paste_files_in_settings(&mut self, paths: Vec<PathBuf>) -> Task<Message> {
        let device = |p: &Prompt| p.ask == Ask::NewDevice && !p.busy;
        let asks = self.settings.as_ref().and_then(|s| s.prompt.as_ref()).is_some_and(device);
        match paths.into_iter().next() {
            Some(path) if asks => self.read_device_code(path),
            _ => Task::none(),
        }
    }

    pub(super) fn paste_in_settings(&mut self, text: &str) {
        let Some(s) = &mut self.settings else { return };
        let text = text.trim_end_matches('\n').replace('\n', " ");
        if let Some(prompt) = &mut s.prompt {
            if !prompt.busy {
                prompt.input.insert(&text);
                prompt.error = None;
            }
        } else if let Some(picker) = &mut s.picker {
            picker.filter.insert(&text);
            (picker.cursor, picker.top) = (0, 0);
        }
    }
}

pub fn key_name(key: char) -> String {
    if key == ENTER { "Enter".into() } else { key.into() }
}

fn security_rows(s: &Settings, rows: &mut Vec<Row>) {
    let Some((info, wanted)) = loaded(&s.security, rows) else { return };
    rows.push(Row::header("Two-step verification"));
    if info.set {
        let hint = if info.hint.is_empty() { String::new() } else { format!(" · hint: {}", info.hint) };
        let off = sure(
            "Turn two-step verification off? Then the login code alone lets anyone in.".into(),
            "go on",
            Act::Ask(Ask::Password(Purpose::TurnOff)),
        );
        rows.push(
            Row::new("Password", format!("On{hint}"))
                .key(ENTER, "change", Act::Ask(Ask::Password(Purpose::Change)))
                .key('x', "turn off", off)
                .key_if(info.recovery, 'f', "forgot it", Act::ForgotPassword),
        );
    } else if info.unconfirmed.is_none() {
        rows.push(
            Row::new("Password", "Off: the login code alone lets one in")
                .key(ENTER, "set", Act::Ask(Ask::NewPassword(Proof::Old(Secret::default())))),
        );
    }
    if let Some(at) = &info.unconfirmed {
        rows.push(
            Row { warn: true, ..Row::new("Recovery email", format!("Waits for the code sent to {at}")) }
                .key(ENTER, "type the code", Act::Ask(Ask::EmailCode(at.clone())))
                .key('r', "send again", Act::ResendCode)
                .key('x', "drop it", Act::ForgetEmail),
        );
    } else if info.set {
        let value = if info.recovery { "Set" } else { "None: a forgotten password can't be restored" };
        rows.push(
            Row { warn: !info.recovery, ..Row::new("Recovery email", value) }
                .key(ENTER, "change", Act::Ask(Ask::Password(Purpose::Email))),
        );
    }
    rows.push(Row::header("Signing in"));
    let email = &info.login_email;
    let value = match email.as_str() {
        "" if *wanted => "Not set: login codes come by SMS or in Telegram",
        "" => "Not used: Telegram asks for one only on some accounts",
        email => email,
    };
    rows.push(Row::new("Login email", value).key_if(*wanted || !email.is_empty(), ENTER, "change", Act::Ask(Ask::LoginEmail)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_username_is_taken_from_a_link_too() {
        for text in ["name_1", "@name_1", "t.me/name_1", " https://t.me/name_1/ "] {
            assert_eq!(bare_username(text), "name_1", "{text}");
        }
        assert_eq!(bare_username("@"), "");
    }

    #[test]
    fn idle_days_go_round() {
        assert_eq!([next_idle(7), next_idle(180), next_idle(365), next_idle(366)], [30, 182, 7, 7]);
        assert_eq!([days(182), days(91), days(14)], ["6 months", "3 months", "14 days"]);
    }

    #[test]
    fn tabs_are_found_by_their_beginning() {
        assert_eq!(Tab::named("dev"), Some(Tab::Devices));
        assert_eq!(Tab::named("Folders"), Some(Tab::Folders));
        assert_eq!((Tab::named(""), Tab::named("x")), (None, None));
    }

    #[test]
    fn passwords_are_never_printed() {
        let ask = Ask::RepeatPassword(Proof::Old(Secret("old one".into())), Secret("new one".into()));
        let shown = format!("{ask:?}");
        assert!(!shown.contains("old one") && !shown.contains("new one"), "{shown}");
        assert!(ask.masked());
    }
}
