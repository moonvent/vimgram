//! The window of a Mini App: GTK 4 and WebKitGTK 6, loaded at run time.
//! Everything here runs on the main thread of the helper process, but for
//! the reader of its stdin, which only hands commands over (`g_idle_add`).

use std::cell::{Cell, RefCell};
use std::ffi::{CStr, CString, c_char, c_double, c_int, c_long, c_uint, c_ulong, c_void};
use std::io::BufRead;

use serde_json::{Value, json};

use super::{Command, Event, Start, bridge, emit, leaves_page, page_event, refusal};

type Ptr = *mut c_void;
type Str = *const c_char;

const NULL: Ptr = std::ptr::null_mut();
const WIDTH: c_int = 420;
const HEIGHT: c_int = 680;
/// A question can't be answered sooner: a click meant for the page must not
/// land on "Pay" that came up under it.
const ASK_DELAY_MS: c_uint = 700;

const VERTICAL: c_int = 1;
const HORIZONTAL: c_int = 0;
const CAPTURE: c_int = 1; // GTK_PHASE_CAPTURE
const END: c_int = 2; // GTK_ALIGN_END
const SHIFT: c_uint = 1; // GDK_SHIFT_MASK
const CONTROL: c_uint = 1 << 2; // GDK_CONTROL_MASK
const KEY_RETURN: c_uint = 0xff0d;
const KEY_KP_ENTER: c_uint = 0xff8d;
const KEY_ESCAPE: c_uint = 0xff1b;
const KEY_F5: c_uint = 0xffc2;
const KEY_F11: c_uint = 0xffc8;

