//! The window under Xvfb, with a weather service of its own.

use adw::prelude::*;
use gtk::{gio, glib};
use splash_weather::gui::{self, Window};
use splash_weather::model::{Place, Store};
use splash_weather::net::{Fetch, Reply};
use splash_weather::ui;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn settle(ms: u64) {
    let ctx = glib::MainContext::default();
    let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
    while std::time::Instant::now() < end {
        while ctx.iteration(false) {}
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// `SPLASH_SHOTS=<dir>`: keep pictures of the windows.
fn shot(w: &impl IsA<gtk::Widget>, name: &str) {
    if let Some(dir) = std::env::var_os("SPLASH_SHOTS") {
        let path = std::path::Path::new(&dir).join(format!("{name}.png"));
        w.queue_draw();
        assert!((0..40).any(|_| {
            settle(50);
            ui::screenshot(w, &path)
        }));
    }
}

/// Warnings and criticals from GTK fail the test.
fn strict() {
    glib::log_set_writer_func(|level, fields| {
        if matches!(level, glib::LogLevel::Critical | glib::LogLevel::Warning) {
            let msg = fields.iter().find(|f| f.key() == "MESSAGE").and_then(|f| f.value_str()).unwrap_or("").to_string();
            // the test display has no portals and no notification daemon
            if !["portal", "Vulkan", "EGL", "a11y", "accessib", "dconf", "org.freedesktop.Notifications"].iter().any(|s| msg.contains(s)) {
                eprintln!("GTK complained: {msg}");
                std::process::abort();
            }
        }
        glib::LogWriterOutput::Handled
    });
}

/// The sample forecast, moved to the present.
fn sample() -> Vec<u8> {
    let text = include_str!("forecast.json");
    let shift = (glib::real_time() / 1_000_000 - 1797075000) / 3600 * 3600;
    let mut out = String::new();
    let mut digits = String::new();
    for c in text.chars().chain(['\0']) {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        if digits.len() == 10 && digits.starts_with("17") {
            digits = (digits.parse::<i64>().unwrap() + shift).to_string();
        }
        out += &digits;
        digits.clear();
        out.push(c);
    }
    out.trim_end_matches('\0').into()
}

fn main() {
    strict();
    adw::init().expect("a display");
    let home = std::env::temp_dir().join(format!("splash-weather-{}", std::process::id()));
    let app = adw::Application::builder().application_id("com.splashos.Weather.Test").flags(gio::ApplicationFlags::NON_UNIQUE).build();
    app.connect_startup(gui::startup);
    app.register(gio::Cancellable::NONE).unwrap();

    let offline = Rc::new(Cell::new(true));
    let urls: Rc<RefCell<Vec<String>>> = Rc::default();
    let fetch: Fetch = {
        let (offline, urls) = (offline.clone(), urls.clone());
        Rc::new(move |url: &str, reply: Reply| {
            urls.borrow_mut().push(url.into());
            let answer = if offline.get() {
                Err("There is no internet connection.".to_string())
            } else if url.contains("geocoding") {
                Ok(r#"{"results":[{"name":"Paris","latitude":48.85,"longitude":2.35,"country":"France","admin1":"Île-de-France"},{"name":"Paris","latitude":33.66,"longitude":-95.55,"country":"United States","admin1":"Texas"}]}"#.into())
            } else {
                Ok(sample())
            };
            glib::timeout_add_local_once(std::time::Duration::from_millis(30), move || reply(answer));
        })
    };
    let file = home.join("places.json");
    let w = Window::new(&app, file.clone(), home.join("cache"), fetch.clone());
    w.window.present();
    settle(300);
    let page = |w: &Rc<Window>| w.pages.visible_child_name().unwrap().to_string();
    assert_eq!(page(&w), "empty");
    shot(&w.window, "empty");

    // no connection, then one
    w.add(Place { name: "Amsterdam".into(), region: "The Netherlands".into(), lat: 52.374, lon: 4.8897 });
    assert_eq!(page(&w), "loading");
    settle(150);
    assert_eq!(page(&w), "error");
    offline.set(false);
    act(&w.window, "win.refresh", None);
    settle(400);
    assert_eq!(page(&w), "forecast");
    shot(&w.window, "forecast");
    let adj = w.forecast.vadjustment();
    adj.set_value(adj.upper());
    settle(200);
    shot(&w.window, "forecast-end");

    // fresh figures are not asked for again
    let n = urls.borrow().len();
    w.refresh(false);
    w.refresh(false);
    assert_eq!(urls.borrow().len(), n);

    // search, and choose
    w.add_dialog();
    settle(300);
    let dialog = w.window.visible_dialog().unwrap();
    let entry = find::<gtk::SearchEntry>(dialog.upcast_ref()).unwrap();
    entry.set_text("paris");
    settle(700);
    shot(&w.window, "search");
    entry.emit_activate();
    settle(500);
    assert!(w.window.visible_dialog().is_none());
    assert_eq!(w.content.title(), "Paris");
    let s = Store::load(&file);
    assert_eq!((s.places.len(), s.selected, s.places[1].region.as_str()), (2, 1, "Île-de-France, France"));

    // units, small window, remove
    act(&w.window, "win.units", Some("fahrenheit"));
    assert!(Store::load(&file).fahrenheit);
    w.window.set_default_size(360, 640);
    settle(400);
    shot(&w.window, "narrow");
    act(&w.window, "win.remove", None);
    assert_eq!(w.content.title(), "Amsterdam");
    w.window.destroy();
    settle(50);

    // offline later: the kept forecast is there at once
    offline.set(true);
    let w = Window::new(&app, file, home.join("cache"), fetch);
    w.window.present();
    assert_eq!(page(&w), "forecast");
    settle(100);
    w.window.destroy();
    settle(50);
    assert!(app.windows().is_empty());
    let _ = std::fs::remove_dir_all(home);
    println!("gui: all passed");
}

fn find<T: IsA<gtk::Widget>>(w: &gtk::Widget) -> Option<T> {
    if let Some(t) = w.downcast_ref::<T>() {
        return Some(t.clone());
    }
    let mut c = w.first_child();
    while let Some(x) = c {
        if let Some(t) = find(&x) {
            return Some(t);
        }
        c = x.next_sibling();
    }
    None
}

/// Run a window action: `win.name`.
fn act(w: &adw::ApplicationWindow, name: &str, arg: Option<&str>) {
    gtk::prelude::WidgetExt::activate_action(w, name, arg.map(|a| a.to_variant()).as_ref()).unwrap_or_else(|_| panic!("no action {name}"));
}
