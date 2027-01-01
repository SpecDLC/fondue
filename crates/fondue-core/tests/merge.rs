//! Undo and retract name events by id, so two phones' logs merge the same way
//! whatever order their events arrive in.

use fondue_core::api::Engine;
use fondue_core::seed_events;
use serde_json::{json, Value};

const BECHAMEL: &str = "p:bechamel-nana";

fn run(e: &mut Engine, cmd: Value) -> Value {
    serde_json::from_str(&e.call(&cmd.to_string())).unwrap()
}
fn ok(e: &mut Engine, cmd: Value) -> Value {
    let r = run(e, cmd);
    assert_eq!(r["ok"], true, "{r}");
    r["data"].clone()
}
fn seed() -> Value {
    serde_json::to_value(seed_events()).unwrap()
}
fn engine() -> Engine {
    let mut e = Engine::default();
    ok(&mut e, json!({"op": "load", "events": seed()}));
    e
}

/// One phone: its engine, and the envelopes it has made, as it would send them.
struct Phone {
    engine: Engine,
    sent: Vec<Value>,
    name: &'static str,
    ts: u64,
}

impl Phone {
    fn new(name: &'static str) -> Phone {
        Phone { engine: engine(), sent: vec![], name, ts: 1000 }
    }
    /// Make an event here, stamped `ts`, and return its id.
    fn at(&mut self, ts: u64, mut event: Value) -> String {
        self.ts = ts;
        let id = format!("{}-{:06}-{}", self.name, self.sent.len(), ts);
        event["id"] = json!(&id);
        let r = ok(&mut self.engine, json!({"op": "append", "event": event}));
        let mut body = r["event"].clone();
        body.as_object_mut().unwrap().remove("id");
        self.sent.push(json!({"id": id, "ts": ts, "body": body}));
        id
    }
    fn add(&mut self, event: Value) -> String {
        self.at(self.ts + 1, event)
    }
}

fn merged(events: &[Value]) -> (Engine, Value) {
    let mut e = Engine::default();
    let r = ok(&mut e, json!({"op": "merge", "seed": seed(), "events": events}));
    (e, r)
}
fn rating(cook: &str, stars: u8) -> Value {
    json!({"type": "cook_log", "cook": cook, "node": BECHAMEL, "rev": "^", "rating": stars})
}
fn pantry(node: Value) -> Value {
    json!({"type": "pref", "cook": "patrick", "set": {"op": "pantry", "concept": "c:butter", "node": node}})
}
fn outcomes(e: &mut Engine) -> u64 {
    ok(e, json!({"op": "view", "root": BECHAMEL, "cook": "patrick"}))["tree"]["outcome_n"].as_u64().unwrap()
}
fn butter(e: &mut Engine) -> Value {
    ok(e, json!({"op": "profile", "cook": "patrick"}))["pantry"]["c:butter"].clone()
}
fn state(e: &mut Engine) -> Value {
    json!([ok(e, json!({"op": "events"})), butter(e), outcomes(e)])
}

/// Every arrival order worth trying: as made, reversed, each phone first, duplicated, interleaved.
fn orders(a: &[Value], b: &[Value]) -> Vec<Vec<Value>> {
    let one: Vec<Value> = a.iter().chain(b).cloned().collect();
    let two: Vec<Value> = b.iter().chain(a).cloned().collect();
    let back: Vec<Value> = one.iter().rev().cloned().collect();
    let twice: Vec<Value> = one.iter().chain(&two).cloned().collect();
    let mut mixed = one.clone();
    mixed.sort_by_key(|e| e["id"].as_str().unwrap().chars().rev().collect::<String>());
    vec![one, two, back, twice, mixed]
}