macro_rules! api {
    ($($name:ident($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        #[allow(non_snake_case)]
        struct Api {
            $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
            g_object_new: unsafe extern "C" fn(usize, Str, ...) -> Ptr,
        }

        impl Api {
            /// # Safety
            /// The names and signatures above are those of GTK 4 and WebKitGTK 6.
            unsafe fn load(library: &libloading::Library) -> Result<Self, String> {
                unsafe {
                    Ok(Api {
                        $($name: *library
                            .get(concat!(stringify!($name), "\0").as_bytes())
                            .map_err(|e| e.to_string())?,)*
                        g_object_new: *library.get(b"g_object_new\0").map_err(|e| e.to_string())?,
                    })
                }
            }
        }
    };
}

api! {
    g_free(Ptr);
    g_idle_add(unsafe extern "C" fn(Ptr) -> c_int, Ptr) -> c_uint;
    g_main_loop_new(Ptr, c_int) -> Ptr;
    g_main_loop_run(Ptr);
    g_main_loop_quit(Ptr);
    g_set_application_name(Str);
    g_set_prgname(Str);
    g_signal_connect_data(Ptr, Str, *const c_void, Ptr, *const c_void, c_int) -> c_ulong;
    g_timeout_add(c_uint, unsafe extern "C" fn(Ptr) -> c_int, Ptr) -> c_uint;
    gdk_display_get_default() -> Ptr;
    gtk_box_append(Ptr, Ptr);
    gtk_box_new(c_int, c_int) -> Ptr;
    gtk_button_new() -> Ptr;
    gtk_button_set_child(Ptr, Ptr);
    gtk_css_provider_load_from_data(Ptr, Str, c_long);
    gtk_css_provider_new() -> Ptr;
    gtk_event_controller_key_new() -> Ptr;
    gtk_event_controller_set_propagation_phase(Ptr, c_int);
    gtk_header_bar_new() -> Ptr;
    gtk_header_bar_pack_end(Ptr, Ptr);
    gtk_header_bar_pack_start(Ptr, Ptr);
    gtk_image_new_from_icon_name(Str) -> Ptr;
    gtk_init_check() -> c_int;
    gtk_label_new(Str) -> Ptr;
    gtk_label_set_ellipsize(Ptr, c_int);
    gtk_label_set_text(Ptr, Str);
    gtk_label_set_wrap(Ptr, c_int);
    gtk_label_set_wrap_mode(Ptr, c_int);
    gtk_box_remove(Ptr, Ptr);
    gtk_style_context_add_provider_for_display(Ptr, Ptr, c_uint);
    gtk_widget_add_controller(Ptr, Ptr);
    gtk_widget_add_css_class(Ptr, Str);
    gtk_widget_get_first_child(Ptr) -> Ptr;
    gtk_widget_grab_focus(Ptr) -> c_int;
    gtk_widget_is_sensitive(Ptr) -> c_int;
    gtk_widget_is_visible(Ptr) -> c_int;
    gtk_widget_set_hexpand(Ptr, c_int);
    gtk_widget_set_sensitive(Ptr, c_int);
    gtk_widget_set_size_request(Ptr, c_int, c_int);
    gtk_widget_set_valign(Ptr, c_int);
    gtk_widget_set_vexpand(Ptr, c_int);
    gtk_widget_set_visible(Ptr, c_int);
    gtk_window_fullscreen(Ptr);
    gtk_window_new() -> Ptr;
    gtk_window_present(Ptr);
    gtk_window_set_child(Ptr, Ptr);
    gtk_window_set_default_size(Ptr, c_int, c_int);
    gtk_window_set_resizable(Ptr, c_int);
    gtk_window_set_title(Ptr, Str);
    gtk_window_set_titlebar(Ptr, Ptr);
    gtk_window_unfullscreen(Ptr);
    jsc_value_to_string(Ptr) -> *mut c_char;
    webkit_navigation_action_get_request(Ptr) -> Ptr;
    webkit_navigation_action_is_user_gesture(Ptr) -> c_int;
    webkit_navigation_policy_decision_get_navigation_action(Ptr) -> Ptr;
    webkit_network_session_new(Str, Str) -> Ptr;
    webkit_policy_decision_ignore(Ptr);
    webkit_uri_request_get_uri(Ptr) -> Str;
    webkit_user_content_manager_add_script(Ptr, Ptr);
    webkit_user_content_manager_register_script_message_handler(Ptr, Str, Str) -> c_int;
    webkit_user_script_new(Str, c_int, c_int, *const Str, *const Str) -> Ptr;
    webkit_web_view_evaluate_javascript(Ptr, Str, isize, Str, Str, Ptr, *const c_void, Ptr);
    webkit_web_view_get_type() -> usize;
    webkit_web_view_get_user_content_manager(Ptr) -> Ptr;
    webkit_web_view_get_zoom_level(Ptr) -> c_double;
    webkit_web_view_load_uri(Ptr, Str);
    webkit_web_view_reload(Ptr);
    webkit_web_view_set_zoom_level(Ptr, c_double);
}

/// What the panel over the bottom of the page asks.
enum Question {
    /// Vimgram's own (`Command::Ask`).
    Host(u64),
    /// `showPopup` of the page: the ids of its buttons.
    Popup(Vec<String>),
    /// Leave, though the page asked for a confirmation.
    Close,
}

struct Ui {
    api: Api,
    start: Start,
    main_loop: Ptr,
    window: Ptr,
    view: Ptr,
    css: Ptr,
    back: Ptr,
    settings: Ptr,
    panel: Ptr,
    panel_text: Ptr,
    panel_buttons: Ptr,
    secondary: Ptr,
    secondary_label: Ptr,
    main: Ptr,
    main_label: Ptr,
    question: RefCell<Option<Question>>,
    /// Counts questions, so a timer of an earlier one enables nothing.
    asked: Cell<usize>,
    /// How many buttons the question has.
    answers: Cell<usize>,
    /// The key held down: a repeat of it answers nothing.
    held: Cell<c_uint>,
    /// Vimgram's questions waiting for the one on screen.
    waiting: RefCell<std::collections::VecDeque<(u64, String, String)>>,
    confirm_close: Cell<bool>,
    fullscreen: Cell<bool>,
    main_colors: RefCell<(String, String)>,
    secondary_colors: RefCell<(String, String)>,
    header_color: RefCell<String>,
}

thread_local! {
    static UI: Cell<Option<&'static Ui>> = const { Cell::new(None) };
}

fn ui() -> Option<&'static Ui> {
    UI.with(Cell::get)
}

fn c(text: &str) -> CString {
    // A page may put anything in its strings.
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

fn string(text: Str) -> String {
    if text.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned()
}

fn color(value: &Value) -> Option<String> {
    let text = value.as_str()?;
    let digits = text.strip_prefix('#')?;
    (matches!(digits.len(), 3 | 6) && digits.bytes().all(|b| b.is_ascii_hexdigit())).then(|| text.to_owned())
}

pub fn run(start: Start) -> Result<(), String> {
    // Never unloaded: GTK registers types that outlive it.
    let library = unsafe { libloading::Library::new("libwebkitgtk-6.0.so.4") }
        .map_err(|_| "WebKitGTK 6 is not installed".to_owned())?;
    let library: &'static libloading::Library = Box::leak(Box::new(library));
    let api = unsafe { Api::load(library) }?;
    unsafe { build(api, start) }
}

/// # Safety
/// A button with `content`, and in its bottom right corner the key for it.
unsafe fn keyed_button(api: &Api, content: Ptr, key: &CStr) -> Ptr {
    unsafe {
        let inside = (api.gtk_box_new)(HORIZONTAL, 4);
        let key = (api.gtk_label_new)(key.as_ptr());
        (api.gtk_widget_add_css_class)(key, c"key".as_ptr());
        (api.gtk_widget_set_valign)(key, END);
        (api.gtk_widget_set_hexpand)(content, 1);
        (api.gtk_box_append)(inside, content);
        (api.gtk_box_append)(inside, key);
        let button = (api.gtk_button_new)();
        (api.gtk_button_set_child)(button, inside);
        // The content's wish for room is not the button's own.
        (api.gtk_widget_set_hexpand)(button, 0);
        button
    }
}

unsafe fn button_label(api: &Api, text: &str) -> Ptr {
    unsafe {
        let label = (api.gtk_label_new)(c(text).as_ptr());
        (api.gtk_label_set_ellipsize)(label, 3); // PANGO_ELLIPSIZE_END
        label
    }
}

/// Called once, on the main thread.
unsafe fn build(api: Api, start: Start) -> Result<(), String> {
    unsafe {
        // The Wayland app id, for window rules.
        (api.g_set_prgname)(c"vimgram-app".as_ptr());
        (api.g_set_application_name)(c"Vimgram".as_ptr());
        if (api.gtk_init_check)() == 0 {
            return Err("No display".into());
        }
        let path = |path: &std::path::Path| c(&path.to_string_lossy());
        let session = (api.webkit_network_session_new)(path(&start.data).as_ptr(), path(&start.cache).as_ptr());
        let view = (api.g_object_new)(
            (api.webkit_web_view_get_type)(),
            c"network-session".as_ptr(),
            session,
            std::ptr::null::<c_char>(),
        );
        let window = (api.gtk_window_new)();
        (api.gtk_window_set_title)(window, c(&start.title).as_ptr());

        let header = (api.gtk_header_bar_new)();
        let icon = |name: &CStr, key: &CStr| keyed_button(&api, (api.gtk_image_new_from_icon_name)(name.as_ptr()), key);
        let back = icon(c"go-previous-symbolic", c"Ctrl-b");
        let reload = icon(c"view-refresh-symbolic", c"Ctrl-r");
        let settings = icon(c"emblem-system-symbolic", c"Ctrl-,");
        (api.gtk_header_bar_pack_start)(header, back);
        (api.gtk_header_bar_pack_end)(header, reload);
        (api.gtk_header_bar_pack_end)(header, settings);
        (api.gtk_window_set_titlebar)(window, header);

        let content = (api.gtk_box_new)(VERTICAL, 0);
        // On the whole, not the page: the page gives up its room to a
        // question or the buttons, and the window keeps its size.
        (api.gtk_widget_set_size_request)(content, WIDTH, HEIGHT);
        (api.gtk_widget_set_vexpand)(view, 1);
        (api.gtk_widget_set_hexpand)(view, 1);
        (api.gtk_box_append)(content, view);

        let panel = (api.gtk_box_new)(VERTICAL, 10);
        (api.gtk_widget_add_css_class)(panel, c"question".as_ptr());
        let panel_text = (api.gtk_label_new)(c"".as_ptr());
        (api.gtk_label_set_wrap)(panel_text, 1);
        (api.gtk_label_set_wrap_mode)(panel_text, 2); // PANGO_WRAP_WORD_CHAR
        let panel_buttons = (api.gtk_box_new)(HORIZONTAL, 8);
        (api.gtk_box_append)(panel, panel_text);
        (api.gtk_box_append)(panel, panel_buttons);
        (api.gtk_box_append)(content, panel);

        let buttons = (api.gtk_box_new)(HORIZONTAL, 0);
        let secondary_label = button_label(&api, "");
        let secondary = keyed_button(&api, secondary_label, c"Ctrl-Shift-Enter");
        let main_label = button_label(&api, "");
        let main = keyed_button(&api, main_label, c"Ctrl-Enter");
        for (button, class) in [(secondary, c"secondary"), (main, c"main")] {
            (api.gtk_widget_add_css_class)(button, class.as_ptr());
            (api.gtk_widget_set_hexpand)(button, 1);
            (api.gtk_box_append)(buttons, button);
        }
        (api.gtk_box_append)(content, buttons);
        for hidden in [back, settings, panel, secondary, main] {
            (api.gtk_widget_set_visible)(hidden, 0);
        }
        (api.gtk_window_set_child)(window, content);
        (api.gtk_window_set_default_size)(window, WIDTH, HEIGHT);
        // Tiling window managers float a window of a fixed size.
        (api.gtk_window_set_resizable)(window, 0);

        let css = (api.gtk_css_provider_new)();
        (api.gtk_style_context_add_provider_for_display)((api.gdk_display_get_default)(), css, 600);

        let manager = (api.webkit_web_view_get_user_content_manager)(view);
        let script = (api.webkit_user_script_new)(
            c(&bridge(&start.colors)).as_ptr(),
            1, // WEBKIT_USER_CONTENT_INJECT_TOP_FRAME
            0, // WEBKIT_USER_SCRIPT_INJECT_AT_DOCUMENT_START
            std::ptr::null(),
            std::ptr::null(),
        );
        (api.webkit_user_content_manager_add_script)(manager, script);
        let keys = (api.gtk_event_controller_key_new)();
        (api.gtk_event_controller_set_propagation_phase)(keys, CAPTURE);
        (api.gtk_widget_add_controller)(window, keys);

        let connect = |object: Ptr, signal: &CStr, callback: *const c_void| {
            (api.g_signal_connect_data)(object, signal.as_ptr(), callback, NULL, std::ptr::null(), 0);
        };
        // Connected before the handler exists, as WebKit asks.
        connect(manager, c"script-message-received::vimgram", on_message as *const c_void);
        (api.webkit_user_content_manager_register_script_message_handler)(manager, c"vimgram".as_ptr(), std::ptr::null());
        connect(view, c"decide-policy", on_policy as *const c_void);
        connect(view, c"web-process-terminated", on_crash as *const c_void);
        connect(window, c"close-request", on_close as *const c_void);
        connect(keys, c"key-pressed", on_key as *const c_void);
        connect(keys, c"key-released", on_key_released as *const c_void);
        connect(back, c"clicked", on_back as *const c_void);
        connect(reload, c"clicked", on_reload as *const c_void);
        connect(settings, c"clicked", on_settings as *const c_void);
        connect(main, c"clicked", on_main as *const c_void);
        connect(secondary, c"clicked", on_secondary as *const c_void);

        let main_loop = (api.g_main_loop_new)(NULL, 0);
        let hex = |color: u32| format!("#{:06x}", color & 0xff_ffff);
        let button = (hex(start.colors.button), hex(start.colors.button_text));
        let quiet = (hex(start.colors.secondary), hex(start.colors.button));
        let header_color = hex(start.colors.background);
        let ui: &'static Ui = Box::leak(Box::new(Ui {
            api,
            main_loop,
            window,
            view,
            css,
            back,
            settings,
            panel,
            panel_text,
            panel_buttons,
            secondary,
            secondary_label,
            main,
            main_label,
            question: RefCell::default(),
            asked: Cell::new(0),
            answers: Cell::new(0),
            held: Cell::new(0),
            waiting: RefCell::default(),
            confirm_close: Cell::new(false),
            fullscreen: Cell::new(false),
            main_colors: RefCell::new(button),
            secondary_colors: RefCell::new(quiet),
            header_color: RefCell::new(header_color),
            start,
        }));
        UI.with(|cell| cell.set(Some(ui)));
        ui.restyle();
        let idle = ui.api.g_idle_add;
        std::thread::spawn(move || read_commands(idle));
        (ui.api.webkit_web_view_load_uri)(view, c(&ui.start.url).as_ptr());
        if ui.start.fullscreen {
            ui.set_fullscreen(true);
        }
        (ui.api.gtk_window_present)(window);
        (ui.api.gtk_widget_grab_focus)(view);
        (ui.api.g_main_loop_run)(main_loop);
    }
    Ok(())
}

