//! Completion of `:` commands: their names, then their arguments.

use std::path::{Path, PathBuf};

use crate::tg::shared::SharedKind;

pub struct Command {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    /// What it takes, as shown beside the name.
    pub args: &'static str,
    pub about: &'static str,
}

const fn cmd(name: &'static str, aliases: &'static [&'static str], args: &'static str, about: &'static str) -> Command {
    Command { name, aliases, args, about }
}

/// Every command `App::run_command` knows, in the order offered.
pub const COMMANDS: &[Command] = &[
    cmd("answer", &[], "", "answer an incoming call"),
    cmd("app", &[], "", "open the bot's Mini App"),
    cmd("attach", &["a"], "path", "attach a file"),
    cmd("autostart", &[], "[on|off]", "start with the system"),
    cmd("avatar", &[], "[path]", "change your profile photo"),
    cmd("bio", &[], "text | -", "change your bio"),
    cmd("bionic", &[], "[on|off]", "bold word starts"),
    cmd("birthday", &[], "31.12.1990 | -", "change your birthday"),
    cmd("blocked", &[], "", "people you blocked"),
    cmd("bot", &[], "[command]", "show or send a bot command"),
    cmd("call", &[], "", "call the person in the open chat"),
    cmd("cleancache", &[], "[days]", "delete files unused for days (7)"),
    cmd("colorscheme", &["colo"], "[name]", "same as :theme"),
    cmd("date", &["d"], "01.05.2024", "jump to a day"),
    cmd("devices", &[], "", "where you are signed in; let a new device in"),
    cmd("emoji", &[], "", "open the emoji picker"),
    cmd("export", &[], "[path]", "save the chat to a file"),
    cmd("firstname", &[], "name", "change your first name"),
    cmd("folder", &["f"], "[name]", "go to a folder"),
    cmd("font", &[], "[size|family]", "text size or typeface"),
    cmd("hangup", &[], "", "hang up or decline a call"),
    cmd("help", &["h"], "", "show the keys"),
    cmd("inline", &[], "@bot [query] | N | next | close", "search and send inline bot results"),
    cmd("keyboard", &[], "[N]", "toggle the bot keyboard or press a button"),
    cmd("lastname", &[], "name | -", "change your last name"),
    cmd("later", &["schedule"], "21:00, +30m", "send at a time"),
    cmd("me", &[], "", "your own profile"),
    cmd("media", &[], "[kind]", "photos, files, links… of the chat"),
    cmd("mic", &[], "", "toggle the call microphone"),
    cmd("nohlsearch", &["noh", "nohl"], "", "clear the search filter"),
    cmd("paid", &[], "[on|off]", "pay for messages here without asking"),
    cmd("pin", &[], "", "pin or unpin the message"),
    cmd("pinned", &[], "", "jump to the pinned message"),
    cmd("pins", &[], "", "list pinned messages"),
    cmd("poll", &[], "[-m] [-p] Q | A | B", "send a poll"),
    cmd("posts", &[], "[query]", "search public posts"),
    cmd("premium", &[], "", "Telegram Premium"),
    cmd("quit", &["q", "q!", "qa", "qa!", "wq", "x"], "", "quit"),
    cmd("quiz", &[], "Q | *Right | B | ? why", "send a quiz"),
    cmd("restart", &["res"], "", "restart Vimgram"),
    cmd("search", &["s"], "text", "search messages in the chat"),
    cmd("security", &[], "", "two-step verification, login email"),
    cmd("settings", &["set"], "[tab]", "profile, folders, security, devices…"),
    cmd("sidebar", &[], "[on|off]", "the emoji, profile and media sidebar"),
    cmd("silent", &[], "", "send without sound"),
    cmd("speed", &[], "0.25–5", "playback speed"),
    cmd("start", &[], "", "start the bot"),
    cmd("stars", &[], "", "your Stars, subscriptions and history"),
    cmd("stoppoll", &[], "", "close your poll"),
    cmd("theme", &[], "[name]", "change the colors"),
    cmd("username", &[], "name | -", "change your username"),
    cmd("volume", &[], "[0–100]", "playback volume"),
    cmd("vote", &[], "[N…]", "vote on the poll; none retracts"),
    cmd("voters", &[], "", "who voted in the poll"),
];

/// A completion offered.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// What replaces the text being completed.
    pub text: String,
    /// Shown beside it: what it takes.
    pub args: String,
    pub about: String,
}

