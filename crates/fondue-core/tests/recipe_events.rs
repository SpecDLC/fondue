//! Recipes on the shared list, one event per change: two phones' adds both
//! count, a recipe bought on a finished trip can be added again, and each
//! change has an Undo through the recipe log's `edit` and `undo`.

use fondue_core::api::Engine;
use fondue_core::seed_events;
use serde_json::{json, Value};

const BALLS: &str = "p:uncle-marks-sausage-balls";
const SALAD: &str = "p:green-salad";
const BECHAMEL: &str = "p:bechamel-classic";

fn run(e: &mut Engine, cmd: Value) -> Value {
    serde_json::from_str(&e.call(&cmd.to_string())).unwrap()
}
fn ok(e: &mut Engine, cmd: Value) -> Value {
    let r = run(e, cmd);
    assert_eq!(r["ok"], true, "{r}");
    r["data"].clone()
}
fn engine() -> Engine {
    let mut e = Engine::default();
    ok(&mut e, json!({"op": "load", "events": seed_events()}));
    e
}

/// A household log: each event stamped one millisecond after the last.
#[derive(Default, Clone)]
struct Log(Vec<Value>);

impl Log {
    fn add(&mut self, body: Value) -> String {
        let n = self.0.len();
        let id = format!("event-{n:06}");
        self.0.push(json!({"id": &id, "ts": 1000 + n, "body": body}));
        id
    }
    /// A change and the edit record the page writes after it. Returns the edit's id.
    fn change(&mut self, body: Value) -> String {
        let id = self.add(body);
        self.add(json!({"type": "edit", "by": "patrick", "text": "Changed the list", "undo": [{"type": "retract", "retracts": id, "by": "patrick"}], "after": [false]}))
    }
    fn undo(&mut self, edit: &str) {
        self.add(json!({"type": "undo", "undoes": edit, "by": "patrick"}));
    }
    fn tick(&mut self, row: &Value) {
        self.add(json!({"type": "cart", "key": row["key"], "had": row["amount"]}));
    }
    fn view(&self) -> Value {
        view(&self.0)
    }
}

fn view(events: &[Value]) -> Value {
    let mut e = Engine::default();
    let merged = ok(&mut e, json!({"op": "merge", "seed": seed_events(), "events": events}));
    assert_eq!(merged["skipped"], json!([]), "{merged}");
    ok(&mut e, json!({"op": "household", "cook": "patrick", "events": events}))
}

fn recipe(id: &str, batches: f64) -> Value {
    let mut ev = ok(&mut engine(), json!({"op": "contribution", "cook": "patrick", "recipe": id, "batches": batches}));
    ev["type"] = json!("recipe");
    ev["again"] = json!(true);
    ev
}
fn outside(batches: f64) -> Value {
    json!({"type": "recipe", "recipe": "weeknight-tacos", "name": "Weeknight Tacos", "batches": batches, "again": true,
           "lines": [{"key": "line:tortillas", "name": "Tortillas", "qty": "8", "times": batches},
                     {"key": "line:salsa", "name": "Salsa", "qty": "1 cup", "times": batches}]})
}
fn drop(id: &str) -> Value {
    json!({"type": "drop_recipe", "recipe": id})
}
fn rows(v: &Value) -> &Vec<Value> {
    v["list"]["rows"].as_array().unwrap()
}
fn shop(v: &Value) -> Vec<(String, f64, bool)> {
    v["shop"].as_array().unwrap().iter().map(|l| (l["recipe"].as_str().unwrap().into(), l["batches"].as_f64().unwrap(), l["partial"].as_bool().unwrap())).collect()
}
fn on(id: &str, batches: f64) -> (String, f64, bool) {
    (id.into(), batches, false)
}

#[test]
fn a_contribution_names_the_revision_it_came_from() {
    let mut e = engine();
    let c = ok(&mut e, json!({"op": "contribution", "cook": "patrick", "recipe": BALLS, "batches": 1.0}));
    let tree = ok(&mut e, json!({"op": "view", "root": BALLS, "cook": "patrick"}));
    assert_eq!(c["rev"], tree["tree"]["rev"]);
}