/// Commands from Vimgram, until it goes away: then the window closes too.
fn read_commands(idle: unsafe extern "C" fn(unsafe extern "C" fn(Ptr) -> c_int, Ptr) -> c_uint) {
    let hand_over = |command: Command| unsafe {
        idle(on_command, Box::into_raw(Box::new(command)).cast());
    };
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        if let Ok(command) = serde_json::from_str(&line) {
            hand_over(command);
        }
    }
    hand_over(Command::Close);
}

unsafe extern "C" fn on_command(data: Ptr) -> c_int {
    let command = *unsafe { Box::from_raw(data.cast::<Command>()) };
    if let Some(ui) = ui() {
        match command {
            Command::Post { name, data } => ui.post(&name, &data),
            Command::Ask { id, text, yes } => {
                if matches!(*ui.question.borrow(), Some(Question::Host(_))) {
                    ui.waiting.borrow_mut().push_back((id, text, yes));
                } else {
                    ui.dismiss();
                    ui.ask_for_host(id, &text, &yes);
                }
            }
            Command::Close => ui.quit(),
        }
    }
    0
}

impl Ui {
    fn quit(&self) {
        unsafe { (self.api.g_main_loop_quit)(self.main_loop) };
    }

    /// Give the page an event.
    fn post(&self, name: &str, data: &Value) {
        let script = c(&format!("window.__vimgram({}, {data});", Value::from(name)));
        unsafe {
            (self.api.webkit_web_view_evaluate_javascript)(
                self.view, script.as_ptr(), -1, std::ptr::null(), std::ptr::null(), NULL, std::ptr::null(), NULL,
            );
        }
    }

