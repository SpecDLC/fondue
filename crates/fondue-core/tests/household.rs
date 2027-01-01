//! What a household sees, folded from every phone's events: the grocery list,
//! the trip's scans, receipt corrections and feature flags.

use fondue_core::api::Engine;
use fondue_core::seed_events;
use serde_json::{json, Value};

const BALLS: &str = "p:uncle-marks-sausage-balls";
const MILK: &str = "0036000291452";
const NUTELLA: &str = "3017620422003";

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
    ok(&mut e, json!({"op": "load", "events": serde_json::to_value(seed_events()).unwrap()}));
    e
}

/// A household log: each event stamped one millisecond after the last.
#[derive(Default)]
struct Log(Vec<Value>);

impl Log {
    fn add(&mut self, body: Value) -> String {
        let n = self.0.len();
        let id = format!("event-{n:06}");
        self.0.push(json!({"id": &id, "ts": 1000 + n, "body": body}));
        id
    }
    fn view(&self) -> Value {
        view(&mut engine(), &self.0)
    }
}

fn view(e: &mut Engine, events: &[Value]) -> Value {
    ok(e, json!({"op": "household", "cook": "patrick", "events": events}))
}
fn item(id: &str, name: &str) -> Value {
    json!({"type": "add", "item": id, "name": name})
}
fn find<'a>(view: &'a Value, name: &str) -> Option<&'a Value> {
    view["list"]["rows"].as_array().unwrap().iter().find(|r| r["name"].as_str().unwrap().eq_ignore_ascii_case(name))
}
fn row<'a>(view: &'a Value, name: &str) -> &'a Value {
    find(view, name).unwrap_or_else(|| panic!("no row {name}: {}", view["list"]["rows"]))
}
fn scan(code: &str) -> Value {
    json!({"type": "scan", "code": code, "at": 1})
}
fn cart(key: &str, scan: Option<&str>) -> Value {
    json!({"type": "cart", "key": key, "had": "", "scan": scan})
}
fn void(scan: &str) -> Value {
    json!({"type": "void", "scan": scan, "at": 2})
}

#[test]
fn removing_a_duplicate_scan_leaves_the_item_in_the_cart() {
    let mut log = Log::default();
    log.add(item("m1", "milk"));
    // Phone A scans the milk and it goes in the cart; phone B scans it again.
    let first = log.add(scan(MILK));
    log.add(cart("line:milk", Some(&first)));
    let again = log.add(scan(MILK));
    log.add(cart("line:milk", Some(&again)));
    let mut removed_again = Log(log.0.clone());
    removed_again.add(void(&again));
    assert_eq!(row(&removed_again.view(), "milk")["in_cart"], true, "the first scan still holds it");
    let mut removed_first = Log(log.0.clone());
    removed_first.add(void(&first));
    assert_eq!(row(&removed_first.view(), "milk")["in_cart"], true, "the second scan still holds it");
    removed_first.add(void(&again));
    assert_eq!(row(&removed_first.view(), "milk")["in_cart"], false, "nothing holds it now");
}

#[test]
fn voiding_a_scan_does_not_undo_a_tick_made_by_hand() {
    let mut log = Log::default();
    log.add(item("m1", "milk"));
    log.add(cart("line:milk", None));
    let s = log.add(scan(MILK));
    log.add(cart("line:milk", Some(&s)));
    log.add(void(&s));
    assert_eq!(row(&log.view(), "milk")["in_cart"], true);
    log.add(json!({"type": "uncart", "key": "line:milk"}));
    assert_eq!(row(&log.view(), "milk")["in_cart"], false, "unticking is the person's own action");
}

#[test]
fn a_redelivered_scan_changes_nothing_and_a_second_scan_is_its_own() {
    let mut log = Log::default();
    let s = log.add(scan(MILK));
    let once = log.view();
    log.0.push(log.0[0].clone());
    assert_eq!(log.view()["scans"], once["scans"]);
    log.add(scan(MILK));
    let history = log.view()["scans"]["history"].as_array().unwrap().clone();
    assert_eq!(history.len(), 2);
    assert_eq!(history[1]["scan"], json!(s));
}

