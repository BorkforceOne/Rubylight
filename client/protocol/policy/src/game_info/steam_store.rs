//! Public game information for an explicit press on a Steam game. The PC supplies only a
//! numeric app id. No name search, keys, player id, cookies, redirect or image fetch.

use super::cache::Facts;
use serde_json::Value;

/// Bound the response even if the store changes its format.
pub const LIMIT: usize = 1 << 20;

/// The only address a carrier may ask for. Never take a URL or query string from the PC.
pub fn url(steam: u64) -> Option<String> {
    let id = u32::try_from(steam).ok().filter(|&id| id > 0)?;
    Some(format!(
        "https://store.steampowered.com/api/appdetails?appids={id}&filters=basic,publishers,genres,release_date"
    ))
}

fn text(value: &Value, limit: usize) -> Option<String> {
    let line = value.as_str()?.trim();
    if line.is_empty() || line.contains(['<', '>']) {
        return None;
    }
    let plain: String = line
        .chars()
        .filter(|c| !c.is_control())
        .take(limit)
        .collect();
    (!plain.is_empty()).then_some(plain)
}

/// Accept only the requested item. Store HTML, external links, prices and media URLs never
/// become part of the cache, even when supplied alongside these fields.
pub fn facts(steam: u64, body: &[u8]) -> Option<Facts> {
    let id = u32::try_from(steam).ok().filter(|&id| id > 0)?;
    if body.len() > LIMIT {
        return None;
    }
    let reply: Value = serde_json::from_slice(body).ok()?;
    let entry = reply.get(id.to_string())?;
    let data = entry.get("data")?;
    if entry["success"] != true || data["steam_appid"].as_u64() != Some(steam) {
        return None;
    }
    let genres = data["genres"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|genre| text(&genre["description"], 64))
        .take(12)
        .collect();
    let release_year = data["release_date"]["date"].as_str().and_then(|date| {
        date.split(|c: char| !c.is_ascii_digit())
            .filter(|part| part.len() == 4)
            .find_map(|part| {
                part.parse::<u16>()
                    .ok()
                    .filter(|y| (1970..=2100).contains(y))
            })
    });
    let facts = Facts {
        steam_id: Some(id),
        name: text(&data["name"], 128).unwrap_or_default(),
        summary: text(&data["short_description"], 900),
        publisher: text(&data["publishers"][0], 128),
        genres,
        release_year,
        ..Default::default()
    };
    (!facts.is_empty()).then_some(facts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(input: Value) -> Value {
        let reply: Value =
            serde_json::from_str(&crate::game_info::json::call(&input.to_string())).unwrap();
        reply.get("ok").expect("valid store request").clone()
    }

    #[test]
    fn android_and_desktop_request_one_numeric_id_only() {
        for id in [0, u64::from(u32::MAX) + 1, u64::MAX] {
            assert!(url(id).is_none());
            assert_eq!(
                call(json!({"op":"steam_store","steam":id}))["url"],
                Value::Null
            );
        }
        let asked = call(json!({"op":"steam_store","steam":7,"name":"Personal title"}));
        assert_eq!(asked["url"], url(7).unwrap());
        assert!(
            asked["url"]
                .as_str()
                .unwrap()
                .starts_with("https://store.steampowered.com/api/appdetails?appids=7&")
        );
        assert!(!asked.to_string().contains("Personal"));
        assert_eq!(asked["limit"], LIMIT);
    }

    #[test]
    fn keep_bounded_text_for_this_id_only() {
        let body = json!({"7":{"success":true,"data":{
            "steam_appid":7,"name":"Test","short_description":"On a boat.",
            "detailed_description":"<img src='http://invalid.local/'>",
            "publishers":["Paper"],"release_date":{"date":"27 Dec, 2026"},
            "genres":[{"description":"Racing"},{"description":"<a>"},{"description":"A".repeat(900)}]
        }}}).to_string();
        let result = facts(7, body.as_bytes()).unwrap();
        assert_eq!(result.steam_id, Some(7));
        assert_eq!(result.release_year, Some(2026));
        assert_eq!(result.publisher.as_deref(), Some("Paper"));
        assert_eq!(result.genres, ["Racing".to_string(), "A".repeat(64)]);
        assert_eq!(result.summary.as_deref(), Some("On a boat."));
        let answer = call(json!({"op":"steam_store","steam":7,"body":body}));
        assert_eq!(answer["facts"], json!(result));
        assert!(!answer.to_string().contains("http"));
        assert!(facts(8, body.as_bytes()).is_none());
        assert!(
            facts(
                7,
                body.replace("\"steam_appid\":7", "\"steam_appid\":8")
                    .as_bytes()
            )
            .is_none()
        );
        assert!(facts(7, body.replace("true", "false").as_bytes()).is_none());
        assert!(facts(7, &vec![b' '; LIMIT + 1]).is_none());
        assert!(facts(7, br#"{"7":{"success":true,"data":{"steam_appid":7}}}"#).is_none());
    }
}