    fn show(&self, widget: Ptr, visible: bool) {
        unsafe { (self.api.gtk_widget_set_visible)(widget, c_int::from(visible)) };
    }

    fn restyle(&self) {
        let colors = &self.start.colors;
        let hex = |color: u32| format!("#{:06x}", color & 0xff_ffff);
        let (main, main_text) = &*self.main_colors.borrow();
        let (secondary, secondary_text) = &*self.secondary_colors.borrow();
        let css = c(&format!(
            "window {{ background: {bg}; color: {text}; }}\n\
             headerbar {{ background: {header}; color: {text}; box-shadow: none; min-height: 36px; }}\n\
             .question {{ background: {panel}; color: {text}; padding: 14px; }}\n\
             .question button, .main, .secondary {{ background-image: none; border: none; box-shadow: none; }}\n\
             .question button {{ background: {bg}; color: {link}; }}\n\
             .question .yes {{ background: {button}; color: {button_text}; }}\n\
             .question .danger {{ color: {danger}; }}\n\
             .main, .secondary {{ border-radius: 0; min-height: 46px; font-weight: bold; }}\n\
             .key {{ font-size: 10px; font-weight: normal; font-style: italic; opacity: 0.75; }}\n\
             .main {{ background: {main}; color: {main_text}; }}\n\
             .secondary {{ background: {secondary}; color: {secondary_text}; }}",
            bg = hex(colors.background),
            text = hex(colors.text),
            header = self.header_color.borrow(),
            panel = hex(colors.secondary),
            link = hex(colors.link),
            button = hex(colors.button),
            button_text = hex(colors.button_text),
            danger = hex(colors.danger),
        ));
        unsafe { (self.api.gtk_css_provider_load_from_data)(self.css, css.as_ptr(), -1) };
    }

