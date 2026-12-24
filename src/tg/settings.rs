//! What the settings screen reads and changes: your profile, the folders,
//! two-step verification, blocked people, devices, Premium and Stars.

use super::*;

impl Sender {
    fn to_tg(self) -> MessageSender {
        match self {
            Sender::User(user_id) => MessageSender::User(types::MessageSenderUser { user_id }),
            Sender::Chat(chat_id) => MessageSender::Chat(types::MessageSenderChat { chat_id }),
        }
    }
}

// ---- profile -----------------------------------------------------------

/// `year` is 0 when it is kept to oneself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Birthday {
    pub day: u32,
    pub month: u32,
    pub year: i32,
}

impl Birthday {
    pub(super) fn of(date: &types::Birthdate) -> Option<Self> {
        Some(Self { day: u32::try_from(date.day).ok()?, month: u32::try_from(date.month).ok()?, year: date.year })
    }

    /// 31.12.1990, 1990-12-31, or 31.12 to tell nobody the year.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (day, month, year) = match text.split(['.', '/', '-']).collect::<Vec<_>>()[..] {
            [year, month, day] if text.contains('-') => (day, month, year),
            [day, month, year] => (day, month, year),
            [day, month] => (day, month, "0"),
            _ => return None,
        };
        let (day, month, year) = (day.parse().ok()?, month.parse().ok()?, year.parse::<i32>().ok()?);
        // A year nobody is told may be a leap one.
        let date = chrono::NaiveDate::from_ymd_opt(if year == 0 { 2000 } else { year }, month, day)?;
        let known = year == 0 && !text.contains('-') || year >= 1800 && date <= chrono::Local::now().date_naive();
        known.then_some(Self { day, month, year })
    }

    /// As `parse` takes it.
    pub fn typed(self) -> String {
        let year = if self.year == 0 { String::new() } else { format!(".{:04}", self.year) };
        format!("{:02}.{:02}{year}", self.day, self.month)
    }
}

impl std::fmt::Display for Birthday {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let date = chrono::NaiveDate::from_ymd_opt(2000, self.month, self.day).unwrap_or_default();
        write!(f, "{}", date.format("%-d %B"))?;
        if self.year != 0 {
            write!(f, " {}", self.year)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct OwnProfile {
    /// The one that can be changed, without @; empty: none.
    pub username: String,
    pub bio: String,
    pub birthday: Option<Birthday>,
    /// The chat of the personal channel.
    pub channel: Option<i64>,
}

pub async fn own_profile(me: i64) -> Res<OwnProfile> {
    let enums::User::User(user) = functions::get_user(me, client()).await.map_err(err)?;
    let enums::UserFullInfo::UserFullInfo(info) = functions::get_user_full_info(me, client()).await.map_err(err)?;
    let channel = Some(info.personal_chat_id).filter(|&id| id != 0);
    if let Some(id) = channel {
        let _ = load_chat(id).await;
    }
    Ok(OwnProfile {
        username: user.usernames.map(|names| names.editable_username).unwrap_or_default(),
        bio: info.bio.map(|bio| bio.text).unwrap_or_default(),
        birthday: info.birthdate.as_ref().and_then(Birthday::of),
        channel,
    })
}

/// Changes the username once Telegram says it can be had; empty: none.
pub async fn set_username(me: i64, name: String) -> Res<()> {
    use enums::CheckChatUsernameResult as R;
    if !name.is_empty() {
        let own = private_chat(me).await?;
        match functions::check_chat_username(own, name.clone(), client()).await.map_err(err)? {
            R::Ok => {}
            R::UsernameInvalid => {
                return Err("A username has 5 to 32 characters: a–z, 0–9 and _, and begins with a letter".into());
            }
            R::UsernameOccupied => return Err(format!("@{name} is taken")),
            R::UsernamePurchasable => return Err(format!("@{name} is for sale on fragment.com")),
            R::PublicChatsTooMany | R::PublicGroupsUnavailable => return Err("You have too many public names".into()),
        }
    }
    functions::set_username(name, client()).await.map_err(err)
}

pub async fn set_birthday(day: Option<Birthday>) -> Res<()> {
    let day = day.map(|d| types::Birthdate { day: d.day as i32, month: d.month as i32, year: d.year });
    functions::set_birthdate(day, client()).await.map_err(err)
}

/// The channels that can be shown in your profile.
pub async fn own_channels() -> Res<Vec<i64>> {
    let enums::Chats::Chats(found) = functions::get_suitable_personal_chats(client()).await.map_err(err)?;
    for &id in &found.chat_ids {
        let _ = load_chat(id).await;
    }
    Ok(found.chat_ids)
}

pub async fn set_channel(chat_id: Option<i64>) -> Res<()> {
    functions::set_personal_chat(chat_id.unwrap_or(0), client()).await.map_err(err)
}

// ---- folders -----------------------------------------------------------

/// Telegram's limit for the name of a folder.
pub const FOLDER_NAME_MAX: usize = 12;

/// Chats a folder takes or leaves out by what they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderRule {
    Contacts,
    NonContacts,
    Groups,
    Channels,
    Bots,
    NoMuted,
    NoRead,
    NoArchived,
}

impl FolderRule {
    pub const TAKES: [Self; 5] = [Self::Contacts, Self::NonContacts, Self::Groups, Self::Channels, Self::Bots];
    pub const LEAVES: [Self; 3] = [Self::NoMuted, Self::NoRead, Self::NoArchived];

