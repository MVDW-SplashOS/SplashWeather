//! Places, the Open-Meteo answers, and what they mean.

use gtk::glib::{self, DateTime, TimeZone};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub name: String,
    /// "Utrecht, The Netherlands"
    #[serde(default)]
    pub region: String,
    pub lat: f64,
    pub lon: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    pub places: Vec<Place>,
    pub selected: usize,
    pub fahrenheit: bool,
}

pub fn data_file() -> PathBuf {
    glib::user_config_dir().join("splash-weather").join("places.json")
}

impl Store {
    pub fn load(path: &Path) -> Store {
        std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        write(path, &serde_json::to_vec_pretty(self)?)
    }
}

/// Through a temporary file: never half a file.
pub fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("new");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(tmp, path)
}

#[derive(Clone, Debug, Deserialize)]
pub struct Forecast {
    timezone: String,
    utc_offset_seconds: i32,
    pub current: Current,
    hourly: Hourly,
    daily: Daily,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Current {
    pub time: i64,
    #[serde(rename = "temperature_2m")]
    pub temperature: f64,
    #[serde(rename = "relative_humidity_2m")]
    pub humidity: f64,
    #[serde(rename = "apparent_temperature")]
    pub feels_like: f64,
    pub is_day: u8,
    pub weather_code: u8,
    #[serde(rename = "surface_pressure")]
    pub pressure: f64,
    #[serde(rename = "wind_speed_10m")]
    pub wind: f64,
    #[serde(rename = "wind_direction_10m")]
    pub wind_from: f64,
    #[serde(rename = "wind_gusts_10m")]
    pub gusts: f64,
}

// far away hours and days can be null
type Values = Vec<Option<f64>>;

#[derive(Clone, Debug, Deserialize)]
struct Hourly {
    time: Vec<i64>,
    temperature_2m: Values,
    precipitation_probability: Values,
    weather_code: Values,
    is_day: Values,
}

#[derive(Clone, Debug, Deserialize)]
struct Daily {
    time: Vec<i64>,
    weather_code: Values,
    temperature_2m_max: Values,
    temperature_2m_min: Values,
    sunrise: Vec<i64>,
    sunset: Vec<i64>,
    precipitation_sum: Values,
    precipitation_probability_max: Values,
    uv_index_max: Values,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hour {
    pub time: i64,
    pub temperature: f64,
    pub rain: f64,
    pub code: u8,
    pub day: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Day {
    pub time: i64,
    pub code: u8,
    pub min: f64,
    pub max: f64,
    pub rain: f64,
    pub millimetres: f64,
    pub uv: f64,
    pub sunrise: i64,
    pub sunset: i64,
}

impl Forecast {
    pub fn parse(json: &[u8]) -> Result<Forecast, String> {
        serde_json::from_slice(json).map_err(|e| format!("The forecast could not be read: {e}"))
    }

    /// Hours from the one `now` is in; those without data are left out.
    pub fn hours(&self, now: i64) -> Vec<Hour> {
        let h = &self.hourly;
        let at = |v: &Values, i: usize| v.get(i).copied().flatten();
        (0..h.time.len())
            .filter(|i| h.time[*i] + 3600 > now)
            .filter_map(|i| Some(Hour { time: h.time[i], temperature: at(&h.temperature_2m, i)?, rain: at(&h.precipitation_probability, i).unwrap_or(0.0), code: at(&h.weather_code, i)? as u8, day: at(&h.is_day, i) != Some(0.0) }))
            .take(24)
            .collect()
    }

    /// Days from today, there.
    pub fn days(&self, now: i64) -> Vec<Day> {
        let d = &self.daily;
        let at = |v: &Values, i: usize| v.get(i).copied().flatten();
        (0..d.time.len())
            // 25 hours in autumn
            .filter(|i| d.time.get(i + 1).map_or(d.time[*i] + 86_400, |t| *t) > now)
            .filter_map(|i| {
                Some(Day {
                    time: d.time[i],
                    code: at(&d.weather_code, i)? as u8,
                    min: at(&d.temperature_2m_min, i)?,
                    max: at(&d.temperature_2m_max, i)?,
                    rain: at(&d.precipitation_probability_max, i).unwrap_or(0.0),
                    millimetres: at(&d.precipitation_sum, i).unwrap_or(0.0),
                    uv: at(&d.uv_index_max, i).unwrap_or(0.0),
                    sunrise: *d.sunrise.get(i)?,
                    sunset: *d.sunset.get(i)?,
                })
            })
            .collect()
    }

    /// `unix` on the clocks of the place.
    pub fn local(&self, unix: i64) -> Option<DateTime> {
        let zone = TimeZone::from_identifier(Some(&self.timezone)).unwrap_or_else(|| TimeZone::from_offset(self.utc_offset_seconds));
        DateTime::from_unix_utc(unix).ok()?.to_timezone(&zone).ok()
    }

    pub fn clock(&self, unix: i64, h24: bool) -> String {
        self.local(unix).and_then(|t| t.format(if h24 { "%H:%M" } else { "%-I:%M %p" }).ok()).map(Into::into).unwrap_or_default()
    }
}

/// What a WMO weather code is called and looks like.
pub fn condition(code: u8, day: bool) -> (&'static str, &'static str) {
    let pick = |d, n| if day { d } else { n };
    match code {
        0 => (pick("Sunny", "Clear"), pick("weather-clear-symbolic", "weather-clear-night-symbolic")),
        1 => (pick("Mostly Sunny", "Mostly Clear"), pick("weather-few-clouds-symbolic", "weather-few-clouds-night-symbolic")),
        2 => ("Partly Cloudy", pick("weather-few-clouds-symbolic", "weather-few-clouds-night-symbolic")),
        3 => ("Cloudy", "weather-overcast-symbolic"),
        45 | 48 => ("Fog", "weather-fog-symbolic"),
        51 | 53 | 55 => ("Drizzle", "weather-showers-scattered-symbolic"),
        56 | 57 => ("Freezing Drizzle", "weather-showers-scattered-symbolic"),
        61 => ("Light Rain", "weather-showers-scattered-symbolic"),
        63 => ("Rain", "weather-showers-symbolic"),
        65 => ("Heavy Rain", "weather-showers-symbolic"),
        66 | 67 => ("Freezing Rain", "weather-showers-symbolic"),
        71 | 73 | 77 => ("Snow", "weather-snow-symbolic"),
        75 => ("Heavy Snow", "weather-snow-symbolic"),
        80 | 81 => ("Showers", "weather-showers-scattered-symbolic"),
        82 => ("Heavy Showers", "weather-showers-symbolic"),
        85 | 86 => ("Snow Showers", "weather-snow-symbolic"),
        95 => ("Thunderstorm", "weather-storm-symbolic"),
        96 | 99 => ("Thunderstorm with Hail", "weather-storm-symbolic"),
        _ => ("Unknown", "weather-severe-alert-symbolic"),
    }
}

/// The colour of the sky: a style class.
pub fn sky(code: u8, day: bool) -> &'static str {
    match (code, day) {
        (0..=2, true) => "sky-day",
        (0..=2, false) => "sky-night",
        (71..=77 | 85 | 86, true) => "sky-snow",
        (95..=99, _) => "sky-storm",
        (_, true) => "sky-grey",
        (_, false) => "sky-grey-night",
    }
}

pub fn degrees(celsius: f64, fahrenheit: bool) -> String {
    let v = if fahrenheit { celsius * 1.8 + 32.0 } else { celsius }.round();
    // no "-0"
    format!("{}°", v as i64).replace('-', "−")
}

/// The wind comes from there.
pub fn compass(degrees: f64) -> &'static str {
    ["N", "NE", "E", "SE", "S", "SW", "W", "NW"][((degrees.rem_euclid(360.0) / 45.0).round() as usize) % 8]
}

pub fn uv(index: f64) -> &'static str {
    match index.round() as i64 {
        ..=2 => "Low",
        3..=5 => "Moderate",
        6..=7 => "High",
        8..=10 => "Very High",
        _ => "Extreme",
    }
}