    fn set_fullscreen(&self, on: bool) {
        self.fullscreen.set(on);
        unsafe {
            if on {
                (self.api.gtk_window_set_resizable)(self.window, 1);
                (self.api.gtk_window_fullscreen)(self.window);
            } else {
                (self.api.gtk_window_unfullscreen)(self.window);
                (self.api.gtk_window_set_resizable)(self.window, 0);
            }
        }
        self.post("fullscreen_changed", &json!({ "is_fullscreen": on }));
    }

    /// Show the panel with `text` and buttons (label, style class). `slow`:
    /// they can be pressed only after a moment.
    fn ask(&self, question: Question, text: &str, buttons: &[(&str, &CStr)], slow: bool) {
        self.question.replace(Some(question));
        self.asked.set(self.asked.get() + 1);
        self.answers.set(buttons.len());
        unsafe {
            (self.api.gtk_label_set_text)(self.panel_text, c(text).as_ptr());
            loop {
                let old = (self.api.gtk_widget_get_first_child)(self.panel_buttons);
                if old.is_null() {
                    break;
                }
                (self.api.gtk_box_remove)(self.panel_buttons, old);
            }
            for (index, (label, class)) in buttons.iter().enumerate() {
                let key = [c"Ctrl-1", c"Ctrl-2", c"Ctrl-3"].get(index).copied().unwrap_or(c"");
                let button = keyed_button(&self.api, button_label(&self.api, label), key);
                (self.api.gtk_widget_add_css_class)(button, class.as_ptr());
                (self.api.gtk_widget_set_hexpand)(button, 1);
                (self.api.g_signal_connect_data)(
                    button, c"clicked".as_ptr(), on_answer as *const c_void, index as Ptr, std::ptr::null(), 0,
                );
                (self.api.gtk_box_append)(self.panel_buttons, button);
            }
            (self.api.gtk_widget_set_sensitive)(self.panel_buttons, c_int::from(!slow));
            if slow {
                (self.api.g_timeout_add)(ASK_DELAY_MS, on_ask_ready, self.asked.get() as Ptr);
            }
        }
        self.show(self.panel, true);
    }

