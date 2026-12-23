//! Mini Apps (Web Apps). The page lives in its own process, `vimgram
//! --webapp`, so that a page that hangs or crashes takes nothing with it, and
//! GTK never meets iced. The two talk in lines of JSON: `Command`s go to the
//! helper's stdin, `Event`s come from its stdout. Everything that touches the
//! account (payments, the phone number, messages) is decided in Vimgram, the
//! helper only shows the question.
//!
//! WebKitGTK is loaded at run time, like the library for calls: without it
//! (or on another system) the page opens in the browser, where all but the
//! talk with Telegram works.

use std::io::{BufRead, BufReader, Write};
use std::process::{ChildStdin, Stdio};

use futures::channel::mpsc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Name given to Telegram and the page (`Telegram.WebApp.platform`).
pub const PLATFORM: &str = "vimgram";

/// Colors of the page: `Telegram.WebApp.themeParams`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Colors {
    pub background: u32,
    pub secondary: u32,
    pub text: u32,
    pub hint: u32,
    pub link: u32,
    pub button: u32,
    pub button_text: u32,
    pub danger: u32,
}

impl Colors {
    fn params(&self) -> Value {
        let hex = |color: u32| format!("#{:06x}", color & 0xff_ffff);
        json!({
            "bg_color": hex(self.background),
            "secondary_bg_color": hex(self.secondary),
            "header_bg_color": hex(self.background),
            "bottom_bar_bg_color": hex(self.secondary),
            "section_bg_color": hex(self.background),
            "section_separator_color": hex(self.secondary),
            "text_color": hex(self.text),
            "accent_text_color": hex(self.link),
            "section_header_text_color": hex(self.link),
            "subtitle_text_color": hex(self.hint),
            "destructive_text_color": hex(self.danger),
            "hint_color": hex(self.hint),
            "link_color": hex(self.link),
            "button_color": hex(self.button),
            "button_text_color": hex(self.button_text),
        })
    }
}

/// The first line the helper reads. Not on its command line: the address
/// holds the user's signed data, and any process may read command lines.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Start {
    pub url: String,
    pub title: String,
    pub colors: Colors,
    /// Cookies and storage of the pages.
    pub data: std::path::PathBuf,
    pub cache: std::path::PathBuf,
    pub fullscreen: bool,
}

/// What Vimgram tells the helper.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Command {
    /// An event for the page.
    Post { name: String, data: Value },
    /// A question over the page. The page can't draw there, nor answer it.
    Ask { id: u64, text: String, yes: String },
    Close,
}

/// What the helper tells Vimgram.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Event {
    /// The page asks for something the helper can't do itself.
    Page { name: String, data: Value },
    /// A link that leaves the page.
    Open(String),
    Answer { id: u64, yes: bool },
    /// No web view here: the page needs the browser.
    Unavailable(String),
    /// The window is closed.
    Closed,
}

/// The running helper. Dropped, it closes its window.
pub struct Host {
    stdin: ChildStdin,
}

impl Host {
    pub fn send(&mut self, command: &Command) {
        // A helper that is gone reports `Event::Closed` on its own.
        let _ = write_line(&mut self.stdin, command);
    }

    pub fn post(&mut self, name: &str, data: Value) {
        self.send(&Command::Post { name: name.to_owned(), data });
    }
}

fn write_line(out: &mut impl Write, value: &impl Serialize) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    out.write_all(&line)?;
    out.flush()
}

/// Open a page in a window of its own; its events end with `Closed`.
pub fn open(start: &Start) -> Result<(Host, mpsc::UnboundedReceiver<Event>), String> {
    // The binary may have been rebuilt since the start; this names the one running.
    #[cfg(target_os = "linux")]
    let program = std::path::PathBuf::from("/proc/self/exe");
    #[cfg(not(target_os = "linux"))]
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut child = std::process::Command::new(program)
        .arg("--webapp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Can't open the app window: {e}"))?;
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err("Can't talk to the app window".into());
    };
    write_line(&mut stdin, start).map_err(|e| format!("Can't open the app window: {e}"))?;
    let (events, receiver) = mpsc::unbounded();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(event) = serde_json::from_str(&line) {
                let _ = events.unbounded_send(event);
            }
        }
        let _ = child.wait();
        let _ = events.unbounded_send(Event::Closed);
    });
    Ok((Host { stdin }, receiver))
}

/// `vimgram --webapp`: the helper itself.
pub fn main() {
    let mut line = String::new();
    let start = std::io::stdin().read_line(&mut line).ok().and_then(|_| serde_json::from_str::<Start>(&line).ok());
    let Some(start) = start else {
        eprintln!("vimgram: --webapp is started by Vimgram itself");
        return;
    };
    if let Err(e) = run(start) {
        emit(&Event::Unavailable(e));
    }
}

#[cfg(target_os = "linux")]
fn run(start: Start) -> Result<(), String> {
    gtk::run(start)
}

#[cfg(not(target_os = "linux"))]
fn run(_: Start) -> Result<(), String> {
    Err("Mini Apps have a window of their own only on Linux".into())
}

fn emit(event: &Event) {
    let _ = write_line(&mut std::io::stdout().lock(), event);
}

/// The data of an event as the page gave it: JSON in a string, or nothing.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn page_event(message: &str) -> Option<(String, Value)> {
    let (name, data): (String, Value) = serde_json::from_str(message).ok()?;
    let data = match data {
        Value::String(text) => serde_json::from_str(&text).unwrap_or(Value::Null),
        other => other,
    };
    Some((name, data))
}

