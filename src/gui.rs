//! The window: places at the side, the forecast of one of them beside it.

use crate::model::{self, Day, Forecast, Hour, Place, Store};
use crate::net::{self, Fetch};
use crate::{ui, APP_ID};
use adw::prelude::*;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};

/// The service renews its figures every quarter of an hour.
const FRESH_SECONDS: i64 = 15 * 60;

pub fn startup(app: &adw::Application) {
    ui::style(include_str!("style.css"));
    ui::about!(app, APP_ID, "Weather");
    let a = app.clone();
    ui::action(app, app, "app", "quit", &["<Control>q"], move || a.quit());
    app.set_accels_for_action("window.close", &["<Control>w"]);
}

pub fn activate(app: &adw::Application) {
    match app.active_window() {
        Some(w) => w.present(),
        None => Window::new(app, model::data_file(), glib::user_cache_dir().join("splash-weather"), net::curl()).window.present(),
    }
}

pub struct Window {
    pub window: adw::ApplicationWindow,
    pub places: gtk::ListBox,
    pub content: adw::NavigationPage,
    /// empty, loading, error, forecast
    pub pages: gtk::Stack,
    pub forecast: gtk::ScrolledWindow,
    split: adw::NavigationSplitView,
    error: adw::StatusPage,
    spinner: gtk::Spinner,
    toasts: adw::ToastOverlay,
    store: RefCell<Store>,
    file: PathBuf,
    cache: PathBuf,
    fetch: Fetch,
    /// by cache file: the answer and when it came
    known: RefCell<HashMap<PathBuf, (Rc<Forecast>, i64)>>,
    /// being asked for
    asked: RefCell<Vec<PathBuf>>,
    /// whose forecast is on display
    shown: RefCell<Option<Place>>,
    h24: bool,
    open: Cell<bool>,
}

fn now() -> i64 {
    glib::real_time() / 1_000_000
}

/// The desktop's clock format; 24 hours without its schema.
fn h24() -> bool {
    const ID: &str = "org.gnome.desktop.interface";
    gio::SettingsSchemaSource::default().and_then(|s| s.lookup(ID, true)).filter(|s| s.has_key("clock-format")).is_none_or(|_| gio::Settings::new(ID).string("clock-format") == "24h")
}

fn label(text: &str, classes: &[&str]) -> gtk::Label {
    gtk::Label::builder().label(text).css_classes(classes.to_vec()).build()
}

impl Window {
    pub fn new(app: &adw::Application, file: PathBuf, cache: PathBuf, fetch: Fetch) -> Rc<Window> {
        let store = Store::load(&file);
        let places = gtk::ListBox::new();
        places.add_css_class("navigation-sidebar");
        let add = ui::icon_button("list-add-symbolic", "Add Place");
        add.set_action_name(Some("win.add"));
        let side_header = adw::HeaderBar::new();
        side_header.pack_start(&add);
        let side = adw::ToolbarView::new();
        side.add_top_bar(&side_header);
        side.set_content(Some(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&places).build()));
        let sidebar = adw::NavigationPage::builder().title("Weather").child(&side).build();

        let units = gio::Menu::new();
        units.append(Some("_Celsius"), Some("win.units::celsius"));
        units.append(Some("_Fahrenheit"), Some("win.units::fahrenheit"));
        let place = gio::Menu::new();
        place.append(Some("_Refresh"), Some("win.refresh"));
        place.append(Some("Re_move This Place"), Some("win.remove"));
        let last = gio::Menu::new();
        last.append(Some("_About Weather"), Some("app.about"));
        let menu = gio::Menu::new();
        for m in [&units, &place, &last] {
            menu.append_section(None, m);
        }
        let header = adw::HeaderBar::new();
        header.pack_end(&gtk::MenuButton::builder().icon_name("open-menu-symbolic").menu_model(&menu).tooltip_text("Main Menu").primary(true).build());
        let spinner = gtk::Spinner::new();
        header.pack_end(&spinner);