pub fn forecast_url(p: &Place) -> String {
    // two decimals is a kilometre: no more than the forecast needs
    format!(
        "https://api.open-meteo.com/v1/forecast?latitude={:.2}&longitude={:.2}\
         &current=temperature_2m,relative_humidity_2m,apparent_temperature,is_day,weather_code,surface_pressure,wind_speed_10m,wind_direction_10m,wind_gusts_10m\
         &hourly=temperature_2m,precipitation_probability,weather_code,is_day\
         &daily=weather_code,temperature_2m_max,temperature_2m_min,sunrise,sunset,precipitation_sum,precipitation_probability_max,uv_index_max\
         &timezone=auto&timeformat=unixtime&forecast_days=8&forecast_hours=30",
        p.lat, p.lon
    )
}

pub fn search_url(text: &str) -> String {
    let q = glib::Uri::escape_string(text, None, false);
    format!("https://geocoding-api.open-meteo.com/v1/search?name={q}&count=10&language=en&format=json")
}

pub fn parse_places(json: &[u8]) -> Result<Vec<Place>, String> {
    #[derive(Deserialize)]
    struct Answer {
        // left out when nothing was found
        #[serde(default)]
        results: Vec<Found>,
    }
    #[derive(Deserialize)]
    struct Found {
        name: String,
        latitude: f64,
        longitude: f64,
        country: Option<String>,
        admin1: Option<String>,
    }
    let a: Answer = serde_json::from_slice(json).map_err(|e| format!("The answer could not be read: {e}"))?;
    Ok(a.results
        .into_iter()
        .map(|f| {
            let region: Vec<String> = [f.admin1.filter(|a| *a != f.name), f.country].into_iter().flatten().collect();
            Place { name: f.name, region: region.join(", "), lat: f.latitude, lon: f.longitude }
        })
        .collect())
}