#[test]
fn finishing_a_trip_clears_only_what_the_shopper_was_looking_at() {
    let mut log = Log::default();
    log.add(item("m1", "milk"));
    log.add(item("e1", "eggs"));
    log.add(cart("line:milk", None));
    log.add(cart("line:egg", None));
    // "Yes, clear 1 bought" was shown before the eggs, ticked on another phone, had arrived.
    log.add(json!({"type": "clear_cart", "keys": ["line:milk"]}));
    let v = log.view();
    assert!(find(&v, "milk").is_none());
    assert_eq!(row(&v, "eggs")["in_cart"], true);
}

#[test]
fn a_removed_row_can_be_put_back() {
    let mut log = Log::default();
    log.add(json!({"type": "add", "item": "t1", "name": "Flowers", "store": "Trader Joe's", "match": ["tulips"]}));
    log.add(json!({"type": "remove", "key": "line:flower"}));
    let v = log.view();
    assert!(find(&v, "Flowers").is_none());
    assert_eq!(v["list"]["removed"][0]["name"], "Flowers");
    assert_eq!(v["list"]["removed"][0]["store"], "Trader Joe's");
    log.add(json!({"type": "restore", "key": "line:flower"}));
    let v = log.view();
    assert_eq!(row(&v, "Flowers")["store"], "Trader Joe's");
    assert_eq!(v["list"]["removed"], json!([]));
    // Importing the same list again does not bring a removed item back.
    log.add(json!({"type": "remove", "key": "line:flower"}));
    log.add(json!({"type": "add", "item": "t1", "name": "Flowers", "store": "Trader Joe's"}));
    assert!(find(&log.view(), "Flowers").is_none());
}

#[test]
fn a_scan_is_offered_to_a_row_by_its_match_words_but_not_across_colours() {
    let mut log = Log::default();
    log.add(json!({"type": "add", "item": "t1", "name": "Wine: sparkling", "match": ["prosecco"]}));
    log.add(item("p1", "Green bell pepper"));
    log.add(scan(NUTELLA));
    log.add(json!({"type": "product", "code": NUTELLA, "at": 1, "source": "manual", "name": "Prosecco"}));
    let matches = log.view()["scans"]["history"][0]["matches"].clone();
    let with_words = ok(&mut engine(), json!({"op": "household", "cook": "patrick", "events": log.0, "code": NUTELLA}));
    assert_eq!(with_words["list"]["scanned"]["candidates"][0]["name"], "Wine: sparkling", "{matches}");
    let mut red = Log::default();
    red.add(item("p1", "Green bell pepper"));
    red.add(scan("4088"));
    red.add(json!({"type": "product", "code": "4088", "at": 1, "source": "plu", "name": "Red bell pepper"}));
    assert_eq!(red.view()["scans"]["history"][0]["matches"], json!([]));
}

#[test]
fn recipes_on_the_list_show_up_and_a_re_added_one_brings_its_rows_back() {
    let mut e = engine();
    let mut log = Log::default();
    let shop = |batches: f64| json!({"type": "shop", "cook": "patrick", "list": [{"recipe": BALLS, "batches": batches}]});
    ok(&mut e, json!({"op": "append", "event": shop(1.0)}));
    log.add(shop(1.0));
    let v = view(&mut e, &log.0);
    let key = v["list"]["rows"][0]["key"].as_str().unwrap().to_string();
    let n = v["list"]["rows"].as_array().unwrap().len();
    assert!(n > 2);
    log.add(cart(&key, None));
    log.0.last_mut().unwrap()["body"]["had"] = v["list"]["rows"][0]["amount"].clone();
    assert_eq!(view(&mut e, &log.0)["list"]["rows"][0]["in_cart"], true);
    log.add(json!({"type": "remove", "key": key}));
    assert_eq!(view(&mut e, &log.0)["list"]["rows"].as_array().unwrap().len(), n - 1);
    ok(&mut e, json!({"op": "append", "event": shop(2.0)}));
    log.add(shop(2.0));
    assert_eq!(view(&mut e, &log.0)["list"]["rows"].as_array().unwrap().len(), n);
}