#[test]
fn a_retract_names_the_rating_it_takes_back_even_after_a_merge_moves_it() {
    let (mut a, mut b) = (Phone::new("phone-a"), Phone::new("phone-b"));
    let before = outcomes(&mut a.engine);
    // Both phones rate at the same log position; B's rating sorts first.
    let mine = a.at(2000, rating("patrick", 5));
    b.at(1500, rating("nicole", 2));
    a.at(2100, json!({"type": "retract", "retracts": mine, "by": "patrick"}));
    let (mut both, r) = merged(&[a.sent, b.sent].concat());
    assert_eq!(r["skipped"], json!([]));
    assert_eq!(outcomes(&mut both), before + 1);
    let log = ok(&mut both, json!({"op": "events"}));
    let left: Vec<&str> = log.as_array().unwrap().iter().filter(|e| e["type"] == "cook_log").map(|e| e["cook"].as_str().unwrap()).collect();
    assert_eq!(left[left.len() - 2..], ["nicole", "patrick"], "the log keeps both ratings (after the seed's); the retract removes Patrick's from the view");
}

#[test]
fn an_undo_names_its_edit_and_reverses_only_that_edit() {
    let (mut a, mut b) = (Phone::new("phone-a"), Phone::new("phone-b"));
    let was = butter(&mut a.engine);
    // B's rating edit lands between A's events in the merged log.
    b.at(1001, rating("nicole", 4));
    a.at(1000, pantry(json!("i:butter-salted")));
    let edit = a.at(1002, json!({"type": "edit", "by": "patrick", "text": "Set butter", "undo": [pantry(was.clone())]}));
    a.at(3000, json!({"type": "undo", "undoes": edit, "by": "patrick"}));
    for order in orders(&a.sent, &b.sent) {
        let (mut m, r) = merged(&order);
        assert_eq!(r["skipped"], json!([]), "{r}");
        assert_eq!(butter(&mut m), was);
        let edits = ok(&mut m, json!({"op": "edits"}));
        assert_eq!((&edits[0]["id"], &edits[0]["undone"]), (&json!(edit), &json!(true)));
    }
}

#[test]
fn two_phones_converge_whatever_order_their_events_arrive_in() {
    let (mut a, mut b) = (Phone::new("phone-a"), Phone::new("phone-b"));
    a.add(pantry(json!("i:butter-salted")));
    b.add(pantry(json!("i:butter-unsalted")));
    let r1 = a.add(rating("patrick", 5));
    b.add(rating("nicole", 3));
    a.add(json!({"type": "retract", "retracts": r1, "by": "patrick"}));
    b.add(json!({"type": "shop", "cook": "patrick", "list": [{"recipe": BECHAMEL, "batches": 2.0}]}));
    a.add(json!({"type": "session", "cook": "patrick", "session": {"recipe": BECHAMEL, "active": true, "step": 2}}));
    let all = orders(&a.sent, &b.sent);
    let (mut first, r) = merged(&all[0]);
    assert_eq!(r["skipped"], json!([]), "{r}");
    let want = state(&mut first);
    for order in &all[1..] {
        let (mut m, _) = merged(order);
        assert_eq!(state(&mut m), want);
    }
}

#[test]
fn concurrent_takes_backs_of_one_event_apply_once_and_every_phone_skips_the_same_one() {
    let mut a = Phone::new("phone-a");
    let rated = a.add(rating("patrick", 5));
    let mut b = Phone::new("phone-b");
    // B has synced A's rating, and both take it back while apart.
    let mut event = a.sent[0]["body"].clone();
    event["id"] = json!(&rated);
    ok(&mut b.engine, json!({"op": "append", "event": event}));
    a.at(5000, json!({"type": "retract", "retracts": &rated, "by": "patrick"}));
    let lost = b.at(5001, json!({"type": "retract", "retracts": &rated, "by": "nicole"}));
    for order in orders(&a.sent, &b.sent) {
        let (mut m, r) = merged(&order);
        assert_eq!(r["skipped"], json!([lost]), "{r}");
        assert_eq!(outcomes(&mut m), outcomes(&mut engine()));
    }
}