/// What the page is told at once: things there is none of here. Without an
/// answer some pages wait forever.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn refusal(name: &str, data: &Value) -> Option<(&'static str, Value)> {
    let unsupported = || json!({ "error": "UNSUPPORTED" });
    let request = || json!({ "req_id": data["req_id"], "error": "UNSUPPORTED" });
    Some(match name {
        "web_app_start_accelerometer" => ("accelerometer_failed", unsupported()),
        "web_app_start_device_orientation" => ("device_orientation_failed", unsupported()),
        "web_app_start_gyroscope" => ("gyroscope_failed", unsupported()),
        "web_app_check_location" => ("location_checked", json!({ "available": false })),
        "web_app_request_location" => ("location_requested", json!({ "available": false })),
        "web_app_biometry_get_info" => ("biometry_info_received", json!({ "available": false })),
        "web_app_check_home_screen" => ("home_screen_checked", json!({ "status": "unsupported" })),
        "web_app_add_to_home_screen" => ("home_screen_failed", unsupported()),
        "web_app_set_emoji_status" => ("emoji_status_failed", unsupported()),
        "web_app_request_emoji_status_access" => ("emoji_status_access_requested", json!({ "status": "cancelled" })),
        "web_app_send_prepared_message" => ("prepared_message_failed", unsupported()),
        "web_app_open_scan_qr_popup" => ("scan_qr_popup_closed", Value::Null),
        // An answer without `data`: the page may not read the clipboard.
        "web_app_read_text_from_clipboard" => ("clipboard_text_received", json!({ "req_id": data["req_id"] })),
        _ if name.starts_with("web_app_device_storage_") => ("device_storage_failed", request()),
        _ if name.starts_with("web_app_secure_storage_") => ("secure_storage_failed", request()),
        _ => return None,
    })
}

/// Links that leave the page for Telegram, also when the page itself is
/// told to go there.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn leaves_page(url: &str) -> bool {
    match url::Url::parse(url) {
        Ok(url) => match url.scheme() {
            "http" | "https" => {
                matches!(url.host_str(), Some("t.me" | "telegram.me" | "telegram.dog"))
            }
            "about" | "blob" | "data" | "javascript" => false,
            _ => true,
        },
        Err(_) => false,
    }
}

/// Runs in the page before its own scripts: the way out for its events, and
/// answers to what the page alone can tell (its size and colors).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn bridge(colors: &Colors) -> String {
    format!(
        r#"(function () {{
  var theme = {};
  var full = false;
  function receive(name, data) {{
    var view = window.Telegram && window.Telegram.WebView;
    if (view && view.receiveEvent) view.receiveEvent(name, data);
    else if (window.TelegramGameProxy && window.TelegramGameProxy.receiveEvent) window.TelegramGameProxy.receiveEvent(name, data);
    else if (window.TelegramGameProxy_receiveEvent) window.TelegramGameProxy_receiveEvent(name, data);
  }}
  function viewport() {{
    receive('viewport_changed', {{ width: window.innerWidth, height: window.innerHeight, is_state_stable: true, is_expanded: true }});
  }}
  var none = {{ top: 0, bottom: 0, left: 0, right: 0 }};
  var own = {{
    web_app_request_viewport: viewport,
    web_app_expand: viewport,
    web_app_request_theme: function () {{ receive('theme_changed', {{ theme_params: theme }}); }},
    web_app_request_safe_area: function () {{ receive('safe_area_changed', none); }},
    web_app_request_content_safe_area: function () {{ receive('content_safe_area_changed', none); }}
  }};
  window.addEventListener('resize', viewport);
  Object.defineProperty(window, '__vimgram', {{ value: receive }});
  window.TelegramWebviewProxy = {{
    postEvent: function (name, data) {{
      if (Object.prototype.hasOwnProperty.call(own, name)) setTimeout(own[name], 0);
      else window.webkit.messageHandlers.vimgram.postMessage(JSON.stringify([String(name), data === undefined ? null : data]));
    }}
  }};
}})();"#,
        colors.params()
    )
}

#[cfg(target_os = "linux")]
mod gtk;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_events_carry_json_in_a_string() {
        let (name, data) = page_event(r#"["web_app_open_invoice","{\"slug\":\"abc\"}"]"#).unwrap();
        assert_eq!((name.as_str(), &data["slug"]), ("web_app_open_invoice", &json!("abc")));
        assert_eq!(page_event(r#"["web_app_ready",null]"#), Some(("web_app_ready".into(), Value::Null)));
        assert_eq!(page_event(r#"["web_app_ready",""]"#), Some(("web_app_ready".into(), Value::Null)));
        assert_eq!(page_event("nonsense"), None);
    }

    #[test]
    fn what_is_missing_is_refused_at_once() {
        let asked = json!({ "req_id": "7", "key": "k" });
        assert_eq!(
            refusal("web_app_device_storage_get_key", &asked),
            Some(("device_storage_failed", json!({ "req_id": "7", "error": "UNSUPPORTED" })))
        );
        assert_eq!(refusal("web_app_open_invoice", &asked), None);
    }

    #[test]
    fn telegram_links_leave_the_page() {
        for url in ["https://t.me/durov", "tg://resolve?domain=a", "mailto:a@example.com"] {
            assert!(leaves_page(url), "{url}");
        }
        for url in ["https://example.com/t.me", "about:blank", "blob:https://example.com/1", "https://nott.me/x"] {
            assert!(!leaves_page(url), "{url}");
        }
    }

    #[test]
    fn commands_and_events_survive_the_pipe() {
        let mut line = Vec::new();
        let event = Event::Page { name: "web_app_data_send".into(), data: json!({ "data": "a\nb" }) };
        write_line(&mut line, &event).unwrap();
        assert_eq!(line.iter().filter(|&&b| b == b'\n').count(), 1);
        assert_eq!(serde_json::from_slice::<Event>(&line).unwrap(), event);
    }
}