    pub fn title(self) -> &'static str {
        match self {
            Self::Contacts => "Contacts",
            Self::NonContacts => "People not in contacts",
            Self::Groups => "Groups",
            Self::Channels => "Channels",
            Self::Bots => "Bots",
            Self::NoMuted => "Muted chats",
            Self::NoRead => "Read chats",
            Self::NoArchived => "Archived chats",
        }
    }

    fn field(self, folder: &mut types::ChatFolder) -> &mut bool {
        match self {
            Self::Contacts => &mut folder.include_contacts,
            Self::NonContacts => &mut folder.include_non_contacts,
            Self::Groups => &mut folder.include_groups,
            Self::Channels => &mut folder.include_channels,
            Self::Bots => &mut folder.include_bots,
            Self::NoMuted => &mut folder.exclude_muted,
            Self::NoRead => &mut folder.exclude_read,
            Self::NoArchived => &mut folder.exclude_archived,
        }
    }

    pub fn is_on(self, folder: &types::ChatFolder) -> bool {
        *self.field(&mut folder.clone())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum FolderEdit {
    Rename(String),
    Toggle(FolderRule),
    /// Exactly these chats are always in it, or never.
    Include(Vec<i64>),
    Exclude(Vec<i64>),
    /// Neither picked nor left out any more.
    Forget(i64),
}

fn folder_name(name: String) -> types::ChatFolderName {
    types::ChatFolderName { text: types::FormattedText { text: name, entities: Vec::new() }, animate_custom_emoji: true }
}

/// The chats picked for a folder, those pinned in it first.
pub fn picked(folder: &types::ChatFolder) -> Vec<i64> {
    folder.pinned_chat_ids.iter().chain(&folder.included_chat_ids).copied().collect()
}

fn apply(folder: &mut types::ChatFolder, edit: FolderEdit) {
    match edit {
        FolderEdit::Rename(name) => folder.name = folder_name(name),
        FolderEdit::Toggle(rule) => {
            let on = rule.field(folder);
            *on = !*on;
        }
        FolderEdit::Include(ids) => {
            folder.excluded_chat_ids.retain(|id| !ids.contains(id));
            folder.pinned_chat_ids.retain(|id| ids.contains(id));
            folder.included_chat_ids = ids.into_iter().filter(|id| !folder.pinned_chat_ids.contains(id)).collect();
        }
        FolderEdit::Exclude(ids) => {
            folder.pinned_chat_ids.retain(|id| !ids.contains(id));
            folder.included_chat_ids.retain(|id| !ids.contains(id));
            folder.excluded_chat_ids = ids;
        }
        FolderEdit::Forget(chat) => {
            for ids in [&mut folder.pinned_chat_ids, &mut folder.included_chat_ids, &mut folder.excluded_chat_ids] {
                ids.retain(|&id| id != chat);
            }
        }
    }
}

pub async fn folder(id: i32) -> Res<types::ChatFolder> {
    let enums::ChatFolder::ChatFolder(folder) = functions::get_chat_folder(id, client()).await.map_err(err)?;
    // For their names.
    for &chat in folder.pinned_chat_ids.iter().chain(&folder.included_chat_ids).chain(&folder.excluded_chat_ids) {
        let _ = load_chat(chat).await;
    }
    Ok(folder)
}

/// Changes the folder as it is now, not as it was when it was shown.
pub async fn edit_folder(id: i32, edit: FolderEdit) -> Res<types::ChatFolder> {
    let enums::ChatFolder::ChatFolder(mut folder) = functions::get_chat_folder(id, client()).await.map_err(err)?;
    apply(&mut folder, edit);
    functions::edit_chat_folder(id, folder.clone(), client()).await.map_err(err)?;
    Ok(folder)
}

pub async fn create_folder(name: String, chats: Vec<i64>) -> Res<i32> {
    let folder = types::ChatFolder {
        name: folder_name(name),
        icon: None,
        color_id: -1,
        is_shareable: false,
        pinned_chat_ids: Vec::new(),
        included_chat_ids: chats,
        excluded_chat_ids: Vec::new(),
        exclude_muted: false,
        exclude_read: false,
        exclude_archived: false,
        include_contacts: false,
        include_non_contacts: false,
        include_bots: false,
        include_groups: false,
        include_channels: false,
    };
    let enums::ChatFolderInfo::ChatFolderInfo(info) =
        functions::create_chat_folder(folder, client()).await.map_err(err)?;
    Ok(info.id)
}

/// The chats in it stay.
pub async fn delete_folder(id: i32) -> Res<()> {
    functions::delete_chat_folder(id, Vec::new(), client()).await.map_err(err)
}

pub async fn order_folders(ids: Vec<i32>, main: i32) -> Res<()> {
    functions::reorder_chat_folders(ids, main, client()).await.map_err(err)
}

// ---- two-step verification and the login email ------------------------

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PasswordInfo {
    pub set: bool,
    pub hint: String,
    pub recovery: bool,
    /// Where the code for a new recovery email went.
    pub unconfirmed: Option<String>,
    /// Like a***@example.com; empty: none.
    pub login_email: String,
}

impl From<enums::PasswordState> for PasswordInfo {
    fn from(state: enums::PasswordState) -> Self {
        let enums::PasswordState::PasswordState(state) = state;
        Self {
            set: state.has_password,
            hint: state.password_hint,
            recovery: state.has_recovery_email_address,
            unconfirmed: state.recovery_email_address_code_info.map(|info| info.email_address_pattern),
            login_email: state.login_email_address_pattern,
        }
    }
}

pub async fn password_info() -> Res<PasswordInfo> {
    functions::get_password_state(client()).await.map(Into::into).map_err(err)
}

/// Whether `password` is the right one; answers with the recovery email.
pub async fn check_own_password(password: String) -> Res<String> {
    let enums::RecoveryEmailAddress::RecoveryEmailAddress(found) =
        functions::get_recovery_email_address(password, client()).await.map_err(err)?;
    Ok(found.recovery_email_address)
}

/// An empty `new` turns the password off; no `email` leaves the old one.
pub async fn set_password(old: String, new: String, hint: String, email: Option<String>) -> Res<PasswordInfo> {
    let (change, email) = (email.is_some(), email.unwrap_or_default());
    functions::set_password(old, new, hint, change, email, client()).await.map(Into::into).map_err(err)
}

pub async fn set_recovery_email(password: String, email: String) -> Res<PasswordInfo> {
    functions::set_recovery_email_address(password, email, client()).await.map(Into::into).map_err(err)
}

pub async fn check_recovery_code(code: String) -> Res<PasswordInfo> {
    functions::check_recovery_email_address_code(code, client()).await.map(Into::into).map_err(err)
}

pub async fn resend_recovery_code() -> Res<()> {
    functions::resend_recovery_email_address_code(client()).await.map(|_| ()).map_err(err)
}

pub async fn cancel_recovery_email() -> Res<()> {
    functions::cancel_recovery_email_address_verification(client()).await.map(|_| ()).map_err(err)
}

fn code_sent_to(info: enums::EmailAddressAuthenticationCodeInfo) -> String {
    let enums::EmailAddressAuthenticationCodeInfo::EmailAddressAuthenticationCodeInfo(info) = info;
    info.email_address_pattern
}

/// The password is forgotten: a code goes to the recovery email.
pub async fn ask_recovery() -> Res<String> {
    functions::request_password_recovery(client()).await.map(code_sent_to).map_err(err)
}

pub async fn check_forgot_code(code: String) -> Res<()> {
    functions::check_password_recovery_code(code, client()).await.map_err(err)
}

pub async fn recover_password(code: String, new: String, hint: String) -> Res<PasswordInfo> {
    functions::recover_password(code, new, hint, client()).await.map(Into::into).map_err(err)
}

/// Whether Telegram wants a login email that isn't there yet; only then can
/// a first one be set.
pub async fn login_email_wanted() -> bool {
    functions::is_login_email_address_required(client()).await.is_ok()
}

/// Sends a code there.
pub async fn set_login_email(email: String) -> Res<String> {
    functions::set_login_email_address(email, client()).await.map(code_sent_to).map_err(err)
}

pub(super) fn email_code(code: String) -> enums::EmailAddressAuthentication {
    enums::EmailAddressAuthentication::Code(types::EmailAddressAuthenticationCode { code })
}

pub async fn check_login_code(code: String) -> Res<()> {
    functions::check_login_email_address_code(email_code(code), client()).await.map_err(err)
}

// ---- blocked -----------------------------------------------------------

/// Blocked people and chats from `offset` on, and how many there are.
pub async fn blocked(offset: usize) -> Res<(usize, Vec<Sender>)> {
    let enums::MessageSenders::MessageSenders(found) =
        functions::get_blocked_message_senders(enums::BlockList::Main, offset as i32, 100, client()).await.map_err(err)?;
    let senders: Vec<Sender> = found.senders.iter().map(Sender::from).collect();
    for sender in &senders {
        if let Sender::Chat(id) = sender {
            let _ = load_chat(*id).await;
        }
    }
    Ok((usize::try_from(found.total_count).unwrap_or(0), senders))
}

pub async fn set_blocked(who: Sender, blocked: bool) -> Res<()> {
    let list = blocked.then_some(enums::BlockList::Main);
    functions::set_message_sender_block_list(who.to_tg(), list, client()).await.map_err(err)
}

// ---- devices -----------------------------------------------------------

/// The sessions, this one first, and after how many idle days one ends.
pub async fn devices() -> Res<types::Sessions> {
    let enums::Sessions::Sessions(mut found) = functions::get_active_sessions(client()).await.map_err(err)?;
    found.sessions.sort_by_key(|s| (!s.is_current, !s.is_unconfirmed, std::cmp::Reverse(s.last_active_date)));
    Ok(found)
}

pub async fn end_session(id: i64) -> Res<()> {
    functions::terminate_session(id, client()).await.map_err(err)
}

pub async fn end_other_sessions() -> Res<()> {
    functions::terminate_all_other_sessions(client()).await.map_err(err)
}

pub async fn confirm_session(id: i64) -> Res<()> {
    functions::confirm_session(id, client()).await.map_err(err)
}

pub async fn session_calls(id: i64, on: bool) -> Res<()> {
    functions::toggle_session_can_accept_calls(id, on, client()).await.map_err(err)
}

pub async fn set_idle_days(days: i32) -> Res<()> {
    functions::set_inactive_session_ttl(days, client()).await.map_err(err)
}

/// The link in the QR code of a device that wants to sign in.
pub fn login_link(text: &str) -> Option<&str> {
    let text = text.trim();
    text.strip_prefix("tg://login?token=").filter(|token| !token.is_empty() && !token.contains(char::is_whitespace))?;
    Some(text)
}

/// Lets the device that shows the code into the account.
pub async fn accept_device(link: String) -> Res<String> {
    let enums::Session::Session(session) =
        functions::confirm_qr_code_authentication(link, client()).await.map_err(err)?;
    Ok(format!("{} on {}", session.application_name, session.device_model))
}

/// The login link in a picture of a QR code.
pub async fn read_qr(path: std::path::PathBuf) -> Res<String> {
    let read = move || {
        let picture = image::ImageReader::open(&path)
            .and_then(|reader| reader.with_guessed_format())
            .map_err(|e| e.to_string())?
            .decode()
            .map_err(|e| format!("Can't read the picture: {e}"))?;
        find_login(&picture.to_luma8()).ok_or_else(|| "No Telegram login code in the picture".to_owned())
    };
    tokio::task::spawn_blocking(read).await.map_err(|e| e.to_string())?
}

fn find_login(picture: &image::GrayImage) -> Option<String> {
    let scan = |picture: &image::GrayImage| {
        let (width, height) = (picture.width() as usize, picture.height() as usize);
        let mut prepared = rqrr::PreparedImage::prepare_from_greyscale(width, height, |x, y| {
            picture.get_pixel(x as u32, y as u32).0[0]
        });
        prepared.detect_grids().iter().filter_map(|grid| grid.decode().ok()).find_map(|(_, text)| {
            login_link(&text).map(str::to_owned)
        })
    };
    scan(picture).or_else(|| {
        // Light on dark, as apps with a dark theme draw it.
        let mut turned = picture.clone();
        image::imageops::invert(&mut turned);
        scan(&turned)
    })
}

// ---- signing in --------------------------------------------------------

/// Sign in by showing a QR code to a device that already is.
pub async fn ask_qr() -> Res<()> {
    functions::request_qr_code_authentication(Vec::new(), client()).await.map_err(err)
}

/// Gives up signing in; Vimgram must start anew after it.
pub async fn forget_login() -> Res<()> {
    functions::log_out(client()).await.map_err(err)
}

pub async fn set_auth_email(email: String) -> Res<()> {
    functions::set_authentication_email_address(email, client()).await.map_err(err)
}

pub async fn check_auth_email(code: String) -> Res<()> {
    functions::check_authentication_email_code(email_code(code), client()).await.map_err(err)
}

/// A new account: "First Last".
pub async fn register(name: String) -> Res<()> {
    let (first, last) = name.split_once(' ').unwrap_or((&name, ""));
    functions::register_user(first.to_owned(), last.trim().to_owned(), false, client()).await.map_err(err)
}

// ---- Premium -----------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Plan {
    pub months: i32,
    pub price: String,
    pub discount: i32,
    pub current: bool,
    pub link: Option<enums::InternalLinkType>,
}

#[derive(Debug, Clone, Default)]
pub struct Premium {
    /// What Telegram says about the subscription.
    pub state: String,
    pub plans: Vec<Plan>,
    pub features: Vec<(&'static str, &'static str)>,
    /// What there is more of: without Premium, and with it.
    pub limits: Vec<(&'static str, i32, i32)>,
    pub link: Option<enums::InternalLinkType>,
}

fn feature(feature: &enums::PremiumFeature) -> (&'static str, &'static str) {
    use enums::PremiumFeature as F;
    match feature {
        F::IncreasedLimits => ("Doubled limits", "more channels, folders, pinned chats and longer texts"),
        F::IncreasedUploadFileSize => ("Files up to 4 GB", "instead of 2 GB"),
        F::ImprovedDownloadSpeed => ("Faster downloads", "no speed limit"),
        F::VoiceRecognition => ("Voice to text", "voice messages as text"),
        F::DisabledAds => ("No ads", "no sponsored messages in public channels"),
        F::UniqueReactions => ("More reactions", "any emoji, up to three on a message"),
        F::UniqueStickers => ("Premium stickers", "with full screen effects"),
        F::CustomEmoji => ("Custom emoji", "in messages and captions"),
        F::AdvancedChatManagement => ("Chat management", "default folder, archiving and muting new chats"),
        F::ProfileBadge => ("Profile badge", "a star beside your name"),
        F::EmojiStatus => ("Emoji status", "any emoji beside your name"),
        F::AnimatedProfilePhoto => ("Animated photos", "profile videos play in chats"),
        F::ForumTopicIcon => ("Topic icons", "custom emoji as icons of topics"),
        F::AppIcons => ("App icons", "in Telegram's mobile apps"),
        F::RealTimeChatTranslation => ("Chat translation", "whole chats in your language"),
        F::UpgradedStories => ("Stories", "stealth mode, viewers, more stories"),
        F::ChatBoost => ("Boosts", "for channels and groups"),
        F::AccentColor => ("Name colors", "and backgrounds of links and quotes"),
        F::BackgroundForBoth => ("Wallpapers for both", "the other side of a chat sees them too"),
        F::SavedMessagesTags => ("Saved Messages tags", "reactions as tags"),
        F::MessagePrivacy => ("Message privacy", "who may send you messages"),
        F::LastSeenTimes => ("Last seen", "see it while you hide yours"),
        F::Business => ("Business", "opening hours, quick replies, chatbots"),
        F::MessageEffects => ("Message effects", "animations on messages"),
        F::Checklists => ("Checklists", "shared lists of tasks"),
        F::PaidMessages => ("Paid messages", "take Stars for messages from strangers"),
    }
}

fn limit(kind: &enums::PremiumLimitType) -> &'static str {
    use enums::PremiumLimitType as L;
    match kind {
        L::SupergroupCount => "Groups and channels",
        L::PinnedChatCount => "Pinned chats",
        L::CreatedPublicChatCount => "Public links",
        L::SavedAnimationCount => "Saved GIFs",
        L::FavoriteStickerCount => "Favorite stickers",
        L::ChatFolderCount => "Folders",
        L::ChatFolderChosenChatCount => "Chats in a folder",
        L::PinnedArchivedChatCount => "Pinned chats in the archive",
        L::PinnedSavedMessagesTopicCount => "Pinned topics in Saved Messages",
        L::CaptionLength => "Letters in a caption",
        L::BioLength => "Letters in the bio",
        L::ChatFolderInviteLinkCount => "Links to a folder",
        L::ShareableChatFolderCount => "Shared folders",
        L::ActiveStoryCount => "Stories at once",
        L::WeeklyPostedStoryCount => "Stories a week",
        L::MonthlyPostedStoryCount => "Stories a month",
        L::StoryCaptionLength => "Letters in a story's caption",
        L::StorySuggestedReactionAreaCount => "Reactions on a story",
        L::SimilarChatCount => "Similar channels",
    }
}

pub async fn premium() -> Res<Premium> {
    let enums::PremiumState::PremiumState(state) = functions::get_premium_state(client()).await.map_err(err)?;
    let enums::PremiumFeatures::PremiumFeatures(more) =
        functions::get_premium_features(Some(enums::PremiumSource::Settings), client()).await.map_err(err)?;
    let plans = state.payment_options.into_iter().map(|option| {
        let plan = option.payment_option;
        Plan {
            months: plan.month_count,
            price: stars::fmt_price(&plan.currency, plan.amount),
            discount: plan.discount_percentage,
            current: option.is_current,
            link: plan.payment_link,
        }
    });
    Ok(Premium {
        state: state.state.text,
        plans: plans.collect(),
        features: more.features.iter().map(feature).collect(),
        limits: more.limits.iter().map(|l| (limit(&l.r#type), l.default_value, l.premium_value)).collect(),
        link: more.payment_link,
    })
}

/// Where a subscription is paid: a bot or an invoice.
pub async fn payment_link(link: enums::InternalLinkType) -> Res<LinkTarget> {
    apps::target(link, 0).await?.ok_or_else(|| "Subscribe in one of Telegram's own apps".into())
}

// ---- Stars -------------------------------------------------------------

/// Stars that came or went.
#[derive(Debug, Clone)]
pub struct StarMove {
    pub what: String,
    pub who: Option<Sender>,
    pub amount: String,
    pub gained: bool,
    pub refund: bool,
    pub date: i32,
}

/// Something paid for in Stars again and again.
#[derive(Debug, Clone)]
pub struct StarPlan {
    pub id: String,
    pub chat: i64,
    /// What a bot sells; a channel has none.
    pub title: String,
    pub stars: i64,
    pub period: String,
    pub until: i32,
    pub canceled: bool,
    /// Not by you: it can't go on.
    pub ended_by_bot: bool,
    /// There are too few Stars for the next payment.
    pub short: bool,
}

#[derive(Debug, Clone, Default)]
pub struct StarsPage {
    pub balance: String,
    pub count: i64,
    pub moves: Vec<StarMove>,
    /// Where older ones begin; empty: there are none.
    pub next: String,
}

/// "12", "0.35": Telegram counts in billionths.
fn fmt_amount(amount: &types::StarAmount) -> String {
    let (whole, rest) = (amount.star_count.unsigned_abs(), amount.nanostar_count.unsigned_abs());
    let whole = fmt_count(whole);
    if rest == 0 {
        return whole;
    }
    format!("{whole}.{}", format!("{rest:09}").trim_end_matches('0'))
}

fn star_move(m: &types::StarTransaction) -> StarMove {
    use enums::StarTransactionType as T;
    let user = |id: i64| (id != 0).then_some(Sender::User(id));
    let chat = |id: i64| (id != 0).then_some(Sender::Chat(id));
    let named = |name: &str, otherwise: &str| if name.is_empty() { otherwise.to_owned() } else { name.to_owned() };
    let (what, who) = match &m.r#type {
        T::PremiumBotDeposit => ("Bought from the Premium bot".into(), None),
        T::AppStoreDeposit => ("Bought in the App Store".into(), None),
        T::GooglePlayDeposit => ("Bought in Google Play".into(), None),
        T::FragmentDeposit => ("Bought on Fragment".into(), None),
        T::UserDeposit(t) => ("Stars as a gift".into(), user(t.user_id)),
        T::GiveawayDeposit(t) => ("Won in a giveaway".into(), chat(t.chat_id)),
        T::FragmentWithdrawal(_) => ("Withdrawn on Fragment".into(), None),
        T::TelegramAdsWithdrawal => ("Spent on ads".into(), None),
        T::TelegramApiUsage(_) => ("Paid broadcast".into(), None),
        T::BotPaidMediaPurchase(t) => ("Media".into(), user(t.user_id)),
        T::BotPaidMediaSale(t) => ("Media sold".into(), user(t.user_id)),
        T::ChannelPaidMediaPurchase(t) => ("Media".into(), chat(t.chat_id)),
        T::ChannelPaidMediaSale(t) => ("Media sold".into(), user(t.user_id)),
        T::BotInvoicePurchase(t) => (named(&t.product_info.title, "Purchase"), user(t.user_id)),
        T::BotInvoiceSale(t) => (named(&t.product_info.title, "Sale"), user(t.user_id)),
        T::BotSubscriptionPurchase(t) => (named(&t.product_info.title, "Subscription"), user(t.user_id)),
        T::BotSubscriptionSale(t) => (named(&t.product_info.title, "Subscription sold"), user(t.user_id)),
        T::ChannelSubscriptionPurchase(t) => ("Subscription".into(), chat(t.chat_id)),
        T::ChannelSubscriptionSale(t) => ("Subscription sold".into(), user(t.user_id)),
        T::GiftAuctionBid(t) => ("Bid for a gift".into(), Some(Sender::from(&t.owner_id))),
        T::GiftPurchase(t) => ("Gift".into(), Some(Sender::from(&t.owner_id))),
        T::GiftPurchaseOffer(_) => ("Offer for a gift".into(), None),
        T::GiftTransfer(t) => ("Gift passed on".into(), Some(Sender::from(&t.owner_id))),
        T::GiftOriginalDetailsDrop(t) => ("Gift details removed".into(), Some(Sender::from(&t.owner_id))),
        T::GiftSale(t) => ("Gift turned into Stars".into(), user(t.user_id)),
        T::GiftUpgrade(t) => ("Gift upgraded".into(), user(t.user_id)),
        T::GiftUpgradePurchase(t) => ("Gift upgrade".into(), Some(Sender::from(&t.owner_id))),
        T::UpgradedGiftPurchase(t) => ("Collectible gift".into(), user(t.user_id)),
        T::UpgradedGiftSale(t) => ("Collectible gift sold".into(), user(t.user_id)),
        T::ChannelPaidReactionSend(t) => ("Star reaction".into(), chat(t.chat_id)),
        T::ChannelPaidReactionReceive(t) => ("Star reaction received".into(), user(t.user_id)),
        T::AffiliateProgramCommission(t) => ("Affiliate commission".into(), chat(t.chat_id)),
        T::PaidMessageSend(t) => ("Paid messages".into(), chat(t.chat_id)),
        T::PaidMessageReceive(t) => ("Paid messages received".into(), Some(Sender::from(&t.sender_id))),
        T::PaidGroupCallMessageSend(t) => ("Message in a call".into(), chat(t.chat_id)),
        T::PaidGroupCallMessageReceive(t) => ("Message in a call received".into(), Some(Sender::from(&t.sender_id))),
        T::PaidGroupCallReactionSend(t) => ("Reaction in a call".into(), chat(t.chat_id)),
        T::PaidGroupCallReactionReceive(t) => ("Reaction in a call received".into(), Some(Sender::from(&t.sender_id))),
        T::SuggestedPostPaymentSend(t) => ("Suggested post".into(), chat(t.chat_id)),
        T::SuggestedPostPaymentReceive(t) => ("Suggested post received".into(), user(t.user_id)),
        T::PremiumPurchase(t) => ("Telegram Premium".into(), user(t.user_id)),
        T::BusinessBotTransferSend(t) => ("Moved to a bot".into(), user(t.user_id)),
        T::BusinessBotTransferReceive(t) => ("Moved from an account".into(), user(t.user_id)),
        T::PublicPostSearch => ("Search in public posts".into(), None),
        T::Unsupported => ("Something new to Vimgram".into(), None),
    };
    StarMove {
        what,
        who,
        amount: fmt_amount(&m.star_amount),
        gained: m.star_amount.star_count > 0 || m.star_amount.nanostar_count > 0,
        refund: m.is_refund,
        date: m.date,
    }
}

/// The balance and what changed it, from `offset` on.
pub async fn stars_page(me: i64, offset: String) -> Res<StarsPage> {
    let enums::StarTransactions::StarTransactions(found) =
        functions::get_star_transactions(Sender::User(me).to_tg(), String::new(), None, offset, 50, client())
            .await
            .map_err(err)?;
    let moves: Vec<StarMove> = found.transactions.iter().map(star_move).collect();
    for m in &moves {
        if let Some(Sender::Chat(id)) = m.who {
            let _ = load_chat(id).await;
        }
    }
    Ok(StarsPage {
        balance: fmt_amount(&found.star_amount),
        count: found.star_amount.star_count,
        moves,
        next: found.next_offset,
    })
}

pub async fn star_plans() -> Res<Vec<StarPlan>> {
    let (mut plans, mut offset) = (Vec::new(), String::new());
    loop {
        let enums::StarSubscriptions::StarSubscriptions(page) =
            functions::get_star_subscriptions(false, offset.clone(), client()).await.map_err(err)?;
        for plan in page.subscriptions {
            let _ = load_chat(plan.chat_id).await;
            let (title, ended_by_bot) = match plan.r#type {
                enums::StarSubscriptionType::Bot(bot) => (bot.title, bot.is_canceled_by_bot),
                enums::StarSubscriptionType::Channel(_) => (String::new(), false),
            };
            plans.push(StarPlan {
                id: plan.id,
                chat: plan.chat_id,
                title,
                stars: plan.pricing.star_count,
                period: stars::fmt_period(plan.pricing.period),
                until: plan.expiration_date,
                canceled: plan.is_canceled,
                ended_by_bot,
                short: plan.is_expiring,
            });
        }
        if page.next_offset.is_empty() || page.next_offset == offset {
            return Ok(plans);
        }
        offset = page.next_offset;
    }
}

pub async fn cancel_star_plan(id: String, cancel: bool) -> Res<()> {
    functions::edit_star_subscription(id, cancel, client()).await.map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn birthdays_are_read_with_and_without_a_year() {
        let day = |day, month, year| Some(Birthday { day, month, year });
        assert_eq!(Birthday::parse("31.12.1990"), day(31, 12, 1990));
        assert_eq!(Birthday::parse(" 1990-12-31 "), day(31, 12, 1990));
        assert_eq!(Birthday::parse("29.2"), day(29, 2, 0));
        for wrong in ["", "31.02.1990", "29.02.1991", "1.1.90", "1.1.2999", "12", "a.b"] {
            assert_eq!(Birthday::parse(wrong), None, "{wrong}");
        }
        assert_eq!(day(3, 5, 1990).unwrap().to_string(), "3 May 1990");
        assert_eq!(day(3, 5, 0).unwrap().typed(), "03.05");
        assert_eq!(Birthday::parse(&day(3, 5, 1990).unwrap().typed()), day(3, 5, 1990));
    }

    fn sample() -> types::ChatFolder {
        types::ChatFolder {
            name: folder_name("Work".into()),
            icon: None,
            color_id: -1,
            is_shareable: false,
            pinned_chat_ids: vec![1, 2],
            included_chat_ids: vec![3],
            excluded_chat_ids: vec![4],
            exclude_muted: false,
            exclude_read: false,
            exclude_archived: true,
            include_contacts: false,
            include_non_contacts: false,
            include_bots: false,
            include_groups: false,
            include_channels: false,
        }
    }

    #[test]
    fn a_chat_is_never_both_in_a_folder_and_left_out() {
        let mut folder = sample();
        apply(&mut folder, FolderEdit::Include(vec![2, 4, 5]));
        assert_eq!((&folder.pinned_chat_ids[..], &folder.included_chat_ids[..]), (&[2][..], &[4, 5][..]));
        assert!(folder.excluded_chat_ids.is_empty());
        apply(&mut folder, FolderEdit::Exclude(vec![2, 5]));
        assert_eq!(picked(&folder), [4]);
        assert_eq!(folder.excluded_chat_ids, [2, 5]);
        apply(&mut folder, FolderEdit::Forget(5));
        assert_eq!(folder.excluded_chat_ids, [2]);
    }

    #[test]
    fn a_rule_is_turned_over() {
        let mut folder = sample();
        for rule in FolderRule::TAKES.into_iter().chain(FolderRule::LEAVES) {
            let before = rule.is_on(&folder);
            apply(&mut folder, FolderEdit::Toggle(rule));
            assert_ne!(rule.is_on(&folder), before, "{rule:?}");
        }
    }

    #[test]
    fn only_a_login_code_is_taken_for_one() {
        assert_eq!(login_link(" tg://login?token=abc-_1\n"), Some("tg://login?token=abc-_1"));
        for wrong in ["", "tg://login?token=", "tg://resolve?domain=x", "https://t.me/login/123", "tg://login?token=a b"] {
            assert_eq!(login_link(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_login_code_is_read_from_a_picture_light_or_dark() {
        use iced::widget::qr_code;
        // Only that iced can draw it; the picture is drawn here.
        let link = "tg://login?token=AQABAgMEBQYHCAkKCwwNDg8QERITFBUWFxgZGhscHR4f";
        assert!(qr_code::Data::new(link).is_ok());
        let code = qrcode::QrCode::new(link).unwrap();
        let side = code.width() as u32;
        let mut picture = image::GrayImage::from_pixel((side + 8) * 6, (side + 8) * 6, image::Luma([255]));
        for (i, color) in code.to_colors().into_iter().enumerate() {
            let (x, y) = (i as u32 % side + 4, i as u32 / side + 4);
            if color == qrcode::Color::Dark {
                for px in 0..36 {
                    picture.put_pixel(x * 6 + px % 6, y * 6 + px / 6, image::Luma([0]));
                }
            }
        }
        assert_eq!(find_login(&picture).as_deref(), Some(link));
        image::imageops::invert(&mut picture);
        assert_eq!(find_login(&picture).as_deref(), Some(link));
        assert_eq!(find_login(&image::GrayImage::new(50, 50)), None);
    }

    #[test]
    fn stars_show_their_fractions() {
        let amount = |star_count, nanostar_count| fmt_amount(&types::StarAmount { star_count, nanostar_count });
        assert_eq!(amount(12, 0), "12");
        assert_eq!(amount(0, -350_000_000), "0.35");
        assert_eq!(amount(-3, -5), "3.000000005");
    }
}
