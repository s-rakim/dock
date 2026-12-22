//! Weather from Open-Meteo: free, no account, no key. The only things sent are
//! what is typed in the city search and, rounded, the coordinates of the pick.

use crate::{config::Place, tiles::Sky};
use serde_json::Value;

pub const FORECAST_HOST: &str = "api.open-meteo.com";
pub const SEARCH_HOST: &str = "geocoding-api.open-meteo.com";

#[derive(Clone, Debug, PartialEq)]
pub struct Weather {
    pub sky: Sky,
    pub words: &'static str,
    pub celsius: f32,
    pub feels: f32,
    pub days: Vec<Day>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Day {
    /// 0 is Sunday, as Windows counts.
    pub weekday: usize,
    pub sky: Sky,
    pub high: f32,
    pub low: f32,
}

pub fn forecast_path(p: &Place) -> String {
    format!(
        "/v1/forecast?latitude={:.2}&longitude={:.2}&timezone=auto&forecast_days=6\
         &current=temperature_2m,apparent_temperature,weather_code,is_day\
         &daily=weather_code,temperature_2m_max,temperature_2m_min",
        p.latitude, p.longitude
    )
}

pub fn search_path(query: &str) -> String {
    let safe = |b: u8| b.is_ascii_alphanumeric() || b"-_.~".contains(&b);
    let name: String =
        query.trim().bytes().map(|b| if safe(b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    format!("/v1/search?name={name}&count=6&language=en&format=json")
}

/// WMO weather codes, in as many words as fit on a label.
fn read_code(code: i64, day: bool) -> (Sky, &'static str) {
    match code {
        0 => (if day { Sky::Sun } else { Sky::Moon }, "clear"),
        1 => (if day { Sky::Sun } else { Sky::Moon }, "mostly clear"),
        2 => (if day { Sky::SunCloud } else { Sky::MoonCloud }, "partly cloudy"),
        3 => (Sky::Cloud, "overcast"),
        45 | 48 => (Sky::Fog, "fog"),
        51..=57 => (Sky::Rain, "drizzle"),
        61..=67 => (Sky::Rain, "rain"),
        71..=77 => (Sky::Snow, "snow"),
        80..=82 => (Sky::Rain, "showers"),
        85 | 86 => (Sky::Snow, "snow showers"),
        95..=99 => (Sky::Storm, "thunderstorms"),
        _ => (Sky::Unknown, "unknown"),
    }
}

pub fn parse(json: &str) -> Option<Weather> {
    let v: Value = serde_json::from_str(json).ok()?;
    let (now, daily) = (&v["current"], &v["daily"]);
    let (sky, words) = read_code(now["weather_code"].as_i64()?, now["is_day"].as_i64() != Some(0));
    let celsius = now["temperature_2m"].as_f64()? as f32;
    let days = daily["time"].as_array().into_iter().flatten().enumerate().filter_map(|(i, date)| {
        Some(Day {
            weekday: weekday(date.as_str()?)?,
            sky: read_code(daily["weather_code"][i].as_i64()?, true).0,
            high: daily["temperature_2m_max"][i].as_f64()? as f32,
            low: daily["temperature_2m_min"][i].as_f64()? as f32,
        })
    });
    Some(Weather {
        sky,
        words,
        celsius,
        feels: now["apparent_temperature"].as_f64().map_or(celsius, |f| f as f32),
        days: days.collect(),
    })
}

/// Of a date written 2026-12-22.
fn weekday(date: &str) -> Option<usize> {
    let mut parts = date.splitn(3, '-').map(|p| p.parse::<i64>().ok());
    let (y, m, d) = (parts.next()??, parts.next()??, parts.next()??);
    // Sakamoto's method.
    let shift = *[0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4].get(usize::try_from(m - 1).ok()?)?;
    let y = if m < 3 { y - 1 } else { y };
    Some((y + y / 4 - y / 100 + y / 400 + shift + d).rem_euclid(7) as usize)
}

pub fn cities(json: &str) -> Option<Vec<Place>> {
    let v: Value = serde_json::from_str(json).ok()?;
    let mut found: Vec<Place> = vec![];
    for c in v["results"].as_array().into_iter().flatten() {
        let text = |k: &str| c[k].as_str().filter(|s| !s.is_empty());
        let (Some(name), Some(latitude), Some(longitude)) =
            (text("name"), c["latitude"].as_f64(), c["longitude"].as_f64())
        else {
            continue;
        };
        let region = text("admin1").filter(|r| *r != name);
        let name = [Some(name), region, text("country")].into_iter().flatten().collect::<Vec<_>>().join(", ");
        if !found.iter().any(|p| p.name == name) {
            // Two decimals is about a kilometre: enough for weather.
            let round = |x: f64| (x * 100.0).round() / 100.0;
            found.push(Place { name, latitude: round(latitude), longitude: round(longitude) });
        }
    }
    Some(found)
}

pub fn degrees(celsius: f32, fahrenheit: bool) -> String {
    let t = if fahrenheit { celsius * 1.8 + 32.0 } else { celsius };
    // Rounding -0.4 must not give "-0".
    format!("{}°", t.round() as i32).replace('-', "\u{2212}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_forecast() {
        let w = parse(
            r#"{"current":{"time":"2026-12-22T09:00","temperature_2m":-0.4,"apparent_temperature":-4.6,"weather_code":2,"is_day":0},
                "daily":{"time":["2026-12-22","2026-12-23"],"weather_code":[61,null],"temperature_2m_max":[3.1,4],"temperature_2m_min":[-2.5,1]}}"#,
        )
        .unwrap();
        assert_eq!((w.sky, w.words), (Sky::MoonCloud, "partly cloudy"));
        assert_eq!(w.days, [Day { weekday: 2, sky: Sky::Rain, high: 3.1, low: -2.5 }]);
        assert_eq!(degrees(w.celsius, false), "0°");
        assert_eq!(degrees(w.feels, false), "\u{2212}5°");
        assert_eq!(degrees(20.0, true), "68°");
        assert!(parse("{}").is_none() && parse("<html>").is_none());
    }

    #[test]
    fn reads_cities() {
        let c = cities(r#"{"results":[{"name":"Lima","admin1":"Lima","country":"Peru","latitude":-12.0432,"longitude":-77.0282},
            {"name":"Lima","admin1":"Ohio","country":"United States","latitude":40.74,"longitude":-84.1},{"name":""}]}"#);
        let names: Vec<_> = c.unwrap().into_iter().map(|p| (p.name, p.latitude)).collect();
        assert_eq!(names, [("Lima, Peru".to_owned(), -12.04), ("Lima, Ohio, United States".to_owned(), 40.74)]);
        assert_eq!(cities("{}").unwrap(), []);
        assert_eq!(search_path(" São Paulo&x "), "/v1/search?name=S%C3%A3o%20Paulo%26x&count=6&language=en&format=json");
    }

    #[test]
    fn weekdays() {
        assert_eq!(weekday("2026-12-22"), Some(2));
        assert_eq!(weekday("2024-02-29"), Some(4));
        assert_eq!(weekday("2026-13-01"), None);
        assert_eq!(weekday("soon"), None);
    }
}