    fn ask_for_host(&self, id: u64, text: &str, yes: &str) {
        self.ask(Question::Host(id), text, &[("Cancel", c"no"), (yes, c"yes")], true);
    }

    /// Button `index` of the panel was pressed (`None`: dismissed).
    fn answer(&self, index: Option<usize>) {
        let Some(question) = self.question.take() else { return };
        self.show(self.panel, false);
        match question {
            Question::Host(id) => emit(&Event::Answer { id, yes: index == Some(1) }),
            Question::Popup(ids) => {
                let pressed = index.and_then(|i| ids.get(i));
                self.post("popup_closed", &pressed.map_or_else(|| json!({}), |id| json!({ "button_id": id })));
            }
            Question::Close if index == Some(1) => return self.quit(),
            Question::Close => {}
        }
        let next = self.waiting.borrow_mut().pop_front();
        if let Some((id, text, yes)) = next {
            self.ask_for_host(id, &text, &yes);
        }
    }

    /// The panel is needed for something else.
    fn dismiss(&self) {
        self.answer(None);
    }

    fn close(&self) {
        if self.confirm_close.get() && self.question.borrow().is_none() {
            let text = "Changes you made may not be saved. Close?";
            self.ask(Question::Close, text, &[("Stay", c"no"), ("Close", c"danger")], false);
        } else {
            self.quit();
        }
    }

    fn popup(&self, data: &Value) {
        // Never in place of a question of ours, or of its own earlier popup.
        if self.question.borrow().is_some() {
            return self.post("popup_closed", &json!({}));
        }
        let title = data["title"].as_str().unwrap_or_default().trim();
        let message = data["message"].as_str().unwrap_or_default().trim();
        let text = if title.is_empty() { message.to_owned() } else { format!("{title}\n\n{message}") };
        let buttons: Vec<(String, String, &CStr)> = data["buttons"].as_array().into_iter().flatten().take(3).map(|button| {
            let label = match button["type"].as_str() {
                Some("ok") => "OK",
                Some("close") => "Close",
                Some("cancel") => "Cancel",
                _ => button["text"].as_str().unwrap_or("OK"),
            };
            let class = if button["type"] == "destructive" { c"danger" } else { c"no" };
            (button["id"].as_str().unwrap_or_default().to_owned(), label.to_owned(), class)
        }).collect();
        if buttons.is_empty() {
            return self.post("popup_closed", &json!({}));
        }
        let ids = buttons.iter().map(|(id, ..)| id.clone()).collect();
        let shown: Vec<(&str, &CStr)> = buttons.iter().map(|(_, label, class)| (label.as_str(), *class)).collect();
        self.ask(Question::Popup(ids), &text, &shown, false);
    }

    /// `web_app_setup_main_button` and the secondary one.
    fn setup_button(&self, (button, label): (Ptr, Ptr), colors: &RefCell<(String, String)>, data: &Value) {
        if let Some(background) = color(&data["color"]) {
            colors.borrow_mut().0 = background;
        }
        if let Some(text) = color(&data["text_color"]) {
            colors.borrow_mut().1 = text;
        }
        self.restyle();
        let text = data["text"].as_str().unwrap_or_default().trim();
        let busy = data["is_progress_visible"] == true;
        let shown = if busy { format!("{text} …") } else { text.to_owned() };
        unsafe {
            (self.api.gtk_label_set_text)(label, c(&shown).as_ptr());
            (self.api.gtk_widget_set_sensitive)(button, c_int::from(data["is_active"] != false && !busy));
        }
        self.show(button, data["is_visible"] == true && !text.is_empty());
    }