#[test]
fn an_undo_stamped_before_its_edit_waits_for_it() {
    let mut a = Phone::new("phone-a");
    let was = butter(&mut a.engine);
    a.at(9000, pantry(json!("i:butter-salted")));
    let edit = a.at(9001, json!({"type": "edit", "by": "patrick", "text": "Set butter", "undo": [pantry(was.clone())]}));
    // A phone with a slow clock undoes it.
    a.at(10, json!({"type": "undo", "undoes": edit, "by": "patrick"}));
    let (mut m, r) = merged(&a.sent);
    assert_eq!(r["skipped"], json!([]), "{r}");
    assert_eq!(butter(&mut m), was);
}

#[test]
fn an_undo_survives_a_log_whose_numbers_passed_through_javascript() {
    let mut a = Phone::new("phone-a");
    let shop = |batches: Value| json!({"type": "shop", "cook": "patrick", "list": [{"recipe": BECHAMEL, "batches": batches}]});
    a.add(shop(json!(2.0)));
    a.add(shop(json!(3.0)));
    // The edit as a browser would send it back: 2.0 has become 2.
    let edit = a.add(json!({"type": "edit", "by": "patrick", "text": "Three batches", "undo": [shop(json!(2))], "after": [[{"recipe": BECHAMEL, "batches": 3}]]}));
    a.add(json!({"type": "undo", "undoes": edit, "by": "patrick"}));
    let (mut m, r) = merged(&a.sent);
    assert_eq!(r["skipped"], json!([]), "{r}");
    assert_eq!(ok(&mut m, json!({"op": "shop", "cook": "patrick"}))[0]["batches"], 2.0);
}

#[test]
fn the_same_event_twice_is_applied_once() {
    let mut e = engine();
    let mut event = rating("patrick", 5);
    event["id"] = json!("phone-a-000001");
    let first = ok(&mut e, json!({"op": "append", "event": event.clone()}));
    let again = ok(&mut e, json!({"op": "append", "event": event}));
    assert_eq!(again["duplicate"], true);
    assert_eq!(again["seq"], first["seq"]);
    assert_eq!(outcomes(&mut e), outcomes(&mut engine()) + 1);
}

#[test]
fn a_log_saved_with_positions_loads_with_its_undo_and_retract_intact() {
    let mut e = engine();
    let mut log = ok(&mut e, json!({"op": "events"})).as_array().unwrap().clone();
    log.iter_mut().for_each(|ev| { ev.as_object_mut().unwrap().remove("id"); });
    let n = log.len();
    let was = butter(&mut e);
    log.push(rating("patrick", 5));
    log.push(json!({"type": "edit", "by": "patrick", "text": "Logged 5", "undo": [{"type": "retract", "seq": n, "by": "patrick"}], "after": [true]}));
    log.push(json!({"type": "undo", "undoes": n + 1, "by": "patrick"}));
    log.push(rating("patrick", 4));
    log.push(json!({"type": "retract", "seq": n + 3, "by": "patrick"}));
    let mut old = Engine::default();
    ok(&mut old, json!({"op": "load", "events": log}));
    assert_eq!(outcomes(&mut old), outcomes(&mut engine()));
    assert_eq!(butter(&mut old), was);
    let saved = ok(&mut old, json!({"op": "events"}));
    assert!(saved[n + 2]["undoes"].is_string() && saved[n + 4]["retracts"].is_string(), "{saved}");
}

#[test]
fn a_reset_drops_earlier_recipe_events_until_it_is_taken_back() {
    let mut a = Phone::new("phone-a");
    let was = butter(&mut a.engine);
    a.add(pantry(json!("i:butter-salted")));
    let mut events = a.sent.clone();
    events.push(json!({"id": "reset-00000001", "ts": 5000, "body": {"type": "reset"}}));
    assert_eq!(butter(&mut merged(&events).0), was);
    events.push(json!({"id": "unreset-000001", "ts": 6000, "body": {"type": "unreset", "reset": "reset-00000001"}}));
    assert_eq!(butter(&mut merged(&events).0), json!("i:butter-salted"));
}
