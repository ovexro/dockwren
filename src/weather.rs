//! Overview clock widget: the weather of one city, from Open-Meteo (open source, no account, no key).
//!
//! Off until a city is saved under Settings → General. What leaves this server: the city name (once, to
//! find it) and its coordinates rounded to two decimals (at most every 30 minutes). Nothing else.
//! The panel fetches (through curl, like the other outgoing calls), so the browser never talks to a third party.
//! The saved place lives in `weather.json` in the data directory. Date and time come from the browser, not from here.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use askama::Template;
use axum::{
    Form, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};

use crate::auth::SharedAuth;

const FILE: &str = "weather.json";
/// A reading is reused this long; a failed fetch is not retried for `RETRY`.
const FRESH: Duration = Duration::from_secs(30 * 60);
const RETRY: Duration = Duration::from_secs(5 * 60);
const GEOCODE_URL: &str = "https://geocoding-api.open-meteo.com/v1/search";
const FORECAST_URL: &str = "https://api.open-meteo.com/v1/forecast";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub name: String,
    pub lat: f64,
    pub lon: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Now {
    pub temp: i32,
    pub code: u8,
    pub day: bool,
}

static DIR: OnceLock<PathBuf> = OnceLock::new();
static CACHE: Mutex<Option<(Instant, Place, Option<Now>)>> = Mutex::new(None);

/// Tell the module where the data directory is (tests never call it, so they touch no disk and no network).
pub fn init(data_dir: &Path) {
    let _ = DIR.set(data_dir.to_path_buf());
}

pub fn load(dir: &Path) -> Option<Place> {
    serde_json::from_str(&std::fs::read_to_string(dir.join(FILE)).ok()?).ok()
}

fn save(dir: &Path, p: &Place) -> Result<(), String> {
    let text = serde_json::to_string(p).map_err(|e| e.to_string())?;
    let path = dir.join(FILE);
    let tmp = dir.join("weather.json.dockwren-new");
    std::fs::write(&tmp, text)
        .and_then(|()| std::fs::rename(&tmp, &path))
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn clear(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(FILE));
}

/// The city text as typed: one line of 1 to 80 characters.
pub fn clean_city(raw: &str) -> Result<String, &'static str> {
    let c = raw.trim();
    if c.is_empty() || c.chars().count() > 80 || c.chars().any(char::is_control) {
        return Err("Enter a city name (one line, up to 80 characters).");
    }
    Ok(c.to_string())
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// First hit of the geocoding answer; the key `results` is missing when nothing matches.
pub fn parse_geocode(json: &str) -> Option<Place> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let r = v.get("results")?.get(0)?;
    Some(Place {
        name: r.get("name")?.as_str()?.to_string(),
        lat: round2(r.get("latitude")?.as_f64()?),
        lon: round2(r.get("longitude")?.as_f64()?),
    })
}

pub fn parse_forecast(json: &str) -> Option<Now> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let c = v.get("current")?;
    Some(Now {
        temp: c.get("temperature_2m")?.as_f64()?.round() as i32,
        code: u8::try_from(c.get("weather_code")?.as_u64()?).ok()?,
        day: c.get("is_day")?.as_u64()? == 1,
    })
}

/// WMO weather code to (short text, icon name used by `weather.html`).
pub fn describe(code: u8, day: bool) -> (&'static str, &'static str) {
    match code {
        0 => ("Clear", if day { "sun" } else { "moon" }),
        1 => ("Mostly clear", if day { "sun" } else { "moon" }),
        2 => ("Partly cloudy", if day { "partly" } else { "partly-night" }),
        3 => ("Cloudy", "cloud"),
        45 | 48 => ("Fog", "fog"),
        51..=57 => ("Drizzle", "rain"),
        61..=65 => ("Rain", "rain"),
        66 | 67 => ("Freezing rain", "rain"),
        71..=77 => ("Snow", "snow"),
        80..=82 => ("Showers", "rain"),
        85 | 86 => ("Snow showers", "snow"),
        95 => ("Thunderstorm", "storm"),
        96 | 99 => ("Thunderstorm, hail", "storm"),
        _ => ("Unknown", "cloud"),
    }
}