    fn on_page(&self, name: &str, data: Value) {
        match name {
            "web_app_ready" | "iframe_ready" | "web_app_trigger_haptic_feedback" | "web_app_hide_keyboard"
            | "web_app_set_background_color" | "web_app_set_bottom_bar_color" | "web_app_toggle_orientation_lock"
            | "web_app_setup_swipe_behavior" => {}
            "web_app_close" => self.quit(),
            "iframe_will_reload" => self.reload(false),
            "web_app_setup_closing_behavior" => self.confirm_close.set(data["need_confirmation"] == true),
            "web_app_setup_back_button" => self.show(self.back, data["is_visible"] == true),
            "web_app_setup_settings_button" => self.show(self.settings, data["is_visible"] == true),
            "web_app_setup_main_button" => self.setup_button((self.main, self.main_label), &self.main_colors, &data),
            "web_app_setup_secondary_button" => self.setup_button((self.secondary, self.secondary_label), &self.secondary_colors, &data),
            "web_app_set_header_color" => {
                let colors = &self.start.colors;
                let chosen = color(&data["color"]).unwrap_or_else(|| {
                    let key = if data["color_key"] == "secondary_bg_color" { colors.secondary } else { colors.background };
                    format!("#{:06x}", key & 0xff_ffff)
                });
                self.header_color.replace(chosen);
                self.restyle();
            }
            "web_app_open_popup" => self.popup(&data),
            "web_app_request_fullscreen" if self.fullscreen.get() => {
                self.post("fullscreen_failed", &json!({ "error": "ALREADY_FULLSCREEN" }));
            }
            "web_app_request_fullscreen" => self.set_fullscreen(true),
            "web_app_exit_fullscreen" if self.fullscreen.get() => self.set_fullscreen(false),
            "web_app_open_link" => {
                if let Some(url) = data["url"].as_str() {
                    emit(&Event::Open(url.to_owned()));
                }
            }
            "web_app_open_tg_link" => {
                if let Some(path) = data["path_full"].as_str() {
                    emit(&Event::Open(format!("https://t.me/{}", path.trim_start_matches('/'))));
                }
            }
            _ => match refusal(name, &data) {
                Some((event, answer)) => self.post(event, &answer),
                None => emit(&Event::Page { name: name.to_owned(), data }),
            },
        }
    }

    /// The page starts over: what it set up is gone.
    fn reload(&self, load: bool) {
        self.confirm_close.set(false);
        for widget in [self.back, self.settings, self.main, self.secondary] {
            self.show(widget, false);
        }
        if load {
            unsafe { (self.api.webkit_web_view_reload)(self.view) };
        }
    }

    /// A click would press it.
    fn pressable(&self, button: Ptr) -> bool {
        unsafe { (self.api.gtk_widget_is_visible)(button) != 0 && (self.api.gtk_widget_is_sensitive)(button) != 0 }
    }

    /// A key that presses a button; `None` for any other.
    fn press(&self, key: c_uint, code: c_uint, shift: bool) -> Option<()> {
        let answer = (code as usize).wrapping_sub(10); // 1, 2, 3
        let (button, event) = match (key, code) {
            _ if answer < self.answers.get() && self.question.borrow().is_some() => {
                // Payments are asked about here: held down since an earlier
                // question, the key means nothing.
                if self.held.get() != code && self.pressable(self.panel_buttons) {
                    self.answer(Some(answer));
                }
                return Some(());
            }
            (KEY_RETURN | KEY_KP_ENTER, _) if shift => (self.secondary, "secondary_button_pressed"),
            (KEY_RETURN | KEY_KP_ENTER, _) => (self.main, "main_button_pressed"),
            (_, 56) => (self.back, "back_button_pressed"), // b
            (_, 59) => (self.settings, "settings_button_pressed"), // comma
            _ => return None,
        };
        // A key for a button that isn't there is the page's.
        if !self.pressable(button) {
            return None;
        }
        if self.held.get() != code {
            self.post(event, &Value::Null);
        }
        Some(())
    }

    fn zoom(&self, by: f64) {
        unsafe {
            let level = if by == 0.0 { 1.0 } else { (self.api.webkit_web_view_get_zoom_level)(self.view) + by };
            (self.api.webkit_web_view_set_zoom_level)(self.view, level.clamp(0.5, 2.5));
        }
    }
}

unsafe extern "C" fn on_message(_manager: Ptr, value: Ptr, _: Ptr) {
    let Some(ui) = ui() else { return };
    let text = unsafe {
        let text = (ui.api.jsc_value_to_string)(value);
        let owned = string(text);
        (ui.api.g_free)(text.cast());
        owned
    };
    if let Some((name, data)) = page_event(&text) {
        ui.on_page(&name, data);
    }
}

