# vimgram

Keyboard-only, Vim-style Telegram client: Rust + [iced](https://iced.rs) + TDLib.

- Vim keys in any keyboard layout, counts, `gg`/`G`, `:` commands, `/` search
- Folders, chat list and messages side by side; `Ctrl-h`/`Ctrl-l` between them
- Photos, albums, videos, round videos, GIFs, stickers (incl. animated), voice
  messages and music with speed control, recording, reactions, replies, forwards, edits,
  scheduled and silent messages, PDF export
- Deleted messages stay visible: everything seen is archived locally
- Notifications, tray icon and autostart (Linux)

Linux (Wayland, developed on Fedora + Hyprland) is the main platform; Windows
builds come from CI and are newer (see [Roadmap](#roadmap)).

## Telegram API credentials

Every Telegram client needs its own `api_id` and `api_hash`: create an app at
<https://my.telegram.org> → *API development tools*, then put them into
`config.toml` (path below for your system):

```toml
api_id = 123456
api_hash = "..."
theme = "Tokyo Night"   # optional, see :theme; "nvim" takes Neovim's colorscheme,
                        # "nvim:catppuccin" a given one (transparent = black)
folder = "Личка"        # optional: folder to start in (by name, any case)
tray = true             # optional: tray icon (waybar `tray` module)
close_to_tray = true    # optional: closing the window keeps vimgram in the tray
prefetch_mb = 50        # optional: auto-download media up to this size (see below)
channel_media_days = 1  # optional: delete media of channels not opened for this many
                        # days (1 by default; private chats and groups keep theirs); 0 = off
open_on_select = true   # optional: moving through the chat list opens the chat beside it
                        # (read only once you move into its messages)
viewer = "side"         # optional: photos and videos open beside the chat, not full screen
clock = "12h"           # optional: times as 9:05 PM instead of 21:05
font_size = 20          # optional: message text size (15 by default), the rest of
                        # the window grows along with it; :font 20 sets it here
font = "Inter"          # optional: UI family (Inter if installed, else system sans-serif); :font sets it
                        # "dyslexic" uses bundled OpenDyslexic
                        # "default" or "system" uses system sans-serif
call_microphone = "USB" # optional: substring of a microphone name (any case)
call_speaker = "USB"    # optional: substring of a speaker name (any case)
```

Never commit or share these: they identify your app to Telegram.

## Windows

Download `vimgram-windows-x86_64.zip` from
[Releases](../../releases) (or the latest CI run's artifacts), unpack it anywhere,
create `%APPDATA%\vimgram\config\config.toml` as above and run
`vimgram\bin\vimgram.exe`. TDLib, GStreamer and the emoji font are inside.

Building it yourself (what [CI](.github/workflows/ci.yml) does):

1. Rust (MSVC toolchain), Visual Studio Build Tools, LLVM (for bindgen), CMake.
2. GStreamer **MSVC** runtime + development installers from
   <https://gstreamer.freedesktop.org/download/>, `pkg-config`
   (`choco install pkgconfiglite`), and `PKG_CONFIG_PATH` set to
   `<gstreamer>\lib\pkgconfig`, `<gstreamer>\bin` in `PATH`.
3. `.\scripts\fetch-tdlib.ps1` and `.\scripts\fetch-emoji.ps1`.
4. `.\scripts\build-rlottie.ps1` (Lottie stickers), then add `vendor\rlottie`
   to `PKG_CONFIG_PATH`.
5. `cargo build --release`, then copy `vendor\tdlib\bin\*.dll` and
   `vendor\rlottie\build\Release\rlottie.dll` next to
   `target\release\vimgram.exe`.

## Linux (Fedora)

```sh
sudo dnf install libcxx libcxxabi llvm-libunwind   # runtime deps of prebuilt TDLib
sudo dnf install gstreamer1-devel gstreamer1-plugins-base-devel rlottie-devel  # media
sudo dnf install wl-clipboard ffmpeg               # pasting images/files; odd WebM stickers
./scripts/fetch-tdlib.sh                           # TDLib 1.8.61 -> vendor/tdlib
./scripts/fetch-emoji.sh                           # color emoji iced can draw
cargo run --release
```

iced can't draw COLRv1 color fonts, which is all Fedora ships for emoji, so
`fetch-emoji.sh` puts Noto Color Emoji (bitmap version) into
`~/.local/share/vimgram/fonts/`; without it emoji are blank.

## Calls

One-to-one voice calls are available on Linux. Run `scripts/fetch-ntgcalls.sh`
to download ntgcalls 3.0.7 (LGPL-3.0). Vimgram loads `libntgcalls.so` at
runtime from beside the executable or from `vendor/ntgcalls/lib`. Set
`VIMGRAM_NTGCALLS` to an absolute path to use a different copy. Call logs
are in `calls.log` in the data directory. Set `VIMGRAM_CALL_LOG=debug` for
debug logging.
`scripts/call-loopback.py --source mic` calls between two local ntgcalls
peers, no Telegram needed, and says how loud the received audio was: a quick
check that the microphone reaches a call.

## Bots

In a bot chat, use **Start bot** or `:start` to start it. Private bot links
can also pass a start parameter. Use **Bot commands** or `:bot` to see the
bot's command menu, or send a command directly with `:bot help` or `/help`.

Every button says at its bottom right which keys press it: `gs` starts the bot,
`g/` shows its commands (when it has any), `gA` opens its app, `gK` shows or hides its reply
keyboard. The buttons under messages, on a reply keyboard, in the command menu,
the options of a poll and the comments have codes such as `;a` or `;zd`: type
one to press the button. `;` alone lights the codes up and gives them to
pictures, reactions and suggested stickers too; `↑`/`↓` then show more of the
bot's buttons and `Esc` cancels. While writing, `Alt-;` does what `;` does.

The buttons of the selected message also have numbers, left to right, then top
to bottom: `gB` is the first, `3gB` the third. `:keyboard` shows or hides the
reply keyboard and `:keyboard 3` presses its third button.

In a writable chat, use `:inline @bot query` to search through an inline bot.
Send a result by its code, with a click or with `:inline 3`. `gn` or `:inline next`
shows the next page and `gq` or `:inline close` dismisses the results.

## Mini Apps

**Open app**, `gA` or `:app` in a bot chat opens the bot's Mini App; so do app
buttons under messages (`gB`), on a reply keyboard, and app links. The app gets
a window of its own, in Vimgram's colors, one at a time; what it asks for (a
payment, your phone number, permission to write to you) is asked in that window.
On Linux this needs WebKitGTK 6 (`webkitgtk6.0` on Fedora, `webkitgtk-6.0` on
Arch, `libwebkitgtk-6.0-4` on Debian and Ubuntu). Without it, and on other
systems, the app opens in the browser, where payments and what it sends to the
bot don't work.

The keys of the window are on its buttons: `Ctrl-Enter` the app's main button,
`Ctrl-Shift-Enter` its second one, `Ctrl-b` back, `Ctrl-r` reload, `Ctrl-,`
settings, `Ctrl-1`…`Ctrl-3` the answers to a question. A held key answers
nothing, so a payment always takes a press of its own.

What an app can't use here: location, biometrics, motion sensors, QR scanning,
home screen icons and sharing to stories.

## Settings

`g,` opens the settings of your account; `1`…`7` or `h`/`l` pick a tab, `j`/`k`
move, and the keys of a row are on its buttons.

- **Profile**: photo, name, About, username, birthday, and the channel shown in
  your profile.
- **Folders**: new, rename, reorder, delete. `Enter` opens a folder: which chats
  are always in it, which are left out, and the kinds of chats it takes in
  (groups, channels, without the muted ones, …). Deleting a folder keeps its chats.
- **Security**: the two-step verification password, its recovery email, and the
  login email. Telegram lets only accounts that already have a login email
  change it.
- **Blocked**: who can't write to you; block and unblock.
- **Devices**: where your account is signed in, sign out one or all others, and
  after how long idle ones are signed out.
- **Premium**: whether you have it, prices, what it gives. `subscribe` opens
  Telegram's payment; one by card has to be finished in Telegram's own apps.
- **Stars**: balance, subscriptions and history.

To sign in on a new device by QR code, let it show its code, then press `a` in
Devices and paste a picture of the code (`Ctrl-V`), the path of the picture or
its `tg://login` link. To sign in *here* that way, press `Tab` on Vimgram's login
screen and point the phone you are signed in on at the code.

## Telegram Stars

Photos and videos sold for Stars show a blurred preview and the price: `Enter`
or a click asks whether to buy. **Pay** under an invoice and invoice links do
the same. Only `y` pays, and the question waits while you type.

Some people and groups take Stars for each message. The compose field then
shows the price, and a message is sent only after `y` (`a`: always in this
chat, until Vimgram closes; `:paid on` and `:paid off` do the same). With `n`
nothing is sent and the text comes back to the compose field.

`:stars` shows how many Stars you have, your subscriptions and the history. They are bought in Telegram's own apps,
and so is everything that is paid by card.

## Keys

Normal mode works in any keyboard layout (`о` = `j`, `Shift+п` = `G`, `х` = `[`).

| Key | Action |
|---|---|
| `j` / `k`, `5j` | move down / up (with count) |
| `gg` / `G` | top / bottom |
| `Ctrl-d` / `Ctrl-u` | half page down / up |
| `h` / `l`, `Ctrl-h` / `Ctrl-l` | focus the pane to the left / right: folders ↔ chat list ↔ messages (`j`/`k`, `gg`/`G` move through folders there, `Enter` goes to the chats) |
| `Tab` | switch between chat list and messages |
| `J` / `K`, `gt` / `gT`, `3gt`, `Alt-1…9` | next / previous / n-th folder |
| `Enter`, `o` | open chat (a channel opens beside the list, focus stays there; `Enter` again goes to the posts); view photo or video; play voice message or music; download a file into `~/Downloads` (files show their name and size and are never downloaded by themselves; a name taken gets ` (1)`); show a spoiler (text or media; clicking it does too) |
| `go`, `gO` | open the document in its default app, or select it in the file manager. Both download it first if needed. Prefix a number for an album of files, for example `2gO` for the second file |
| `i`, `I`, `a`, `A`, click the message field | enter insert mode for a message (`i` also works in the login field). `I` starts at the beginning, and `a`/`A` or a click starts at the end of the draft |
| `r` | reply to the message under the cursor |
| `R` | react to the message: `h`/`j`/`k`/`l` + `Enter` or `1`–`9` picks, `/` searches, the same reaction again takes it back; clicking a reaction under a message toggles it too |
| `cc`, `e` | edit your message |
| `f` | forward: pick a chat, `Enter` sends; `v` marks several chats (✓), `Enter` then sends to all of them; `i` writes a comment that goes before the forwarded messages (`Enter` in it sends too) |
| `v` | mark / unmark the message (✓), with gaps between marked ones; then `f` forward, `y` copy their text, `d` delete all of them; `Esc` clears the marks |
| `V` | Visual: select messages with `j`/`k`/`gg`/`G`, then `f` forward, `y` copy their text, `d` delete, `v` marks the whole range; `V`/`Esc` ends it |
| `dd` | delete message: `y` for everyone, `m` only for me |
| `ga`, `:attach [path]` | attach photos, videos or files (system file picker without a path); `Enter` sends, the text is the caption |
| `gp`, click on the pinned bar, `:pinned` | jump to the pinned message the bar shows (the newest one above the cursor; `3 / 5` on the right counts them, the oldest is 1); `gp` again goes to the one before it, round to the newest; after it `n` / `N` go to the older / newer pinned messages |
| `S`, `:pin` | pin the message under the cursor, or unpin a pinned one; asks first: in a group `y` pins and tells everyone, `s` pins silently, in a private chat `y` pins for both and `m` only for you |
| `gP`, click on the `3 / 5` counter, `:pins` | only the pinned messages, oldest at the top, the cursor on the one the bar showed; `Enter` (on one without media to open) or `Esc` goes to the one under the cursor among all messages |
| `gf`, click on the reply quote or "Forwarded from" | go to the original of a forwarded message (channel posts and Saved Messages say where it is; otherwise its author's chat), or to the message replied to |
| `gx`, `3gx`, click on a link | open the first, third, or clicked link of the message, counting in text order: t.me links and @mentions open here, at the post; web and e-mail links in the browser; a #hashtag shows only the chat's messages with it (`Esc` shows all again, at the message under the cursor) |
| click on monospace text | copy the full inline code span or code block to the clipboard |
| `gu`, `gk` | the first unread message of the topmost private chat (`gu`) or channel (`gk`) with unread ones, opened in the folder it is in |
| `gc`, click on "💬 N comments" | the comments of a channel post: `i` comments, `r` answers a comment, `Esc` (or `Ctrl-o`) goes back to the post |
| `Ctrl-o`, `Ctrl-i` | back to the chat (and message, and folder) you came from — by `gu`/`gk`, `gf`, `gc`, a t.me link or opening another chat — and forward again |
| `;` and the letters on a button (`Alt-;` while writing) | press that button: see [Bots](#bots) |
| `Alt-e`, `Ctrl-.`, `ge`, `:emoji` | focus the Emoji tab in the current writable chat. Use `h`/`j`/`k`/`l` to move, `Enter` to insert, `Tab`/`[`/`]`/`1`-`0` to switch groups, and `/` to search. `Esc` leaves the search or releases keyboard focus, keeping the sidebar visible |
| `Alt-i`, `gi`, click the chat header | open and focus the Profile tab. Use `j`/`k` or the arrow keys to move and `y` or `Enter` to copy a field. Hover the masked phone number to reveal it. `Esc` returns focus to the chat |
| `gI`, click on the name or picture beside a message | the profile of who wrote the message under the cursor, in the Profile tab: the same keys, and `i` (or `Enter` on **Open chat**) opens the chat with them; `Ctrl-o` comes back to the message. `Alt-i` shows the open chat's profile again |
| `gr`, click on the name in a reply quote | the profile of who wrote the message replied to, or the one forwarded |
| `Alt-o`, `gm`, `:media [kind]` | open and focus the Media tab: the photos and videos, files, links, music, voice messages and GIFs of the chat, newest first, with how many there are. `Tab`/`[`/`]` or `1`-`6` pick the kind, `h`/`j`/`k`/`l` move, `Enter` or a click views, plays, saves and opens the file or follows the link, `gf` goes to the message in the chat, `gg`/`G` to the first and last, `y` copies the link or file name, `Esc` returns focus to the chat |
| `:me` | your own profile. `c` or `Enter` on the first name, last name or About changes it, `c` on the photo picks a new one |
| `:firstname Name`, `:lastname Name`, `:bio text`, `:avatar [path]` | the same from anywhere; `-` clears the last name or the bio |
| `o` in Profile, or `Enter` on the avatar | enlarge the profile photo. Use `j`/`k` or the arrow keys to browse available photos and `Esc` to return to Profile |
| `g,`, `:settings [tab]`, the gear under the folders | [settings](#settings): profile, folders, security, blocked, devices, Premium, Stars. `:username`, `:birthday`, `:security`, `:blocked`, `:devices`, `:premium` go straight there |
| `:sidebar on`, `:sidebar off` | enable or hide the sidebar (Emoji, Profile, Media). The setting is remembered across restarts |
| **Last observed online** in Profile | for `last seen recently`, shows the most recent time the running client received an online status from Telegram. The timestamp is saved locally across restarts |
| One emoji in the compose field | matching static and animated stickers. Click a sticker to send it, or use `↑` while typing to select the first suggestion, `←`/`→` to move, and `Enter` to send |
| `gh`, click on "edited" | how the message was edited: its earlier texts under it, oldest first, each with when it was written; `gh` again hides them. Telegram keeps only the last text, so the client records every change it sees (from then on, in any chat, in the archive) |
| `yy`, `Y` | copy message text (or chat title) to the clipboard |
| `gy` | copy part of the message text: a cursor in it (`READ`), the moves of Text mode, then `yiw` (the word), `yw`, `ye`, `y$`, `yy`, or `v`/`V` to select and `y`; copying or `Esc` goes back |
| `p` / `P` | paste the clipboard at the end / start of the message; a copied image or file becomes an attachment |
| `q` | record a voice message; `q`/`Enter` sends, `Esc` discards |
| `Space` | play / pause voice message, music or video |
| `gC`, `:call` | call the person in the open private chat |
| `Alt-a`, `:answer` | answer an incoming call |
| `Alt-x`, `:hangup` | hang up or decline a call |
| `Alt-m`, `:mic` | mute or unmute the call microphone |
| `gv`, click on the player bar | back to the voice message or music playing in another chat (the bar above the chat shows it; `gS` or ✕ stops) |
| `]` `+` / `[` `-` / `=` | speed up / down (0.25x–5x) / reset to 1x; voice messages, music, videos and round videos each remember their own speed |
| `m` | mute or unmute the chat (under the cursor in the list, otherwise the open one) |
| `U` | leave the group or unsubscribe from the channel (asks first); joins one you are not in. Channels you can't post in show these two keys instead of the compose line |
| `}` / `{`, `:volume 70` | volume up / down by 10% (or set it); one volume for videos, voice messages and music, remembered |
| `H` / `L` | seek voice message or music −1s / +1s; with the mouse: click on a voice message's waveform, drag the progress of music or of a video |
| `Esc`, `Ctrl-[` | normal mode; cancel reply, edit, forward, filter, attachment; with nothing to cancel asks to quit (`y`/`Enter`) |
| `/` | chat list: filter chats, and search Telegram: your other chats, public channels, groups and users, then the messages of all your chats below them (`Enter` on one opens its chat there); message pane: search messages (`/#tag`: only the messages with that hashtag, like clicking it) |
| `n` / `N` | next (older) / previous (newer) search match, or pinned message after `gp` |
| `G`, the ↓ button | back to the latest messages (also after a search or date jump) |
| `:q` | quit |
| `:date 01.05.2024` (`01.05`, `2024-05-01`, `yesterday`) | jump to a day |
| `:silent`, `Alt-Enter` in insert mode | send the composed message without sound (marked `silent` once sent) |
| `t` / `T`, `3t` | in a message with times like `1:23` that replies to a voice message, music, video or round video (or carries one): play it from the next / previous time, or from the third. The times are links (a click plays from there) and the one played from is marked |
| `Alt-t` | while a voice message, video or round video plays: put its current time (`1:23`) in the message being written, as a reply to it, so Telegram makes the time a link to that moment. `Alt-p` pauses or resumes it and `Alt-h`/`Alt-l` move it a second back or forward, to pick the moment without leaving the text (the bar shows the time `Alt-t` would put) |
| `:later 21:00` (`+30m`, `+2h`, `01.11 09:00`) | schedule the composed message |
| `:poll Question \| A \| B \| C` | send a poll (2 options or more, as many as Telegram allows, usually 10); `-m` allows several answers, `-p` makes it public: `:poll -m -p Lunch? \| Pizza \| Sushi` |
| `:quiz Question \| *Right \| Wrong \| ? Why` | send a quiz: `*` marks the right option, an optional last part `? …` is the explanation |
| `:vote 2`, `:vote 1 3`, `:vote` | vote on the poll under the cursor (Enter types `:vote `), vote for several options, or take the vote back |
| `:stoppoll` | close your own poll under the cursor |
| `:voters` | show or hide who voted for each option of a public poll (or click its vote count); the last few voters are named beside the count |
| `:export [path]` | export the chat to PDF (default `~/Documents/vimgram/`) |
| `:posts [query]` | also find posts of public channels for the chat filter (or `query`), below the other results; Telegram allows a few free searches a day, none paid |
| `:search word`, `:folder name`, `:theme name`, `:speed 1.5`, `:42` | commands |
| `:autostart [on\|off]` | start with the session, in the tray (off by default) |
| `gb`, `:bionic [on\|off]` | bionic reading: the first letters of every word in messages bold and the rest a bit faded, for the eye to skim on; remembered |
| `:font` | show the current family and message text size |
| `:font 20` | change the size; it is written to the config and kept |
| `:font Inter`, `:font Noto Sans`, `:font dyslexic`, `:font default` | switch the typeface (OpenDyslexic is bundled); it is written to the config and kept |
| `:cleancache [days]` | delete cached media unused for that many days (default 7; also done weekly) |
| `:restart` | close and start again: after a rebuild, the new binary |
| `:help` | key summary |

Command line: `↑`/`↓` (or `Ctrl-p`/`Ctrl-n`) recall earlier `/` searches and `:` commands
starting with what you typed; the history survives restarts.
While you type a `:` command, the commands it may be are listed above the line, each with
what it takes. `Tab` puts in the only match, or the next one when there are several
(`Shift-Tab` the previous); a click puts one in. Arguments complete too: theme, folder
and font names, `on`/`off`, poll options for `:vote`, and files for `:attach` and
`:export` (`/` after a folder goes into it).

Insert mode: `Enter` sends, `Shift+Enter` new line, `Ctrl-v` paste (text, or a copied
image / files as attachments), `Ctrl-w` delete word, `Ctrl-u` delete to start, `↑`/`↓` move a line up / down
(as the text wraps on screen), `↑` in an empty line edits your last message. `Esc` with some text
written goes to Text mode instead of the message list. What you write is the chat's draft: Telegram gets it every second while you type, so it
shows on your other devices, and opening the chat again (here or there) brings it back.

Text mode (`TEXT` in the status line): Vim keys inside the message being written. `h`/`l`,
`w`/`b`/`e` (`W`/`B`/`E`), `0`/`^`/`$`, `j`/`k` between lines as they wrap on screen (`3j`, `dj` take lines of the text), `gg`/`G` move; `d`, `c`, `y`
take a motion (`dw`, `cw`, `d$`, `y2w`) or a text object (`diw`, `ciw`, `yaw`, `daW`),
doubled for the whole line (`dd`, `cc`, `yy`); `x`/`X`, `D`, `C`, `s`/`S`, `Y`, `~`;
`i`/`a`/`I`/`A`/`o`/`O` go back to typing; `p`/`P` paste; `u` undo, `Ctrl-r` redo; counts
work (`3w`, `2dd`). `v` selects chars, `V` whole lines (`VISUAL`, `V-LINE`): the moves and
`iw`/`aw` widen it, `o` goes to its other end, then `d`/`x`, `c`/`s`, `y`, `~`/`u`/`U`
(swap / lower / upper case) act on it, `D`, `C`, `Y` on its lines; `Esc` ends it. `Enter`
sends, `Esc` goes to the message list, the text stays. Two to ten photos and videos go as an album. Music files (mp3, m4a, flac, ogg, opus,
wav) go as music, with title and artist from their tags; several of them as an album too.

When a voice or round video message ends and the very next message is one too, it plays
next (voice messages also from another chat; round videos while their chat is open). Music
plays on the same way, track after track, but only into more music. A voice message or track left
for another one (or for a video, or stopped with ✕) goes on where it was, 5 seconds earlier.

Photo/video viewer: `j`/`k` next/previous, `h`/`l` (or `H`/`L`, `←`/`→`) seek ±1s, `Space` pause,
`[` `]` `=` speed, `↑`/`↓` (or `{` `}`) volume, `m` sound off / on, `Esc` close. Under a video: time played, progress and length.
`s` switches between full screen and beside the chat (`viewer = "side"` starts there). Beside the
chat `Tab` (or `Ctrl-h`) gives the keys back to the messages while it plays on, `Tab` or `l` there
(or a click on it) returns to it, and `Esc` in the messages closes it.

Mouse: click folders, chats, messages and media; the wheel moves the cursor.

A message taller than the window scrolls with `j`/`k` before the cursor moves on.

In channels you run, the name of the admin who wrote a post stands after its time, even when
the channel does not sign posts (only its admins see it then).

## Archive, notifications, tray

Every message the client sees is kept whole in `~/.local/share/vimgram/archive.sqlite`,
and every media file it downloads is hard-linked into `~/.local/share/vimgram/media/`
(no extra space while TDLib has the file too). Messages deleted later stay visible with
their photos, voice messages, stickers and videos, marked as deleted. Every text an edited
message had is kept there too (`gh` shows them). TDLib removes the
files of deleted messages, so media of incoming messages in private chats and groups is
downloaded right away (up to `prefetch_mb`), except files (documents), which wait for `Enter`. Links of messages still alive after 30 days
are dropped; in channels, after `channel_media_days`.

New messages raise desktop notifications with the chat photo (and the app icon in its
corner) unless the chat is muted or open and focused; clicking one opens the chat. Once
the chat is read (here or on another device) its notifications are withdrawn.

Tray (Linux): left click shows / hides the window, the menu has Quit. Wayland can't hide a
window, so "hide" closes it and vimgram keeps running; `:q` quits. `:autostart on`
enables a systemd user service bound to `graphical-session.target` when the session has
one (uwsm, or a Hyprland config starting such a target), otherwise an XDG autostart
entry; both start vimgram with `--hidden`, in the tray.

App menu (Linux): every start of a release build writes
`~/.local/share/applications/vimgram.desktop` pointing at that executable, so
launchers (`wofi --show drun`, rofi, fuzzel) and desktops list vimgram after the first
`cargo run --release`.
Starting vimgram again (Linux, macOS) shows the window of the one already running, on
Hyprland also brought to the front, and exits; a second start with `--hidden` just exits.

## Where things are

| Linux | Windows | What |
|---|---|---|
| `~/.config/vimgram/config.toml` | `%APPDATA%\vimgram\config\config.toml` | settings |
| `~/.local/share/vimgram/db` | `%APPDATA%\vimgram\data\db` | TDLib database (session, chats, sticker files) |
| `~/.local/share/vimgram/files` | `%APPDATA%\vimgram\data\files` | media cache: photos, videos, voice messages, documents. Files unused for a week are deleted weekly (`:cleancache`); those of channels after `channel_media_days` (checked at start and every 6 hours) |
| `~/.local/share/vimgram/archive.sqlite`, `media/` | `%APPDATA%\vimgram\data\…` | archive of messages and their media (kept) |
| `~/.cache/vimgram` | `%LOCALAPPDATA%\vimgram\cache` | pasted images, notification images |

Nothing is saved to `~/Downloads` but files you download with `Enter`, `go` or `gO`. The session in `db` is a logged-in Telegram
account: keep it private.

## Development

`[profile.release]` builds incrementally: after a change `cargo run --release` rebuilds in
seconds; without changes it starts right away. `./target/release/vimgram` runs the last
build without checking for changes.

## Roadmap

- Windows: tray icon, notifications under vimgram's own name that are withdrawn
  once read, an installer with a Start menu entry, a slimmer GStreamer bundle
- Linux release builds (TDLib next to the binary, `$ORIGIN` rpath)
- Custom emoji in reactions and messages
- Simplify common controls, starting with opening the current chat's profile
  with a single keypress

## Releases

Pushes to `main` and pull requests are built on Linux, Windows and macOS and
tested on Linux and macOS. A push to `main` that raises `version` in
`Cargo.toml` publishes a release once the build passes: tag `vX.Y.Z` and the
Windows zip on [Releases](../../releases). Pushing a `vX.Y.Z` tag by hand
does the same.

## License

[MIT](LICENSE). Release builds bundle TDLib (BSL-1.0), GStreamer (LGPL-2.1+,
linked dynamically), rlottie (MIT) and Noto Color Emoji (OFL-1.1) under their own licenses.