impl Item {
    fn plain(text: impl Into<String>) -> Self {
        Self { text: text.into(), args: String::new(), about: String::new() }
    }
}

/// What the text before the cursor may become: `items` replace it from
/// byte `start` on.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Completion {
    pub start: usize,
    pub items: Vec<Item>,
}

/// What arguments come from.
pub struct Sources<'a> {
    pub themes: Vec<String>,
    pub folders: Vec<String>,
    pub fonts: &'a [String],
    /// The options of the poll under the cursor.
    pub poll: Vec<String>,
    /// The entries of a directory: name and whether it is one.
    pub list_dir: &'a dyn Fn(&Path) -> Vec<(String, bool)>,
    pub home: Option<PathBuf>,
}

/// Completions of `before`, the command line up to the cursor.
pub fn complete(before: &str, src: &Sources) -> Completion {
    let Some((name, arg)) = before.split_once(' ') else {
        return Completion { start: 0, items: commands(before) };
    };
    let start = name.len() + 1 + (arg.len() - arg.trim_start().len());
    let arg = arg.trim_start();
    let Some(command) = find(name) else {
        return Completion::default();
    };
    let named = |names: &[String]| Completion { start, items: by_name(names, arg) };
    match command.name {
        "theme" | "colorscheme" => {
            let mut themes = src.themes.clone();
            themes.push("nvim".into());
            named(&themes)
        }
        "folder" => named(&src.folders),
        "font" => {
            let mut fonts = vec!["dyslexic".to_owned(), "default".to_owned()];
            fonts.extend(src.fonts.iter().cloned());
            named(&fonts)
        }
        "autostart" | "bionic" | "paid" | "sidebar" => named(&["on".to_owned(), "off".to_owned()]),
        "attach" | "avatar" | "export" => Completion { start, items: paths(arg, src) },
        "media" => named(&SharedKind::ALL.map(|kind| kind.title().to_lowercase())),
        "vote" => {
            // Each number is a word of its own.
            let word = arg.rsplit(' ').next().unwrap_or("");
            let items = (src.poll.iter().enumerate())
                .map(|(i, option)| Item { text: (i + 1).to_string(), args: String::new(), about: option.clone() })
                .filter(|item| item.text.starts_with(word))
                .collect();
            Completion { start: before.len() - word.len(), items }
        }
        _ => Completion::default(),
    }
}

/// The command a typed name (or alias) stands for.
pub fn find(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.name == name || c.aliases.contains(&name))
}

/// Commands whose name or an alias starts with `typed`.
fn commands(typed: &str) -> Vec<Item> {
    if typed.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        return Vec::new();
    }
    COMMANDS
        .iter()
        .filter(|c| c.name.starts_with(typed) || c.aliases.iter().any(|a| a.starts_with(typed)))
        .filter(|c| c.name != typed)
        .map(|c| Item { text: c.name.into(), args: c.args.into(), about: c.about.into() })
        .collect()
}

/// `names` starting with `typed`, then those that only contain it, both
/// ignoring case, spaces and punctuation.
fn by_name(names: &[String], typed: &str) -> Vec<Item> {
    let key = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    let wanted = key(typed);
    let mut starts = Vec::new();
    let mut contains = Vec::new();
    for name in names {
        let k = key(name);
        if name == typed {
            continue;
        } else if k.starts_with(&wanted) {
            starts.push(Item::plain(name));
        } else if k.contains(&wanted) {
            contains.push(Item::plain(name));
        }
    }
    starts.extend(contains);
    starts
}

/// Files and folders that `typed` may go on to name; folders end in `/`.
fn paths(typed: &str, src: &Sources) -> Vec<Item> {
    let (dir, prefix) = match typed.rfind('/') {
        Some(at) => typed.split_at(at + 1),
        None => ("", typed),
    };
    let listed = match (dir.strip_prefix("~/"), &src.home) {
        _ if dir.is_empty() => PathBuf::from("."),
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(dir),
    };
    let mut entries: Vec<(String, bool)> = (src.list_dir)(&listed)
        .into_iter()
        .filter(|(name, _)| name.starts_with(prefix) && (prefix.starts_with('.') || !name.starts_with('.')))
        .collect();
    // Folders first, then by name.
    entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    entries
        .into_iter()
        .map(|(name, is_dir)| Item::plain(format!("{dir}{name}{}", if is_dir { "/" } else { "" })))
        .collect()
}