/// One GET through curl; query values are URL-encoded by curl itself.
async fn get_json(url: &str, query: &[(&str, String)]) -> Option<String> {
    let mut cmd = tokio::process::Command::new("curl");
    cmd.args([
        "-sS",
        "--fail",
        "--max-time",
        "8",
        "--proto",
        "=https",
        "-G",
        url,
    ])
    .kill_on_drop(true)
    .stderr(std::process::Stdio::null());
    for (k, v) in query {
        cmd.arg("--data-urlencode").arg(format!("{k}={v}"));
    }
    let out = cmd.output().await.ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

async fn geocode(city: &str) -> Option<Place> {
    let q = [
        ("name", city.to_string()),
        ("count", "1".into()),
        ("language", "en".into()),
        ("format", "json".into()),
    ];
    parse_geocode(&get_json(GEOCODE_URL, &q).await?)
}

async fn fetch_now(p: &Place) -> Option<Now> {
    let q = [
        ("latitude", p.lat.to_string()),
        ("longitude", p.lon.to_string()),
        ("current", "temperature_2m,weather_code,is_day".into()),
        ("timezone", "auto".into()),
    ];
    parse_forecast(&get_json(FORECAST_URL, &q).await?)
}

/// The reading for `p`, from the cache when it is fresh enough.
async fn current(p: &Place) -> Option<Now> {
    {
        let c = CACHE.lock().unwrap();
        if let Some((at, cached, now)) = c.as_ref() {
            let limit = if now.is_some() { FRESH } else { RETRY };
            if cached == p && at.elapsed() < limit {
                return *now;
            }
        }
    }
    let now = fetch_now(p).await;
    *CACHE.lock().unwrap() = Some((Instant::now(), p.clone(), now));
    now
}

#[derive(Clone)]
struct St {
    auth: SharedAuth,
}

pub fn router(auth: SharedAuth) -> Router {
    Router::new()
        .route("/weather", get(widget))
        .route("/settings/weather", get(setting).post(save_city))
        .route("/settings/weather/remove", post(remove_city))
        .with_state(St { auth })
}

#[derive(Template)]
#[template(path = "weather.html")]
struct Widget {
    city: Option<String>,
    temp: i32,
    label: &'static str,
    icon: &'static str,
    ok: bool,
}

async fn widget(State(s): State<St>, headers: HeaderMap) -> Response {
    if s.auth.session_of(&headers).is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let place = DIR.get().and_then(|d| load(d));
    let (city, now) = match place {
        Some(p) => {
            let now = current(&p).await;
            (Some(p.name), now)
        }
        None => (None, None),
    };
    let (label, icon) = now.map_or(("", "cloud"), |n| describe(n.code, n.day));
    let w = Widget {
        city,
        temp: now.map_or(0, |n| n.temp),
        label,
        icon,
        ok: now.is_some(),
    };
    Html(w.render().expect("weather widget renders")).into_response()
}

#[derive(Template)]
#[template(path = "weather_setting.html")]
struct Setting {
    city: String,
    has_city: bool,
    error: Option<&'static str>,
    note: Option<String>,
}

fn setting_view(error: Option<&'static str>, note: Option<String>) -> Response {
    let place = DIR.get().and_then(|d| load(d));
    let v = Setting {
        has_city: place.is_some(),
        city: place.map(|p| p.name).unwrap_or_default(),
        error,
        note,
    };
    Html(v.render().expect("weather setting renders")).into_response()
}

async fn setting(State(s): State<St>, headers: HeaderMap) -> Response {
    if s.auth.session_of(&headers).is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    setting_view(None, None)
}

#[derive(Deserialize)]
struct CityForm {
    city: String,
}

async fn save_city(State(s): State<St>, headers: HeaderMap, Form(f): Form<CityForm>) -> Response {
    if s.auth.session_of(&headers).is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if !crate::same_origin(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(dir) = DIR.get() else {
        return setting_view(Some("The panel has no data directory."), None);
    };
    let city = match clean_city(&f.city) {
        Ok(c) => c,
        Err(e) => return setting_view(Some(e), None),
    };
    let Some(place) = geocode(&city).await else {
        return setting_view(
            Some(
                "No city found with that name (or the weather service did not answer). Try again.",
            ),
            None,
        );
    };
    if let Err(e) = save(dir, &place) {
        eprintln!("weather: cannot save: {e}");
        return setting_view(Some("Could not save the city."), None);
    }
    *CACHE.lock().unwrap() = None;
    crate::audit::record("weather.set", &place.name);
    let note = format!("Saved. Overview now shows the weather in {}.", place.name);
    setting_view(None, Some(note))
}

async fn remove_city(State(s): State<St>, headers: HeaderMap) -> Response {
    if s.auth.session_of(&headers).is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if !crate::same_origin(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if let Some(dir) = DIR.get() {
        clear(dir);
    }
    *CACHE.lock().unwrap() = None;
    crate::audit::record("weather.remove", "");
    setting_view(None, Some("Removed. Nothing is sent out any more.".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geocode_answer_gives_the_first_place_rounded() {
        let j = r#"{"results":[{"id":1,"name":"Bucharest","latitude":44.43225,"longitude":26.10626,"country":"Romania"},{"name":"Other","latitude":1,"longitude":2}]}"#;
        assert_eq!(
            parse_geocode(j),
            Some(Place {
                name: "Bucharest".into(),
                lat: 44.43,
                lon: 26.11
            })
        );
        assert_eq!(parse_geocode(r#"{"generationtime_ms":0.5}"#), None);
        assert_eq!(parse_geocode("not json"), None);
    }

    #[test]
    fn forecast_answer_gives_rounded_temperature_code_and_daylight() {
        let j = r#"{"current":{"time":"2026-12-21T22:00","temperature_2m":-2.6,"weather_code":3,"is_day":0}}"#;
        assert_eq!(
            parse_forecast(j),
            Some(Now {
                temp: -3,
                code: 3,
                day: false
            })
        );
        assert_eq!(parse_forecast(r#"{"current":{}}"#), None);
        assert_eq!(parse_forecast(r#"{"error":true}"#), None);
    }

    #[test]
    fn every_weather_code_has_a_text_and_a_known_icon() {
        let icons = [
            "sun",
            "moon",
            "partly",
            "partly-night",
            "cloud",
            "fog",
            "rain",
            "snow",
            "storm",
        ];
        for code in 0..=99u8 {
            for day in [true, false] {
                let (text, icon) = describe(code, day);
                assert!(!text.is_empty() && icons.contains(&icon), "{code}: {icon}");
            }
        }
        assert_eq!(describe(3, true), ("Cloudy", "cloud"));
        assert_eq!(describe(0, false), ("Clear", "moon"));
        assert_eq!(describe(95, true).1, "storm");
    }

    #[test]
    fn city_text_is_one_short_line() {
        assert_eq!(clean_city("  Cluj-Napoca "), Ok("Cluj-Napoca".into()));
        assert!(clean_city("   ").is_err());
        assert!(clean_city("a\nb").is_err());
        assert!(clean_city(&"x".repeat(81)).is_err());
        assert!(clean_city(&"é".repeat(80)).is_ok());
    }

    #[test]
    fn the_place_survives_a_restart_and_can_be_removed() {
        let d = std::env::temp_dir().join(format!("dockwren-test-weather-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(load(&d), None);
        let p = Place {
            name: "Iasi".into(),
            lat: 47.16,
            lon: 27.59,
        };
        save(&d, &p).unwrap();
        assert_eq!(load(&d), Some(p));
        clear(&d);
        assert_eq!(load(&d), None);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
