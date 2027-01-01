//! Regressions for the faults found reviewing the shared shopping list: something
//! leaves the cart, or lands in it, without anyone asking.

use fondue_core::api::Engine;
use fondue_core::seed_events;
use serde_json::{json, Value};

fn list(events: &[Value]) -> Value {
    let mut e = Engine::default();
    e.call(&json!({"op": "load", "events": seed_events()}).to_string());
    let out: Value = serde_json::from_str(&e.call(&json!({"op": "shopping", "events": events}).to_string())).unwrap();
    assert_eq!(out["ok"], true, "{out}");
    out["data"].clone()
}

fn row<'a>(l: &'a Value, name: &str) -> &'a Value {
    let found = l["rows"].as_array().unwrap().iter().find(|r| r["name"].as_str().unwrap().eq_ignore_ascii_case(name));
    found.unwrap_or_else(|| panic!("no row {name} in {l}"))
}

fn recipe(id: &str, key: &str, name: &str) -> Value {
    json!({"type": "recipe", "recipe": id, "name": id, "batches": 1.0, "again": true,
           "lines": [{"key": key, "name": name, "qty": "", "role": "milk", "times": 1.0}]})
}

#[test]
fn adding_a_recipe_keeps_a_hand_added_item_in_the_cart() {
    let l = list(&[
        json!({"type": "add", "item": "a1", "name": "milk"}),
        json!({"type": "cart", "key": "line:milk", "had": ""}),
        // The recipe knows milk by its own key, so the row takes that key from now on.
        recipe("Soup", "c:milk", "milk"),
    ]);
    let milk = row(&l, "milk");
    assert_eq!(milk["key"], "c:milk");
    let carted = milk["in_cart"] == true || milk["note"].as_str().is_some_and(|n| n.contains("in the cart"));
    assert!(carted, "the cart mark was lost: {milk}");
}

#[test]
fn a_cart_event_for_a_deleted_row_does_not_tick_it_when_it_is_added_again() {
    let l = list(&[
        json!({"type": "add", "item": "a1", "name": "eggs"}),
        json!({"type": "remove", "key": "line:egg"}),
        // Another phone, which had not seen the delete yet.
        json!({"type": "cart", "key": "line:egg", "had": ""}),
        json!({"type": "add", "item": "a2", "name": "eggs"}),
    ]);
    assert_eq!(row(&l, "eggs")["in_cart"], false);
}
