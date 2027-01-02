//! Finished trips: the finish event records the store and what was bought, and
//! an Undo naming it takes the whole trip back until something new is ticked.

use fondue_core::api::Engine;
use fondue_core::seed_events;
use serde_json::{json, Value};

const START: u64 = 1_800_000_000_000;
const MILK: &str = "0036000291452";

fn ok(e: &mut Engine, cmd: Value) -> Value {
    let r: Value = serde_json::from_str(&e.call(&cmd.to_string())).unwrap();
    assert_eq!(r["ok"], true, "{r}");
    r["data"].clone()
}

/// A household log: each event stamped one millisecond after the last.
#[derive(Default, Clone)]
struct Log(Vec<Value>);

impl Log {
    fn add(&mut self, body: Value) -> String {
        let n = self.0.len() as u64;
        let id = format!("event-{n:06}");
        self.0.push(json!({"id": &id, "client_ts": START + n, "body": body}));
        id
    }
    fn item(&mut self, name: &str) -> String {
        let item = format!("item-{}", self.0.len());
        self.add(json!({"type": "add", "item": item, "name": name}));
        format!("line:{name}")
    }
    fn tick(&mut self, key: &str) {
        self.add(json!({"type": "cart", "key": key, "had": ""}));
    }
    fn price(&mut self, key: &str, cents: u32) {
        let purchase = format!("hand-{}", self.0.len());
        self.add(json!({"type": "price", "purchase": purchase, "key": key, "cents": cents, "store": ""}));
    }
    /// Add, tick and finish one item.
    fn shop(&mut self, name: &str, store: &str) -> String {
        let key = self.item(name);
        self.tick(&key);
        self.add(finish(store, &[&key]))
    }
    fn view(&self) -> Value {
        let mut e = Engine::default();
        let merged = ok(&mut e, json!({"op": "merge", "seed": seed_events(), "events": self.0}));
        assert_eq!(merged["skipped"], json!([]), "{merged}");
        ok(&mut e, json!({"op": "household", "cook": "patrick", "events": self.0}))
    }
}

fn finish(store: &str, keys: &[&str]) -> Value {
    let bought: Vec<Value> = keys.iter().map(|k| json!({"key": k, "name": k.trim_start_matches("line:")})).collect();
    json!({"type": "clear_cart", "keys": keys, "store": store, "bought": bought})
}
fn undo(id: &str) -> Value {
    json!({"type": "clear_cart", "keys": [], "undoes": id})
}
fn ids(v: &Value) -> Vec<&str> {
    v["trips"].as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap()).collect()
}
fn rows(v: &Value) -> &Vec<Value> {
    v["list"]["rows"].as_array().unwrap()
}

#[test]
fn a_finished_trip_keeps_its_id_time_store_and_lines() {
    let mut log = Log::default();
    assert_eq!(log.view()["trips"], json!([]));
    assert_eq!(log.view()["list"]["store"], "");
    let milk = log.item("milk");
    let bread = log.item("bread");
    let scan = log.add(json!({"type": "scan", "code": MILK, "at": START}));
    log.add(json!({"type": "cart", "key": milk, "had": "", "code": MILK, "scan": scan, "instead": true}));
    log.price(&milk, 349);
    log.tick(&bread);
    let bought = json!([
        {"key": bread, "name": "bread"},
        {"key": milk, "name": "milk", "amount": "1 gallon", "code": MILK, "scans": [scan], "instead": [scan], "cents": 349},
    ]);
    let at = START + log.0.len() as u64;
    let id = log.add(json!({"type": "clear_cart", "keys": [bread, milk], "store": "Corner Market", "bought": bought}));
    let v = log.view();
    assert_eq!(v["trips"], json!([{"id": id, "at": at, "store": "Corner Market", "bought": bought, "can_undo": true}]));
    assert!(rows(&v).is_empty());
    assert_eq!(v["list"]["store"], "Corner Market");
    assert_eq!(v["list"]["stores"], json!(["Corner Market"]));
}

#[test]
fn undo_restores_rows_ticks_and_prices() {
    let mut log = Log::default();
    let milk = log.item("milk");
    log.item("bread");
    log.tick(&milk);
    log.price(&milk, 349);
    let before = log.view();
    assert_eq!(before["list"]["trip_cents"], 349);

    let id = log.add(finish("Corner Market", &[&milk]));
    assert_eq!(log.view()["list"]["trip_cents"], 0);
    log.add(undo(&id));
    let after = log.view();
    assert_eq!(after["list"], before["list"]);
    assert_eq!(after["trips"], json!([]));
    assert_eq!(after["skipped"], json!([]));
}

#[test]
fn undo_is_refused_once_something_new_is_ticked() {
    let mut log = Log::default();
    let bread = log.item("bread");
    let id = log.shop("milk", "Corner Market");
    log.item("eggs");
    assert_eq!(log.view()["trips"][0]["can_undo"], true, "only a tick ends the chance to undo");
    log.tick(&bread);
    log.add(json!({"type": "uncart", "key": bread}));
    let done = log.view();
    assert_eq!(done["trips"][0]["can_undo"], false);
    log.add(undo(&id));
    assert_eq!(log.view(), done);
}