/// The entries of a directory, for `Sources::list_dir`.
pub fn read_dir(dir: &Path) -> Vec<(String, bool)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .take(2000)
        .map(|e| {
            let is_dir = std::fs::metadata(e.path()).is_ok_and(|m| m.is_dir());
            (e.file_name().to_string_lossy().into_owned(), is_dir)
        })
        .collect()
}

/// `text` from `completion` applied: `line` with the completed part replaced,
/// and where the cursor goes.
pub fn apply(line: &str, cursor: usize, start: usize, text: &str) -> (String, usize) {
    let start = start.min(cursor);
    let mut out = String::with_capacity(line.len() + text.len());
    out.push_str(&line[..start]);
    out.push_str(text);
    let at = out.len();
    out.push_str(&line[cursor..]);
    (out, at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sources(dir: &dyn Fn(&Path) -> Vec<(String, bool)>) -> Sources<'_> {
        Sources {
            themes: vec!["Dark".into(), "Tokyo Night Storm".into(), "Catppuccin Mocha".into()],
            folders: vec!["All chats".into(), "Work".into()],
            fonts: &[],
            poll: vec!["Tea".into(), "Coffee".into()],
            list_dir: dir,
            home: Some(PathBuf::from("/home/u")),
        }
    }

    fn texts(c: &Completion) -> Vec<&str> {
        c.items.iter().map(|i| i.text.as_str()).collect()
    }

    fn none(_: &Path) -> Vec<(String, bool)> {
        Vec::new()
    }

    #[test]
    fn every_command_is_named_once() {
        let mut names: Vec<&str> = COMMANDS.iter().flat_map(|c| std::iter::once(c.name).chain(c.aliases.iter().copied())).collect();
        let all = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), all);
    }

    #[test]
    fn names_complete_by_prefix_and_alias() {
        let src = sources(&none);
        assert_eq!(texts(&complete("vo", &src)), ["volume", "vote", "voters"]);
        assert_eq!(texts(&complete("f", &src)), ["firstname", "folder", "font"]);
        // An alias offers its command; a full name needs nothing more.
        assert_eq!(texts(&complete("colo", &src)), ["colorscheme"]);
        assert_eq!(texts(&complete("theme", &src)), Vec::<&str>::new());
        assert_eq!(complete("", &src).items.len(), COMMANDS.len());
        assert!(complete("12", &src).items.is_empty());
    }

    #[test]
    fn arguments_complete_from_what_the_app_has() {
        let src = sources(&none);
        let themes = complete("theme tok", &src);
        assert_eq!((themes.start, texts(&themes)), (6, vec!["Tokyo Night Storm"]));
        assert_eq!(texts(&complete("colo mocha", &src)), ["Catppuccin Mocha"]);
        assert_eq!(texts(&complete("f w", &src)), ["Work"]);
        assert_eq!(texts(&complete("bionic o", &src)), ["on", "off"]);
        assert_eq!(texts(&complete("font dys", &src)), ["dyslexic"]);
        let vote = complete("vote 1 ", &src);
        assert_eq!((vote.start, texts(&vote)), (7, vec!["1", "2"]));
        assert_eq!(vote.items[1].about, "Coffee");
        assert!(complete("nosuch x", &src).items.is_empty());
        assert!(complete("help x", &src).items.is_empty());
    }

    #[test]
    fn paths_complete_folders_first_and_hide_dotfiles() {
        let dir = |p: &Path| {
            assert!(p == Path::new("/home/u/Do") || p == Path::new("."), "{p:?}");
            vec![("notes.txt".into(), false), ("Docs".into(), true), (".hidden".into(), false), ("Downloads".into(), true)]
        };
        let src = sources(&dir);
        assert_eq!(texts(&complete("attach ", &src)), ["Docs/", "Downloads/", "notes.txt"]);
        assert_eq!(texts(&complete("a .h", &src)), [".hidden"]);
        let home = complete("attach ~/Do/D", &src);
        assert_eq!((home.start, texts(&home)), (7, vec!["~/Do/Docs/", "~/Do/Downloads/"]));
    }

    #[test]
    fn applying_keeps_the_text_after_the_cursor() {
        assert_eq!(apply("theme tok", 9, 6, "Tokyo Night"), ("theme Tokyo Night".into(), 17));
        assert_eq!(apply("vo x", 2, 0, "vote"), ("vote x".into(), 4));
    }
}