        let pill = |label: &str, action: &str| {
            let b = gtk::Button::builder().label(label).action_name(action).halign(gtk::Align::Center).build();
            b.add_css_class("pill");
            b.add_css_class("suggested-action");
            b
        };
        let empty = adw::StatusPage::builder().icon_name("weather-few-clouds-symbolic").title("Where Are You?").description("Add a place to see its weather.").child(&pill("Add Place", "win.add")).build();
        let error = adw::StatusPage::builder().icon_name("network-offline-symbolic").title("No Forecast").child(&pill("Try Again", "win.refresh")).build();
        let loading = gtk::Spinner::builder().spinning(true).width_request(48).height_request(48).halign(gtk::Align::Center).valign(gtk::Align::Center).build();
        let forecast = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).build();
        let pages = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).build();
        pages.add_named(&empty, Some("empty"));
        pages.add_named(&loading, Some("loading"));
        pages.add_named(&error, Some("error"));
        pages.add_named(&forecast, Some("forecast"));
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&pages));
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.set_content(Some(&toasts));
        let content = adw::NavigationPage::builder().title("Weather").child(&view).build();

        let split = adw::NavigationSplitView::builder().sidebar(&sidebar).content(&content).min_sidebar_width(220.0).max_sidebar_width(260.0).build();
        let window = adw::ApplicationWindow::builder().application(app).title("Weather").default_width(860).default_height(680).width_request(340).height_request(360).content(&split).build();
        let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MaxWidth, 600.0, adw::LengthUnit::Sp));
        narrow.add_setter(&split, "collapsed", Some(&true.to_value()));
        window.add_breakpoint(narrow);
        split.set_show_content(true);

        let w = Rc::new(Window {
            window, places, content, pages, forecast, split, error, spinner, toasts,
            store: RefCell::new(store), file, cache, fetch,
            known: RefCell::default(), asked: RefCell::default(), shown: RefCell::default(), h24: h24(), open: Cell::new(true),
        });
        w.actions(app);

        let weak = Rc::downgrade(&w);
        w.places.connect_row_activated(move |_, row| {
            if let Some(w) = weak.upgrade() {
                w.select(row.index() as usize);
                w.split.set_show_content(true);
            }
        });
        // the figures and the hours move on while the window is open
        let weak = Rc::downgrade(&w);
        glib::timeout_add_seconds_local(60, move || match weak.upgrade().filter(|w| w.open.get()) {
            Some(w) => {
                if w.window.is_active() || w.window.is_visible() {
                    w.refresh(false);
                }
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        let keep = RefCell::new(Some(w.clone()));
        w.window.connect_destroy(move |_| {
            if let Some(w) = keep.take() {
                w.open.set(false);
            }
        });
        w.fill_places();
        w.show();
        w.refresh(false);
        w
    }

    fn actions(self: &Rc<Self>, app: &adw::Application) {
        let on = |name: &str, keys: &[&str], f: fn(&Rc<Window>)| {
            let weak: Weak<Window> = Rc::downgrade(self);
            ui::action(app, &self.window, "win", name, keys, move || {
                if let Some(w) = weak.upgrade() {
                    f(&w);
                }
            });
        };
        on("add", &["<Control>n", "<Control>f"], |w| w.add_dialog());
        on("refresh", &["<Control>r", "F5"], |w| w.refresh(true));
        on("remove", &[], |w| w.remove());
        let state = if self.store.borrow().fahrenheit { "fahrenheit" } else { "celsius" };
        let units = gio::SimpleAction::new_stateful("units", Some(glib::VariantTy::STRING), &state.to_variant());
        let weak = Rc::downgrade(self);
        units.connect_activate(move |a, v| {
            if let (Some(w), Some(v)) = (weak.upgrade(), v) {
                a.set_state(v);
                w.edit(|s| s.fahrenheit = v.str() == Some("fahrenheit"));
                w.fill_places();
                w.show();
            }
        });
        self.window.add_action(&units);
    }

    fn edit(&self, f: impl FnOnce(&mut Store)) {
        f(&mut self.store.borrow_mut());
        if let Err(e) = self.store.borrow().save(&self.file) {
            glib::g_warning!("splash-weather", "cannot save {}: {e}", self.file.display());
        }
    }

    fn current(&self) -> Option<Place> {
        let s = self.store.borrow();
        s.places.get(s.selected).or(s.places.first()).cloned()
    }

    pub fn select(self: &Rc<Self>, index: usize) {
        self.edit(|s| s.selected = index);
        self.show();
        self.refresh(false);
    }

    pub fn add(self: &Rc<Self>, p: Place) {
        let index = self.store.borrow().places.iter().position(|x| x.name == p.name && x.region == p.region);
        self.edit(|s| {
            s.selected = index.unwrap_or(s.places.len());
            if index.is_none() {
                s.places.push(p);
            }
        });
        self.fill_places();
        self.show();
        self.refresh(false);
    }

    fn remove(self: &Rc<Self>) {
        let Some(p) = self.current() else { return };
        let index = self.store.borrow().selected;
        self.edit(|s| {
            s.places.retain(|x| *x != p);
            s.selected = s.selected.min(s.places.len().saturating_sub(1));
        });
        self.fill_places();
        self.show();
        let toast = adw::Toast::builder().title(glib::markup_escape_text(&format!("{} removed", p.name))).button_label("Undo").build();
        let weak = Rc::downgrade(self);
        toast.connect_button_clicked(move |_| {
            if let Some(w) = weak.upgrade() {
                w.edit(|s| {
                    s.places.insert(index.min(s.places.len()), p.clone());
                    s.selected = index;
                });
                w.fill_places();
                w.show();
            }
        });
        self.toasts.add_toast(toast);
    }

    /// The last known forecast, from memory or disk.
    fn known(&self, p: &Place) -> Option<(Rc<Forecast>, i64)> {
        let file = model::cache_file(&self.cache, p);
        if let Some(k) = self.known.borrow().get(&file) {
            return Some(k.clone());
        }
        let age = std::fs::metadata(&file).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
        let f = Forecast::parse(&std::fs::read(&file).ok()?).ok()?;
        // days old: worse than nothing
        if f.hours(now()).is_empty() {
            return None;
        }
        let k = (Rc::new(f), age);
        self.known.borrow_mut().insert(file, k.clone());
        Some(k)
    }

    /// Ask for every place whose figures are old; all of them when `force`.
    pub fn refresh(self: &Rc<Self>, force: bool) {
        let places = self.store.borrow().places.clone();
        for p in places {
            let file = model::cache_file(&self.cache, &p);
            let fresh = !force && self.known(&p).is_some_and(|(_, at)| (0..FRESH_SECONDS).contains(&(now() - at)));
            if fresh || self.asked.borrow().contains(&file) {
                continue;
            }
            self.asked.borrow_mut().push(file.clone());
            let url = model::forecast_url(&p);
            self.spinner.start();
            let weak = Rc::downgrade(self);
            let reply = Box::new(move |r: Result<Vec<u8>, String>| {
                let Some(w) = weak.upgrade() else { return };
                w.asked.borrow_mut().retain(|f| *f != file);
                if w.asked.borrow().is_empty() {
                    w.spinner.stop();
                }
                let r = r.and_then(|json| Forecast::parse(&json).map(|f| (f, json)));
                let shown = w.current().as_ref() == Some(&p);
                match r {
                    Ok((f, json)) => {
                        if let Err(e) = model::write(&file, &json) {
                            glib::g_message!("splash-weather", "cannot cache: {e}");
                        }
                        w.known.borrow_mut().insert(file, (Rc::new(f), now()));
                        w.fill_places();
                        if shown {
                            w.show();
                        }
                    }
                    Err(e) if shown => {
                        if w.known(&p).is_none() {
                            w.error.set_description(Some(&glib::markup_escape_text(&e)));
                            w.pages.set_visible_child_name("error");
                        } else if force {
                            w.toasts.add_toast(adw::Toast::new(&glib::markup_escape_text(&e)));
                        }
                    }
                    Err(_) => {}
                }
            });
            (self.fetch)(&url, reply);
        }
    }

    fn fill_places(&self) {
        self.places.remove_all();
        let s = self.store.borrow();
        for p in &s.places {
            let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).valign(gtk::Align::Center).build();
            for (t, c) in [(&p.name, "heading"), (&p.region, "caption")] {
                if !t.is_empty() {
                    let l = gtk::Label::builder().label(t).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build();
                    l.add_css_class(c);
                    text.append(&l);
                }
            }
            let row = gtk::Box::builder().spacing(10).margin_top(8).margin_bottom(8).build();
            row.append(&text);
            if let Some((f, _)) = self.known(p) {
                row.append(&gtk::Image::from_icon_name(model::condition(f.current.weather_code, f.current.is_day == 1).1));
                row.append(&label(&model::degrees(f.current.temperature, s.fahrenheit), &["side-temperature", "numeric"]));
            }
            self.places.append(&row);
        }
        self.places.select_row(self.places.row_at_index(s.selected as i32).as_ref());
    }

    fn show(&self) {
        let place = self.current();
        self.window.action_set_enabled("win.remove", place.is_some());
        let Some(p) = place else {
            self.content.set_title("Weather");
            self.pages.set_visible_child_name("empty");
            return;
        };
        self.content.set_title(&p.name);
        let Some((f, _)) = self.known(&p) else {
            self.pages.set_visible_child_name("loading");
            return;
        };
        // an update leaves you where you were; another place starts on top
        let keep = if self.shown.replace(Some(p.clone())).as_ref() == Some(&p) { self.forecast.vadjustment().value() } else { 0.0 };
        self.forecast.set_child(Some(&self.build(&f)));
        self.forecast.vadjustment().set_value(keep);
        self.pages.set_visible_child_name("forecast");
    }

    fn build(&self, f: &Forecast) -> adw::Clamp {
        let fahrenheit = self.store.borrow().fahrenheit;
        let deg = |c: f64| model::degrees(c, fahrenheit);
        let (c, t) = (&f.current, now());
        let (hours, days) = (f.hours(t), f.days(t));
        let (name, icon) = model::condition(c.weather_code, c.is_day == 1);

        let top = gtk::Box::builder().spacing(18).build();
        top.add_css_class("now");
        top.add_css_class(model::sky(c.weather_code, c.is_day == 1));
        let texts = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).build();
        let mut lines = vec![label(&deg(c.temperature), &["temperature"]), label(name, &["condition"]), label(&format!("Feels like {}", deg(c.feels_like)), &["fine"])];
        if let Some(d) = days.first() {
            lines.push(label(&format!("{} / {}", deg(d.max), deg(d.min)), &["fine"]));
        }
        for l in lines {
            l.set_xalign(0.0);
            texts.append(&l);
        }
        top.append(&texts);
        top.append(&gtk::Image::builder().icon_name(icon).pixel_size(112).valign(gtk::Align::Center).build());

        let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(18).build();
        column.append(&top);
        column.append(&card("Coming Hours", &self.hours(f, &hours, fahrenheit)));
        column.append(&card("Coming Days", &day_list(f, &days, fahrenheit)));

        let details = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).homogeneous(true).min_children_per_line(2).max_children_per_line(3).column_spacing(12).row_spacing(12).build();
        let mut items = vec![
            ("Wind", format!("{:.0} km/h {}", c.wind, model::compass(c.wind_from)), format!("Gusts of {:.0} km/h", c.gusts)),
            ("Humidity", format!("{:.0}%", c.humidity), String::new()),
            ("Pressure", format!("{:.0} hPa", c.pressure), String::new()),
        ];
        if let Some(d) = days.first() {
            items.push(("Rain Today", format!("{:.1} mm", d.millimetres), format!("{:.0}% chance", d.rain)));
            items.push(("UV Index", format!("{:.0}", d.uv), model::uv(d.uv).into()));
            items.push(("Sunrise", f.clock(d.sunrise, self.h24), format!("Sunset {}", f.clock(d.sunset, self.h24))));
        }
        for (title, value, more) in items {
            let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).build();
            b.add_css_class("card");
            b.add_css_class("detail");
            for (t, classes) in [(title, &["caption", "dim-label"][..]), (&value, &["title-3", "numeric"]), (&more, &["caption"])] {
                let l = label(t, classes);
                l.set_xalign(0.0);
                b.append(&l);
            }
            details.append(&gtk::FlowBoxChild::builder().child(&b).focusable(false).build());
        }
        column.append(&details);
        let credit = label(&format!("Updated {}, time in {}. Weather data by <a href=\"https://open-meteo.com/\">Open-Meteo.com</a>", f.clock(c.time, self.h24), glib::markup_escape_text(&self.content.title())), &["caption", "dim-label"]);
        credit.set_use_markup(true);
        credit.set_wrap(true);
        column.append(&credit);
        adw::Clamp::builder().maximum_size(680).margin_top(6).margin_bottom(24).margin_start(18).margin_end(18).child(&column).build()
    }

    fn hours(&self, f: &Forecast, hours: &[Hour], fahrenheit: bool) -> gtk::ScrolledWindow {
        let row = gtk::Box::builder().spacing(18).margin_top(12).margin_bottom(16).margin_start(16).margin_end(16).build();
        for (i, h) in hours.iter().enumerate() {
            let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
            let time = if i == 0 { "Now".to_string() } else { f.clock(h.time, self.h24) };
            b.append(&label(&time, &["caption", "numeric"]));
            let (name, icon) = model::condition(h.code, h.day);
            b.append(&gtk::Image::builder().icon_name(icon).pixel_size(24).tooltip_text(name).build());
            b.append(&label(&model::degrees(h.temperature, fahrenheit), &["heading", "numeric"]));
            // blank, so that the columns stay level
            b.append(&label(&if h.rain >= 10.0 { format!("{:.0}%", h.rain) } else { " ".into() }, &["rain", "numeric"]));
            row.append(&b);
        }
        gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).child(&row).build()
    }

    /// The place search; `select` after choosing one.
    pub fn add_dialog(self: &Rc<Self>) {
        let entry = gtk::SearchEntry::builder().placeholder_text("Search for a city").hexpand(true).search_delay(350).build();
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).valign(gtk::Align::Start).visible(false).build();
        list.add_css_class("boxed-list");
        let status = adw::StatusPage::builder().icon_name("edit-find-symbolic").title("Add a Place").build();
        status.add_css_class("compact");
        let body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
        body.append(&list);
        body.append(&status);
        let header = adw::HeaderBar::builder().title_widget(&adw::Clamp::builder().maximum_size(320).child(&entry).build()).build();
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        let inner = adw::Clamp::builder().child(&body).margin_top(12).margin_bottom(12).margin_start(12).margin_end(12).build();
        view.set_content(Some(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&inner).build()));
        let dialog = adw::Dialog::builder().title("Add Place").content_width(420).content_height(460).child(&view).build();

        let found: Rc<RefCell<Vec<Place>>> = Rc::default();
        let (fetch, places, l) = (self.fetch.clone(), found.clone(), list.clone());
        entry.connect_search_changed(move |e| {
            let text = e.text().trim().to_string();
            if text.chars().count() < 2 {
                return;
            }
            let (e, places, l, status) = (e.downgrade(), places.clone(), l.clone(), status.clone());
            fetch(&model::search_url(&text.clone()), Box::new(move |r| {
                // an answer to what was typed before
                if e.upgrade().is_none_or(|e| e.text().trim() != text) {
                    return;
                }
                l.remove_all();
                let r = r.and_then(|j| model::parse_places(&j));
                match &r {
                    Ok(p) if p.is_empty() => {
                        status.set_title("Nothing Found");
                        status.set_description(None);
                    }
                    Err(e) => {
                        status.set_title("Search Failed");
                        status.set_description(Some(&glib::markup_escape_text(e)));
                    }
                    _ => {}
                }
                let r = r.unwrap_or_default();
                for p in &r {
                    let row = adw::ActionRow::builder().title(glib::markup_escape_text(&p.name)).subtitle(glib::markup_escape_text(&p.region)).activatable(true).build();
                    l.append(&row);
                }
                l.set_visible(!r.is_empty());
                status.set_visible(r.is_empty());
                places.replace(r);
            }));
        });
        let (weak, d) = (Rc::downgrade(self), dialog.clone());
        list.connect_row_activated(move |_, row| {
            let p = found.borrow().get(row.index() as usize).cloned();
            if let (Some(w), Some(p)) = (weak.upgrade(), p) {
                w.add(p);
            }
            d.close();
        });
        entry.connect_activate(move |_| {
            if let Some(row) = list.row_at_index(0) {
                row.emit_by_name::<()>("activate", &[]);
            }
        });
        dialog.present(Some(&self.window));
        entry.grab_focus();
    }
}