#[test]
fn flags_follow_the_household_and_their_dependencies() {
    let on = |v: &Value, id: &str| v["flags"].as_array().unwrap().iter().find(|f| f["id"] == id).unwrap().clone();
    let mut log = Log::default();
    let v = log.view();
    assert_eq!(on(&v, "scanner")["on"], true);
    assert_eq!(on(&v, "pantry")["on"], false);
    assert_eq!(on(&v, "pantry")["compiled_in"], false);
    log.add(json!({"type": "feature_disabled", "flag": "trip"}));
    let v = log.view();
    assert_eq!(on(&v, "trip")["on"], false);
    assert_eq!(on(&v, "scanner")["on"], false);
    assert_eq!(on(&v, "scanner")["blocked_by"], "trip");
    assert_eq!(on(&v, "catch_up")["on"], false);
    assert_eq!(on(&v, "shopping_list")["on"], true);
    // Switched back on, the household's other choices are as they were.
    log.add(json!({"type": "feature_disabled", "flag": "history"}));
    log.add(json!({"type": "feature_enabled", "flag": "trip"}));
    // A flag only a newer build knows, and one this build leaves out, change nothing.
    log.add(json!({"type": "feature_enabled", "flag": "teleport"}));
    log.add(json!({"type": "feature_enabled", "flag": "pantry"}));
    let v = log.view();
    assert_eq!(on(&v, "scanner")["on"], true);
    assert_eq!(on(&v, "history")["on"], false);
    assert_eq!(on(&v, "receipts")["on"], false);
    assert_eq!(on(&v, "pantry")["on"], false);
}

#[test]
fn a_later_receipt_event_replaces_the_one_it_corrects() {
    let price = |id: &str, dollars: f64, corrects: Option<&str>| {
        json!({"type": "receipt", "event": {"id": id, "type": "PriceRecorded", "corrects": corrects, "ref": {}, "data": {"price": dollars}}})
    };
    let mut log = Log::default();
    log.add(price("tj-01", 3.49, None));
    log.add(price("tj-02", 4.00, None));
    log.add(price("tj-03", 3.99, Some("tj-01")));
    log.add(json!({"type": "receipt", "event": {"id": "tj-04", "type": "Retracted", "corrects": "tj-02"}}));
    let receipts = log.view()["receipts"].clone();
    assert_eq!(receipts.as_array().unwrap().len(), 1);
    assert_eq!(receipts[0]["id"], "tj-03");
}

#[test]
fn two_phones_see_the_same_household_whatever_order_events_arrive_in() {
    let (mut a, mut b) = (vec![], vec![]);
    let env = |id: &str, ts: u64, body: Value| json!({"id": id, "ts": ts, "body": body});
    a.push(env("a-000001", 10, item("m1", "milk")));
    b.push(env("b-000001", 11, item("e1", "eggs")));
    a.push(env("a-000002", 12, scan(MILK)));
    a.push(env("a-000003", 13, cart("line:milk", Some("a-000002"))));
    b.push(env("b-000002", 13, cart("line:egg", None)));
    b.push(env("b-000003", 14, json!({"type": "feature_disabled", "flag": "catch_up"})));
    a.push(env("a-000004", 15, json!({"type": "price", "purchase": "a-000002", "key": "line:milk", "cents": 349, "store": "Central Market"})));
    let forward: Vec<Value> = a.iter().chain(&b).cloned().collect();
    let backward: Vec<Value> = forward.iter().rev().cloned().collect();
    let v = view(&mut engine(), &forward);
    assert_eq!(v, view(&mut engine(), &backward));
    assert_eq!(v["skipped"], json!([]));
    assert_eq!(v["list"]["trip_cents"], 349);
}

#[test]
fn an_unreadable_event_is_named_and_the_rest_still_count() {
    let mut log = Log::default();
    log.add(item("m1", "milk"));
    let bad = log.add(json!({"type": "scan", "code": "123", "at": 1}));
    let orphan = log.add(void("no-such-scan"));
    let v = log.view();
    assert_eq!(v["skipped"], json!([bad, orphan]));
    assert!(find(&v, "milk").is_some());
}

#[test]
fn the_list_edit_and_the_recipe_edit_are_not_mistaken_for_each_other() {
    let env = |id: &str, ts: u64, body: Value| json!({"id": id, "ts": ts, "body": body});
    let events = vec![
        env("list-0001", 1, item("m1", "milk")),
        env("list-0002", 2, json!({"type": "edit", "key": "line:milk", "qty": "2 cartons", "was": ""})),
        env("recipe-001", 3, json!({"type": "edit", "by": "agent", "text": "Noted.", "undo": []})),
    ];
    let merged = ok(&mut engine(), json!({"op": "merge", "seed": seed_events(), "events": events}));
    assert_eq!(merged["skipped"], json!([]));
    assert_eq!(merged["applied"], 1);
    let v = view(&mut engine(), &events);
    assert_eq!(v["skipped"], json!([]));
    assert_eq!(row(&v, "milk")["edited"], true);
}
