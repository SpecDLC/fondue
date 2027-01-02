//! One malformed event must never take the household with it. The commands here
//! are written as text, the way the page sends them, because most of the damage
//! (a lone surrogate, very deep nesting) cannot be built as a `Value`.

use fondue_core::api::Engine;
use fondue_core::seed_events;
use serde_json::{json, Value};

fn good(id: &str, ts: u64, name: &str) -> String {
    json!({"id": id, "ts": ts, "body": {"type": "add", "item": id, "name": name}}).to_string()
}

/// `body` nested `n` objects deep, as text.
fn nested(n: usize) -> String {
    format!("{}1{}", "{\"a\":".repeat(n), "}".repeat(n))
}

/// Every kind of envelope the engine has to set aside, by id.
fn hostile() -> Vec<(&'static str, String)> {
    let env = |id: &str, ts: &str, body: &str| format!("{{\"id\":\"{id}\",\"ts\":{ts},\"body\":{body}}}");
    let add = |id: &str, name: &str| format!("{{\"type\":\"add\",\"item\":\"{id}\",\"name\":\"{name}\"}}");
    vec![
        ("deep-0150", env("deep-0150", "5", &format!("{{\"type\":\"add\",\"item\":\"d\",\"name\":\"deep\",\"x\":{}}}", nested(150)))),
        ("deep-9000", env("deep-9000", "5", &format!("{{\"type\":\"add\",\"x\":{}}}", nested(9000)))),
        ("deep-0100", env("deep-0100", "5", &format!("{{\"type\":\"session\",\"x\":{}}}", nested(100)))),
        ("time-neg1", env("time-neg1", "-1", &add("n", "before time"))),
        ("time-huge", env("time-huge", "1e300", &add("h", "after time"))),
        ("surrogate", env("surrogate", "5", &add("s", "cut \\ud83e"))),
        ("surro-key", env("surro-key", "5", "{\"type\":\"add\",\"item\":\"k\",\"name\":\"k\",\"\\udc00\":1}")),
        ("no-body-1", "{\"id\":\"no-body-1\",\"ts\":5}".into()),
        ("null-body", env("null-body", "5", "null")),
        ("dropped-1", env("dropped-1", "5", "{\"type\":\"unreadable\"}")),
        ("bad-add-1", env("bad-add-1", "5", "{\"type\":\"add\",\"name\":7}")),
        ("bad-pref1", env("bad-pref1", "5", "{\"type\":\"pref\",\"cook\":1}")),
    ]
}

fn call(e: &mut Engine, input: &str) -> Value {
    let out: Value = serde_json::from_str(&e.call(input)).unwrap();
    assert_eq!(out["ok"], true, "{out}");
    out["data"].clone()
}

fn engine() -> Engine {
    let mut e = Engine::default();
    call(&mut e, &json!({"op": "load", "events": serde_json::to_value(seed_events()).unwrap()}).to_string());
    e
}

fn household(events: &[String]) -> Value {
    call(&mut engine(), &format!("{{\"op\":\"household\",\"cook\":\"patrick\",\"events\":[{}]}}", events.join(",")))
}

fn names(view: &Value) -> Vec<&str> {
    view["list"]["rows"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap()).collect()
}

#[test]
fn each_unreadable_envelope_is_counted_and_the_rest_still_show() {
    for (id, bad) in hostile() {
        let view = household(&[good("good-0001", 1, "milk"), bad, good("good-0002", 9, "eggs")]);
        assert_eq!(view["unreadable"], json!([id]), "{id}");
        assert!(view["skipped"].as_array().unwrap().contains(&json!(id)), "{id}");
        assert_eq!(names(&view), ["eggs", "milk"], "{id}");
    }
    let mut all: Vec<String> = hostile().into_iter().map(|(_, e)| e).collect();
    all.push(good("good-0001", 1, "milk"));
    let view = household(&all);
    assert_eq!(view["unreadable"].as_array().unwrap().len(), hostile().len());
    assert_eq!(names(&view), ["milk"]);
}

#[test]
fn a_merge_skips_unreadable_envelopes_and_keeps_the_seed_and_the_rest() {
    let seed = serde_json::to_string(&seed_events()).unwrap();
    let pref = "{\"id\":\"pref-0001\",\"ts\":9,\"body\":{\"type\":\"pref\",\"cook\":\"patrick\",\"set\":{\"op\":\"dial\",\"dial\":\"enforce\"}}}";
    let mut events: Vec<String> = hostile().into_iter().map(|(_, e)| e).collect();
    events.push(pref.into());
    let mut e = engine();
    let merged = call(&mut e, &format!("{{\"op\":\"merge\",\"seed\":{seed},\"events\":[{}]}}", events.join(",")));
    assert_eq!(merged["applied"], 1);
    let skipped = merged["skipped"].as_array().unwrap();
    assert!(skipped.contains(&json!("surrogate")) && skipped.contains(&json!("deep-0150")) && skipped.contains(&json!("time-neg1")), "{merged}");
    assert_eq!(call(&mut e, "{\"op\":\"profile\",\"cook\":\"patrick\"}")["dial"], "enforce");
    // What the page saves after a merge must load again on the next start.
    let saved = call(&mut e, "{\"op\":\"events\"}");
    call(&mut Engine::default(), &json!({"op": "load", "events": saved}).to_string());
}

#[test]
fn an_import_with_an_id_returns_events_another_phone_can_replay() {
    let recipe = json!({"id": "smoke-toast", "title": "Smoke Toast", "serves": "1", "slots": [],
        "steps": [{"verb": "TOAST", "text": "Toast the bread", "mins": 2, "attend": false, "uses": [], "cue": "golden"}]});
    let import = |e: &mut Engine, id: &str| call(e, &json!({"op": "import", "cook": "patrick", "recipe": recipe, "id": id}).to_string());
    let stored = import(&mut engine(), "aaaaaaaaaaaaaaaa")["stored"].clone();
    assert_eq!(stored[0]["id"], "aaaaaaaaaaaaaaaa-0");
    let again = import(&mut engine(), "bbbbbbbbbbbbbbbb")["stored"].clone();
    assert_ne!(stored[0]["id"], again[0]["id"], "a second import, say after a reset, gets new names");
    let events: Vec<Value> = stored.as_array().unwrap().iter().enumerate().map(|(i, ev)| {
        let mut body = ev.clone();
        let id = body.as_object_mut().unwrap().remove("id").unwrap();
        json!({"id": id, "ts": i, "body": body})
    }).collect();
    let mut other = engine();
    let merged = call(&mut other, &json!({"op": "merge", "seed": seed_events(), "events": events}).to_string());
    assert_eq!(merged["skipped"], json!([]));
    assert_eq!(call(&mut other, "{\"op\":\"view\",\"cook\":\"patrick\",\"root\":\"p:smoke-toast\"}")["tree"]["name"], "Smoke Toast");
}