#[test]
fn a_second_undo_and_an_undo_of_an_older_trip_are_ignored() {
    let mut log = Log::default();
    let first = log.shop("milk", "Corner Market");
    let second = log.shop("bread", "Farm Stand");
    let done = log.view();
    assert_eq!(done["trips"][0]["can_undo"], false);

    log.add(undo(&first));
    log.add(undo("no-such-trip"));
    assert_eq!(log.view(), done);

    log.add(undo(&second));
    let once = log.view();
    assert_eq!(ids(&once), [first.as_str()]);
    assert_eq!(rows(&once)[0]["in_cart"], true);
    assert_eq!(once["list"]["store"], "Corner Market");
    log.add(undo(&second));
    assert_eq!(log.view(), once);
    // An Undo with no keys must not clear the cart either.
    log.add(json!({"type": "clear_cart", "undoes": second}));
    assert_eq!(log.view(), once);
}

#[test]
fn two_trips_for_the_same_recipe_keep_separate_records() {
    let recipe = json!({"type": "recipe", "recipe": "weeknight-tacos", "name": "Weeknight Tacos", "batches": 1.0, "again": true,
                        "lines": [{"key": "line:salsa", "name": "salsa", "qty": "", "times": 1.0}]});
    let mut log = Log::default();
    let mut trips = vec![];
    for store in ["Corner Market", "Farm Stand"] {
        log.add(recipe.clone());
        log.tick("line:salsa");
        assert_eq!(rows(&log.view())[0]["in_cart"], true);
        trips.push(log.add(finish(store, &["line:salsa"])));
    }
    let v = log.view();
    assert_eq!(ids(&v), trips);
    assert_eq!(v["trips"][0]["store"], "Corner Market");
    assert_eq!(v["trips"][1]["store"], "Farm Stand");
    assert_eq!(v["trips"][0]["bought"], v["trips"][1]["bought"]);
}

#[test]
fn an_older_finish_without_a_record_folds_as_before() {
    let mut log = Log::default();
    let milk = log.item("milk");
    let bread = log.item("bread");
    log.tick(&milk);
    log.tick(&bread);
    log.price(&milk, 349);
    log.add(json!({"type": "clear_cart", "keys": [milk]}));
    let v = log.view();
    assert_eq!(rows(&v).len(), 1);
    assert_eq!(v["trips"], json!([]));
    log.add(json!({"type": "clear_cart"}));
    let v = log.view();
    assert!(rows(&v).is_empty());
    assert_eq!(v["trips"], json!([]));

    // It is still the latest finish, so the recorded one before it stands.
    let id = log.shop("rice", "Corner Market");
    log.add(json!({"type": "clear_cart", "keys": []}));
    log.add(undo(&id));
    let v = log.view();
    assert_eq!(ids(&v), [id.as_str()]);
    assert_eq!(v["trips"][0]["can_undo"], false);
}

#[test]
fn an_undone_trip_leaves_earlier_recipe_changes_undoable() {
    let mut log = Log::default();
    let added = log.add(json!({"type": "recipe", "recipe": "weeknight-tacos", "name": "Weeknight Tacos", "batches": 1.0, "again": true,
                               "lines": [{"key": "line:salsa", "name": "salsa", "qty": "", "times": 1.0}]}));
    let edit = log.add(json!({"type": "edit", "by": "patrick", "text": "Changed the list", "undo": [{"type": "retract", "retracts": added, "by": "patrick"}], "after": [false]}));
    log.add(undo("no-such-trip"));
    assert_eq!(log.view()["stale"], json!([]));
    log.tick("line:salsa");
    let id = log.add(finish("Corner Market", &["line:salsa"]));
    assert_eq!(log.view()["stale"], json!([edit]));
    log.add(undo(&id));
    assert_eq!(log.view()["stale"], json!([]));
    log.add(json!({"type": "undo", "undoes": edit, "by": "patrick"}));
    assert_eq!(log.view()["shop"], json!([]));
}

#[test]
fn unreadable_ticks_and_finishes_change_nothing() {
    let mut log = Log::default();
    let id = log.shop("milk", "Corner Market");
    let bad = [
        log.add(json!({"type": "cart", "key": 7})),
        log.add(json!({"type": "clear_cart", "keys": 7, "store": "Farm Stand", "bought": []})),
        log.add(json!({"type": "clear_cart", "keys": 7, "undoes": id})),
    ];
    let v = log.view();
    assert_eq!(v["unreadable"], json!(bad));
    assert_eq!(ids(&v), [id.as_str()]);
    assert_eq!(v["trips"][0]["can_undo"], true);
    log.add(undo(&id));
    assert_eq!(log.view()["trips"], json!([]));
}

#[test]
fn a_large_trip_fits_in_one_event() {
    // 150 lines, each with every field filled in at a generous length.
    let bought: Vec<Value> = (0..150)
        .map(|n| {
            let scan = format!("{n:032x}");
            json!({"key": format!("line:organic unsweetened vanilla almond milk {n:03}"), "name": format!("Organic unsweetened vanilla almond milk {n:03}"),
                   "amount": "2 × 32 oz carton", "code": MILK, "scans": [scan], "instead": [scan], "cents": 1299})
        })
        .collect();
    let keys: Vec<&Value> = bought.iter().map(|b| &b["key"]).collect();
    let body = json!({"type": "clear_cart", "keys": keys, "store": "The Neighborhood Grocery Cooperative", "bought": bought});
    let size = body.to_string().len();
    assert!(size < 64_000, "{size} bytes");
    let mut log = Log::default();
    log.add(body);
    assert_eq!(log.view()["trips"][0]["bought"].as_array().unwrap().len(), 150);
}