unsafe extern "C" fn on_policy(_view: Ptr, decision: Ptr, kind: c_int, _: Ptr) -> c_int {
    // 0: a navigation, 1: a new window, 2: what to do with a response.
    let Some(ui) = ui().filter(|_| kind < 2) else { return 0 };
    let (url, clicked) = unsafe {
        let action = (ui.api.webkit_navigation_policy_decision_get_navigation_action)(decision);
        let request = (ui.api.webkit_navigation_action_get_request)(action);
        let url = string((ui.api.webkit_uri_request_get_uri)(request));
        (url, (ui.api.webkit_navigation_action_is_user_gesture)(action) != 0)
    };
    if kind == 0 && !leaves_page(&url) {
        return 0;
    }
    // No window opens on its own.
    if clicked {
        emit(&Event::Open(url));
    }
    unsafe { (ui.api.webkit_policy_decision_ignore)(decision) };
    1
}

unsafe extern "C" fn on_crash(_view: Ptr, _reason: c_int, _: Ptr) {
    if let Some(ui) = ui() {
        ui.reload(false);
        if ui.question.borrow().is_none() {
            ui.ask(Question::Close, "The app crashed. Reload it with Ctrl-r.", &[("Stay", c"no"), ("Close", c"danger")], false);
        }
    }
}

unsafe extern "C" fn on_close(_window: Ptr, _: Ptr) -> c_int {
    if let Some(ui) = ui() {
        ui.close();
    }
    1
}

unsafe extern "C" fn on_answer(_button: Ptr, index: Ptr) {
    if let Some(ui) = ui() {
        ui.answer(Some(index as usize));
    }
}

unsafe extern "C" fn on_ask_ready(asked: Ptr) -> c_int {
    if let Some(ui) = ui().filter(|ui| ui.asked.get() == asked as usize) {
        unsafe { (ui.api.gtk_widget_set_sensitive)(ui.panel_buttons, 1) };
    }
    0
}

unsafe extern "C" fn on_back(_: Ptr, _: Ptr) {
    if let Some(ui) = ui() {
        ui.post("back_button_pressed", &Value::Null);
    }
}

unsafe extern "C" fn on_reload(_: Ptr, _: Ptr) {
    if let Some(ui) = ui() {
        ui.reload(true);
    }
}

unsafe extern "C" fn on_settings(_: Ptr, _: Ptr) {
    if let Some(ui) = ui() {
        ui.post("settings_button_pressed", &Value::Null);
    }
}

unsafe extern "C" fn on_main(_: Ptr, _: Ptr) {
    if let Some(ui) = ui() {
        ui.post("main_button_pressed", &Value::Null);
    }
}

unsafe extern "C" fn on_secondary(_: Ptr, _: Ptr) {
    if let Some(ui) = ui() {
        ui.post("secondary_button_pressed", &Value::Null);
    }
}

unsafe extern "C" fn on_key(_: Ptr, key: c_uint, code: c_uint, state: c_uint, _: Ptr) -> c_int {
    let Some(ui) = ui() else { return 0 };
    // By position on the keyboard, so they work in any layout (evdev codes
    // plus 8): r, w and q.
    let control = state & CONTROL != 0;
    match (control, key, code) {
        (_, KEY_F5, _) | (true, _, 27) => ui.reload(true),
        (true, _, 24 | 25) => ui.close(),
        (_, KEY_F11, _) => ui.set_fullscreen(!ui.fullscreen.get()),
        (true, 0x2b | 0x3d, _) => ui.zoom(0.1),
        (true, 0x2d, _) => ui.zoom(-0.1),
        (true, 0x30, _) => ui.zoom(0.0),
        (true, ..) => {
            let pressed = ui.press(key, code, state & SHIFT != 0).is_some();
            ui.held.set(code);
            return c_int::from(pressed);
        }
        (false, KEY_ESCAPE, _) if ui.question.borrow().is_some() => ui.dismiss(),
        (false, KEY_ESCAPE, _) if ui.fullscreen.get() => ui.set_fullscreen(false),
        _ => return 0,
    }
    1
}

unsafe extern "C" fn on_key_released(_: Ptr, _key: c_uint, code: c_uint, _state: c_uint, _: Ptr) {
    if let Some(ui) = ui().filter(|ui| ui.held.get() == code) {
        ui.held.set(0);
    }
}
