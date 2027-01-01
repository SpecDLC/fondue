//! Estimated step times, and what cooks say a step really took (FONDUE-SITE-15).

use fondue_core::api::Engine;
use fondue_core::seed_events;
use serde_json::{json, Value};

const BALLS: &str = "p:uncle-marks-sausage-balls";

fn run(e: &mut Engine, cmd: Value) -> Value {
    serde_json::from_str(&e.call(&cmd.to_string())).unwrap()
}
fn ok(e: &mut Engine, cmd: Value) -> Value {
    let r = run(e, cmd);
    assert_eq!(r["ok"], true, "{}", r);
    r["data"].clone()
}
fn engine() -> Engine {
    let mut e = Engine::default();
    ok(&mut e, json!({"op": "load", "events": seed_events()}));
    e
}
fn tree(e: &mut Engine, node: &str) -> Value {
    ok(e, json!({"op": "view", "root": node, "cook": "patrick"}))["tree"].clone()
}
fn step<'a>(t: &'a Value, verb: &str) -> &'a Value {
    t["steps"].as_array().unwrap().iter().find(|s| s["verb"] == verb).unwrap()
}
fn time(step: &str, mins: f64) -> Value {
    json!({"type": "time_log", "cook": "patrick", "node": BALLS, "rev": "^", "step": step, "mins": mins})
}
fn times(e: &mut Engine) -> Vec<f64> {
    ok(e, json!({"op": "times", "node": BALLS})).as_array().unwrap().iter().map(|t| t["mins"].as_f64().unwrap()).collect()
}
fn append(e: &mut Engine, event: Value) -> u64 {
    ok(e, json!({"op": "append", "event": event}))["seq"].as_u64().unwrap()
}

#[test]
fn estimated_steps_carry_a_band_and_the_total_counts_it() {
    let t = tree(&mut engine(), BALLS);
    assert_eq!(step(&t, "ROLL")["estimate"], json!({"low": 8.0, "high": 15.0}));
    assert_eq!(step(&t, "FLIP")["estimate"], json!({"low": 2.0, "high": 2.0}));
    assert_eq!(step(&t, "ROLL")["mins"], 0.0, "an estimate is not a set time");
    assert!(step(&t, "BAKE").get("estimate").is_none());
    // 5 mix + 13 bake + 5 bake + 5 rest, plus 8 to 15 rolling and 2 flipping.
    assert_eq!((t["total_mins"].as_f64(), t["total_max_mins"].as_f64()), (Some(38.0), Some(45.0)));
    let mac = tree(&mut engine(), "p:mac-and-cheese-nana");
    assert_eq!(mac["total_mins"], mac["total_max_mins"], "nothing estimated, one number");
}

#[test]
fn a_loaded_recipe_may_estimate_a_step_but_not_both_time_and_estimate_it() {
    let recipe = |mins: f64, estimate: Value| json!({"id": "biscuits", "title": "Biscuits", "slots": [],
        "steps": [{"verb": "CUT", "text": "Cut rounds.", "mins": mins, "attend": true, "uses": [], "cue": "", "estimate": estimate}]});
    let mut e = engine();
    let n = ok(&mut e, json!({"op": "events"})).as_array().unwrap().len();
    for bad in [recipe(3.0, json!({"low": 1, "high": 2})), recipe(0.0, json!({"low": 5, "high": 2})), recipe(0.0, json!({"low": 0, "high": 2})), recipe(0.0, json!("soon"))] {
        let r = run(&mut e, json!({"op": "import", "recipe": bad, "cook": "t"}));
        assert_eq!(r["ok"], false, "{bad}");
        assert!(r["error"].as_str().unwrap().contains("steps[0].estimate"), "{r}");
    }
    assert_eq!(ok(&mut e, json!({"op": "events"})).as_array().unwrap().len(), n);
    ok(&mut e, json!({"op": "import", "recipe": recipe(0.0, json!({"low": 3, "high": 6})), "cook": "t"}));
    assert_eq!(tree(&mut e, "p:biscuits")["total_max_mins"], 6.0);
}

#[test]
fn recorded_times_are_kept_per_step_and_can_be_taken_back() {
    let mut e = engine();
    let roll = step(&tree(&mut e, BALLS), "ROLL")["text"].as_str().unwrap().to_string();
    append(&mut e, time(&roll, 14.0));
    let seq = append(&mut e, time(&roll, 40.0));
    append(&mut e, time("", 55.0));
    assert_eq!(times(&mut e), [14.0, 40.0, 55.0]);
    append(&mut e, json!({"type": "edit", "by": "patrick", "text": "Recorded 40 min", "undo": [{"type": "retract", "seq": seq, "by": "patrick"}]}));
    let edits = ok(&mut e, json!({"op": "edits"}));
    append(&mut e, json!({"type": "undo", "undoes": edits[0]["seq"], "by": "patrick"}));
    assert_eq!(times(&mut e), [14.0, 55.0]);
    // Recording a time changes no rating.
    assert_eq!(tree(&mut e, BALLS)["outcome_n"], 0);
    for bad in [time("Knead it.", 5.0), time(&roll, 0.0), time(&roll, 2000.0)] {
        assert_eq!(run(&mut e, json!({"op": "append", "event": bad}))["ok"], false, "{bad}");
    }
}

#[test]
fn recorded_times_survive_a_revision_that_keeps_the_step() {
    let mut e = engine();
    let seed = ok(&mut e, json!({"op": "events"}));
    let roll = step(&tree(&mut e, BALLS), "ROLL")["text"].as_str().unwrap().to_string();
    append(&mut e, time(&roll, 14.0));
    let saved = ok(&mut e, json!({"op": "events"}));
    // The release narrows the estimate: the recipe's revision changes, the step's words do not.
    // As the page passes it: the raw seed, with "^" still standing for the latest revision.
    let mut revised: Vec<Value> = seed_events().into_iter().map(|e| serde_json::to_value(e).unwrap()).collect();
    for ev in revised.iter_mut().filter(|ev| ev["type"] == "commit" && ev["node"] == BALLS) {
        ev["body"]["steps"][1]["estimate"] = json!({"low": 10.0, "high": 14.0});
    }
    let mut now = Engine::default();
    let r = ok(&mut now, json!({"op": "rebase", "seed": revised, "saved": saved, "saved_seed_len": seed.as_array().unwrap().len()}));
    assert_eq!(r["skipped"], 0, "{r}");
    assert_eq!(times(&mut now), [14.0]);
}
