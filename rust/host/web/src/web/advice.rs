//! The start page's stream tip: what to show, the owner's answer and the way back
//! (`butterpollo_stream::stream_tips`). For the signed-in console only; no token has a scope.

use anyhow::Context;
use butterpollo_stream::{
    state::Shared,
    stream_tips::{self, View},
};
use rubylight_native_api::advice::Answer;
use serde_json::{Value, json};

pub(super) fn handle(h: &Shared, method: &str, path: &str, data: &Value) -> anyhow::Result<Value> {
    let id = || {
        data.get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .context("id is missing")
    };
    Ok(match (method, path) {
        ("GET", "/api/advice") => reply(stream_tips::view(h)),
        ("POST", "/api/advice/answer") => {
            let id = id()?;
            if data["answer"] == "done" {
                return Ok(reply(stream_tips::done(h, id)?));
            }
            if data["answer"] == "auto" {
                return Ok(reply(stream_tips::adjust(h, id)?));
            }
            let answer: Answer = data
                .get("answer")
                .cloned()
                .and_then(|answer| serde_json::from_value(answer).ok())
                .context("answer must be accept, auto, dismiss or done")?;
            reply(stream_tips::answer(h, id, answer)?)
        }
        ("POST", "/api/advice/undo") => reply(stream_tips::undo(h, id()?)?),
        _ => anyhow::bail!("unknown API endpoint"),
    })
}

fn reply(view: View) -> Value {
    json!({"status": true, "tip": view.tip, "applied": view.applied})
}