/// Where the last answer for a place is kept.
pub fn cache_file(dir: &Path, p: &Place) -> PathBuf {
    dir.join(format!("{:.2}_{:.2}.json", p.lat, p.lon))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &[u8] = include_bytes!("../tests/forecast.json");

    #[test]
    fn reads_a_forecast() {
        let f = Forecast::parse(SAMPLE).unwrap();
        let now = f.current.time;
        assert_eq!(f.current.temperature, 7.6);
        let h = f.hours(now);
        assert_eq!((h.len(), h[0].time), (24, 1797073200));
        assert!(h[0].day && !h[8].day);
        let d = f.days(now);
        assert_eq!(d.len(), 8);
        assert_eq!((d[0].min, d[0].max), (5.1, 8.0));
        assert_eq!(f.clock(d[0].sunrise, true), "08:41");
        // a day later the past is gone
        assert_eq!(f.days(now + 86_400).len(), 7);
        assert_eq!(f.hours(now + 3 * 86_400).len(), 0);
    }

    #[test]
    fn survives_gaps_and_rubbish() {
        let s = String::from_utf8(SAMPLE.to_vec()).unwrap().replace("\"weather_code\":[51,61,", "\"weather_code\":[51,null,");
        assert_eq!(Forecast::parse(s.as_bytes()).unwrap().days(0).len(), 7);
        assert!(Forecast::parse(b"<html>").is_err());
        assert!(Forecast::parse(br#"{"error":true,"reason":"x"}"#).is_err());
    }

    #[test]
    fn words() {
        assert_eq!(degrees(-0.3, false), "0°");
        assert_eq!(degrees(-4.6, false), "−5°");
        assert_eq!(degrees(100.0, true), "212°");
        assert_eq!((compass(0.0), compass(350.0), compass(260.0), compass(135.0)), ("N", "N", "W", "SE"));
        assert_eq!(condition(0, false).0, "Clear");
        assert_eq!(uv(2.4), "Low");
        assert_eq!(uv(11.0), "Extreme");
    }

    #[test]
    fn places() {
        let p = parse_places(r#"{"results":[{"name":"Utrecht","latitude":52.09083,"longitude":5.12222,"country":"The Netherlands","admin1":"Utrecht"},{"name":"X","latitude":1,"longitude":2}]}"#.as_bytes()).unwrap();
        assert_eq!((p[0].region.as_str(), p[1].region.as_str()), ("The Netherlands", ""));
        assert!(parse_places(br#"{"generationtime_ms":0.1}"#).unwrap().is_empty());
        assert!(search_url("São & x").contains("name=S%C3%A3o%20%26%20x&count"));
        assert!(forecast_url(&p[0]).contains("latitude=52.09&longitude=5.12&"));
    }
}