#[test]
fn two_phones_adding_different_recipes_keep_both_in_either_order() {
    let a = json!({"id": "phone-a-1", "ts": 1000, "body": recipe(BALLS, 1.0)});
    let b = json!({"id": "phone-b-1", "ts": 1000, "body": recipe(SALAD, 2.0)});
    let v = view(&[a.clone(), b.clone()]);
    assert_eq!(shop(&v), [on(BALLS, 1.0), on(SALAD, 2.0)]);
    assert_eq!(v["list"]["recipes"].as_array().unwrap().len(), 2);
    assert_eq!(v, view(&[b, a]));
}

#[test]
fn adding_a_recipe_again_after_a_trip_brings_its_rows_back() {
    let mut log = Log::default();
    log.add(recipe(BALLS, 1.0));
    let before = log.view();
    for r in rows(&before) {
        log.tick(r);
    }
    log.add(json!({"type": "clear_cart"}));
    let after = log.view();
    assert!(rows(&after).is_empty());
    assert_eq!(shop(&after), [(BALLS.to_string(), 1.0, true)], "the recipe stays on the list with nothing left");
    log.add(recipe(BALLS, 1.0));
    let again = log.view();
    assert_eq!(rows(&again), rows(&before));
    assert_eq!(shop(&again), [on(BALLS, 1.0)]);
}

#[test]
fn a_removed_row_makes_a_recipe_partial_until_it_is_put_back() {
    let mut log = Log::default();
    log.add(recipe(BALLS, 1.0));
    let key = rows(&log.view())[0]["key"].clone();
    log.add(json!({"type": "remove", "key": key}));
    assert_eq!(shop(&log.view()), [(BALLS.to_string(), 1.0, true)]);
    log.add(json!({"type": "restore", "key": key}));
    assert_eq!(shop(&log.view()), [on(BALLS, 1.0)]);
}

#[test]
fn a_known_recipe_follows_the_pantry_and_an_unknown_one_keeps_its_lines() {
    let mut log = Log::default();
    let mut sent = recipe(BECHAMEL, 1.0);
    sent["name"] = json!("Old name");
    sent["lines"] = json!([]);
    log.add(sent);
    log.add(json!({"type": "pref", "cook": "patrick", "set": {"op": "pantry", "concept": "c:butter", "node": "i:butter-salted"}}));
    log.add(outside(2.0));
    let v = log.view();
    assert_eq!(v["shop"][0]["name"], "Classic Béchamel");
    assert!(rows(&v).iter().any(|r| r["key"] == "i:butter-salted"), "{}", v["list"]["rows"]);
    assert_eq!(v["shop"][1], json!({"recipe": "weeknight-tacos", "name": "Weeknight Tacos", "batches": 2.0, "partial": false}));
    let salsa = rows(&v).iter().find(|r| r["name"] == "Salsa").unwrap();
    assert_eq!(salsa["amount"], "2 cups");
    log.add(drop("weeknight-tacos"));
    let v = log.view();
    assert_eq!(shop(&v), [on(BECHAMEL, 1.0)]);
    assert!(!rows(&v).iter().any(|r| r["name"] == "Salsa"));
}

#[test]
fn undo_of_an_add_a_change_and_a_removal_restores_the_list_and_its_ticks() {
    let mut log = Log::default();
    let added = log.change(recipe(BALLS, 1.0));
    let first = rows(&log.view())[0].clone();
    log.tick(&first);
    let ticked = log.view();
    assert_eq!(rows(&ticked)[0]["in_cart"], true);

    for body in [recipe(BALLS, 2.0), drop(BALLS), recipe(SALAD, 1.0)] {
        let edit = log.change(body);
        assert_ne!(log.view()["list"], ticked["list"]);
        log.undo(&edit);
        let v = log.view();
        assert_eq!(v["list"], ticked["list"]);
        assert_eq!(v["shop"], ticked["shop"]);
        assert_eq!(v["stale"], json!([]), "an undone change no longer stands in the way");
    }
    log.undo(&added);
    let v = log.view();
    assert!(rows(&v).is_empty());
    assert_eq!(v["shop"], json!([]));
}

