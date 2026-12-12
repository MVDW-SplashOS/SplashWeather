//! Requests through curl, which every SplashOS has: no TLS stack of our own.

use gtk::{gio, glib};
use std::ffi::OsStr;
use std::rc::Rc;

pub type Reply = Box<dyn FnOnce(Result<Vec<u8>, String>)>;
/// Gets a URL and calls back on the main loop. The tests bring their own.
pub type Fetch = Rc<dyn Fn(&str, Reply)>;

pub fn curl() -> Fetch {
    Rc::new(|url, reply| {
        let argv = ["curl", "--silent", "--show-error", "--fail", "--proto", "=https", "--max-time", "20", "--max-filesize", "2000000", "--user-agent", "splash-weather", "--", url];
        let flags = gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_PIPE;
        match gio::Subprocess::newv(&argv.map(OsStr::new), flags) {
            Err(e) => {
                let e = e.to_string();
                glib::idle_add_local_once(move || reply(Err(e)));
            }
            Ok(p) => {
                let done = p.clone();
                p.communicate_async(None, gio::Cancellable::NONE, move |r| {
                    reply(match r {
                        Ok((Some(out), _)) if done.is_successful() => Ok(out.to_vec()),
                        Ok((_, err)) => Err(explain(done.has_exited().then(|| done.exit_status()), &err.map(|e| e.to_vec()).unwrap_or_default())),
                        Err(e) => Err(e.to_string()),
                    })
                });
            }
        }
    })
}

/// curl's exit codes in words.
fn explain(code: Option<i32>, stderr: &[u8]) -> String {
    match code {
        Some(5..=7) => "There is no internet connection.".into(),
        Some(28) => "The weather service did not answer in time.".into(),
        Some(22) => "The weather service has a problem. Try again later.".into(),
        _ => String::from_utf8_lossy(stderr).trim().trim_start_matches("curl: ").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors() {
        assert_eq!(explain(Some(6), b""), "There is no internet connection.");
        assert_eq!(explain(Some(60), b"curl: (60) bad certificate\n"), "(60) bad certificate");
    }

    /// cargo test --lib -- --ignored: asks the real service.
    #[test]
    #[ignore]
    fn online() {
        use crate::model;
        let ask = |url: String| {
            let main = glib::MainLoop::new(None, false);
            let got = Rc::new(std::cell::RefCell::new(None));
            let (m, g) = (main.clone(), got.clone());
            curl()(&url, Box::new(move |r| {
                g.replace(Some(r));
                m.quit();
            }));
            main.run();
            let r = got.take().unwrap();
            r
        };
        let place = model::parse_places(&ask(model::search_url("Reykjavík")).unwrap()).unwrap().remove(0);
        assert_eq!(place.region, "Capital Region, Iceland");
        let f = model::Forecast::parse(&ask(model::forecast_url(&place)).unwrap()).unwrap();
        let now = glib::real_time() / 1_000_000;
        assert!(f.hours(now).len() == 24 && f.days(now).len() == 8);
        assert_eq!(ask("https://nowhere.invalid/".into()).unwrap_err(), "There is no internet connection.");
    }
}