fn card(title: &str, child: &impl IsA<gtk::Widget>) -> gtk::Box {
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
    let l = label(title, &["heading"]);
    l.set_xalign(0.0);
    b.append(&l);
    let c = gtk::Box::new(gtk::Orientation::Vertical, 0);
    c.add_css_class("card");
    c.append(child);
    b.append(&c);
    b
}

/// A row per day, with its temperatures as a bar on the scale of the week.
fn day_list(f: &Forecast, days: &[Day], fahrenheit: bool) -> gtk::Grid {
    let low = days.iter().map(|d| d.min).fold(f64::INFINITY, f64::min);
    let high = days.iter().map(|d| d.max).fold(f64::NEG_INFINITY, f64::max);
    let grid = gtk::Grid::builder().column_spacing(12).row_spacing(10).margin_top(12).margin_bottom(12).margin_start(16).margin_end(16).build();
    for (i, d) in days.iter().enumerate() {
        let y = i as i32;
        let name = if i == 0 { "Today".into() } else { f.local(d.time + 43_200).and_then(|t| t.format("%A").ok()).unwrap_or_default() };
        let l = label(&name, &["heading"]);
        l.set_xalign(0.0);
        grid.attach(&l, 0, y, 1, 1);
        let (what, icon) = model::condition(d.code, true);
        grid.attach(&gtk::Image::builder().icon_name(icon).pixel_size(20).tooltip_text(what).build(), 1, y, 1, 1);
        let rain = label(&if d.rain >= 10.0 { format!("{:.0}%", d.rain) } else { String::new() }, &["rain", "numeric"]);
        rain.set_width_chars(4);
        grid.attach(&rain, 2, y, 1, 1);
        grid.attach(&label(&model::degrees(d.min, fahrenheit), &["range-low", "numeric"]), 3, y, 1, 1);
        let bar = gtk::DrawingArea::builder().content_height(6).hexpand(true).valign(gtk::Align::Center).build();
        let span = (high - low).max(1.0);
        let (from, to) = ((d.min - low) / span, (d.max - low) / span);
        bar.set_draw_func(move |area, cr, w, h| {
            let (w, h) = (w as f64, h as f64);
            let c = area.color();
            let pill = |a: f64, b: f64| {
                let r = h / 2.0;
                let (a, b) = (a * (w - h) + r, b * (w - h) + r);
                cr.set_line_width(h);
                cr.set_line_cap(gtk::cairo::LineCap::Round);
                cr.move_to(a, r);
                cr.line_to(b.max(a + 0.01), r);
                let _ = cr.stroke();
            };
            cr.set_source_rgba(c.red() as f64, c.green() as f64, c.blue() as f64, 0.1);
            pill(0.0, 1.0);
            let g = gtk::cairo::LinearGradient::new(0.0, 0.0, w, 0.0);
            g.add_color_stop_rgb(0.0, 0.35, 0.68, 0.96);
            g.add_color_stop_rgb(1.0, 0.98, 0.69, 0.25);
            let _ = cr.set_source(&g);
            pill(from, to);
        });
        grid.attach(&bar, 4, y, 1, 1);
        grid.attach(&label(&model::degrees(d.max, fahrenheit), &["numeric"]), 5, y, 1, 1);
    }
    grid
}