#[test]
fn an_undo_is_stale_once_that_recipe_changed_again_or_a_trip_finished() {
    let mut log = Log::default();
    let added = log.change(recipe(BALLS, 1.0));
    let other = log.change(recipe(SALAD, 1.0));
    assert_eq!(log.view()["stale"], json!([]), "another recipe's change does not count");
    log.change(recipe(BALLS, 2.0));
    let now = log.view();
    assert_eq!(now["stale"], json!([added]));

    // Another phone undid the add before it saw the change.
    let mut raced = log.clone();
    raced.undo(&added);
    assert_eq!(raced.view()["shop"], now["shop"]);

    let first = rows(&now)[0].clone();
    log.tick(&first);
    log.add(json!({"type": "clear_cart"}));
    let done = log.view();
    assert!(done["stale"].as_array().unwrap().contains(&json!(other)));
    log.undo(&other);
    assert_eq!(log.view()["shop"], done["shop"]);
}

#[test]
fn only_an_undo_takes_back_a_list_event() {
    let mut e = engine();
    let retract = json!({"type": "retract", "retracts": "list-event-1", "by": "patrick"});
    assert_eq!(run(&mut e, json!({"op": "append", "event": retract}))["ok"], false);
    let edit = ok(&mut e, json!({"op": "append", "event": {"type": "edit", "by": "patrick", "text": "Added", "undo": [retract]}}));
    ok(&mut e, json!({"op": "append", "event": {"type": "undo", "undoes": edit["id"], "by": "patrick"}}));
    assert_eq!(ok(&mut e, json!({"op": "edits"}))[0]["undone"], true);
}

#[test]
fn a_list_from_an_older_shop_event_can_be_changed_and_removed() {
    let mut log = Log::default();
    log.add(json!({"type": "shop", "cook": "patrick", "list": [{"recipe": BALLS, "batches": 1.0}, {"recipe": SALAD, "batches": 1.0}]}));
    let first = rows(&log.view())[0].clone();
    log.tick(&first);
    let before = log.view();
    assert_eq!(shop(&before), [on(BALLS, 1.0), on(SALAD, 1.0)]);
    let changed = log.change(recipe(BALLS, 3.0));
    let dropped = log.change(drop(SALAD));
    assert_eq!(shop(&log.view()), [on(BALLS, 3.0)]);
    log.undo(&dropped);
    log.undo(&changed);
    assert_eq!(log.view()["list"], before["list"]);
}

#[test]
fn a_reset_clears_recipes_until_it_is_taken_back() {
    let mut log = Log::default();
    log.change(recipe(BALLS, 1.0));
    let before = log.view();
    let reset = log.add(json!({"type": "reset"}));
    let v = log.view();
    assert_eq!(v["shop"], json!([]));
    assert!(rows(&v).is_empty());
    let mut later = log.clone();
    later.add(recipe(SALAD, 1.0));
    assert_eq!(shop(&later.view()), [on(SALAD, 1.0)]);
    log.add(json!({"type": "unreset", "reset": reset}));
    assert_eq!(log.view()["list"], before["list"]);
}

#[test]
fn a_malformed_recipe_event_is_skipped() {
    let mut log = Log::default();
    let bad = [
        log.add(json!({"type": "recipe", "recipe": BALLS})),
        log.add(outside(0.0)),
        log.add(outside(101.0)),
        log.add(json!({"type": "drop_recipe"})),
    ];
    log.add(outside(100.0));
    let v = log.view();
    assert_eq!(v["skipped"], json!(bad));
    assert_eq!(v["unreadable"], json!(bad));
    assert_eq!(shop(&v), [on("weeknight-tacos", 100.0)]);
}

#[test]
fn an_unreadable_finish_leaves_undo_alone() {
    let mut log = Log::default();
    let added = log.change(recipe(BALLS, 1.0));
    log.add(json!({"type": "clear_cart", "keys": 7}));
    assert_eq!(log.view()["stale"], json!([]));
    log.undo(&added);
    assert_eq!(log.view()["shop"], json!([]));
}
