//! The shared shopping list: merging, hand edits, the cart, barcodes and prices.

use fondue_core::api::Engine;
use fondue_core::seed_events;
use serde_json::{json, Value};

fn run(e: &mut Engine, cmd: Value) -> Value {
    let out = e.call(&cmd.to_string());
    let out: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(out["ok"], true, "{cmd}: {out}");
    out["data"].clone()
}
fn engine() -> Engine {
    let mut e = Engine::default();
    run(&mut e, json!({"op": "load", "events": seed_events()}));
    e
}

fn list(events: &[Value]) -> Value {
    run(&mut engine(), json!({"op": "shopping", "events": events}))
}

fn row<'a>(l: &'a Value, name: &str) -> &'a Value {
    let found = l["rows"].as_array().unwrap().iter().find(|r| r["name"].as_str().unwrap().eq_ignore_ascii_case(name));
    found.unwrap_or_else(|| panic!("no row {name} in {l}"))
}

fn has(l: &Value, name: &str) -> bool {
    l["rows"].as_array().unwrap().iter().any(|r| r["name"].as_str().unwrap().eq_ignore_ascii_case(name))
}

fn recipe(id: &str, lines: &[(&str, &str, &str)]) -> Value {
    let lines: Vec<Value> = lines.iter().map(|(key, name, qty)| json!({"key": key, "name": name, "qty": qty, "times": 1.0})).collect();
    json!({"type": "recipe", "recipe": id, "name": id, "batches": 1.0, "lines": lines})
}

fn milk(id: &str, qty: &str) -> Value {
    recipe(id, &[("c:milk", "milk", qty)])
}

fn add(item: &str, name: &str) -> Value {
    json!({"type": "add", "item": item, "name": name})
}

#[test]
fn the_same_ingredient_from_two_recipes_is_one_row_summed_within_its_unit_family() {
    let l = list(&[milk("Soup", "1 cup"), milk("Sauce", "2 Tbsp")]);
    let m = row(&l, "milk");
    assert_eq!(m["amount"], "1 cup + 2 Tbsp");
    assert_eq!(m["needs"].as_array().unwrap().iter().map(|n| n["recipe"].as_str().unwrap()).collect::<Vec<_>>(), ["Soup", "Sauce"]);
    let l = list(&[milk("Soup", "1 cup"), milk("Sauce", "8 Tbsp")]);
    assert_eq!(row(&l, "milk")["amount"], "1½ cups");
}

#[test]
fn weight_and_volume_are_shown_side_by_side_never_converted() {
    let l = list(&[milk("Soup", "1 cup"), milk("Sauce", "4 oz")]);
    let m = row(&l, "milk");
    assert_eq!(m["amount"], "1 cup + 4 oz");
    assert_eq!(m["mixed"], true);
}

#[test]
fn a_real_recipe_contributes_its_lines_at_its_batches() {
    let mut e = engine();
    let c = run(&mut e, json!({"op": "contribution", "cook": "patrick", "recipe": "p:uncle-marks-sausage-balls", "batches": 2.0}));
    let mut ev = c.clone();
    ev["type"] = json!("recipe");
    let l = run(&mut e, json!({"op": "shopping", "events": [ev]}));
    assert_eq!(row(&l, "Hot pork sausage, Jimmy Dean")["amount"], "2 lb");
    assert_eq!(row(&l, "Extra-sharp cheddar, block")["buy"]["text"], "2 × 8 oz blocks");
    assert_eq!(l["recipes"][0]["name"], "Uncle Mark's Sausage Balls");
    let bisquick = l["rows"].as_array().unwrap().iter().find(|r| r["name"].as_str().unwrap().contains("Bisquick")).unwrap();
    assert_eq!(bisquick["amount"], "3½ cups");
}

#[test]
fn hand_added_items_merge_with_recipe_rows_of_the_same_name() {
    let eggs = recipe("Cake", &[("c:egg", "egg", "2")]);
    let l = list(&[eggs, add("m1", "3 eggs"), add("m2", "paper towels")]);
    assert_eq!(row(&l, "egg")["amount"], "5");
    assert_eq!(row(&l, "paper towels")["amount"], "");
    assert_eq!(l["rows"].as_array().unwrap().len(), 2);
}

#[test]
fn an_edited_amount_holds_until_the_recipes_change() {
    let edit = json!({"type": "edit", "key": "c:milk", "qty": "1 gallon", "was": "1 cup"});
    let l = list(&[milk("Soup", "1 cup"), edit.clone()]);
    assert_eq!(row(&l, "milk")["amount"], "1 gallon");
    assert_eq!(row(&l, "milk")["edited"], true);
    let l = list(&[milk("Soup", "1 cup"), edit, milk("Sauce", "1 cup")]);
    assert_eq!(row(&l, "milk")["amount"], "2 cups");
    assert!(row(&l, "milk")["note"].as_str().unwrap().contains("1 gallon"));
}

#[test]
fn a_removed_row_stays_off_until_the_recipe_is_added_again() {
    let soup = recipe("Soup", &[("c:milk", "milk", "1 cup"), ("c:salt", "salt", "1 tsp")]);
    let gone = json!({"type": "remove", "key": "c:salt"});
    let l = list(&[soup.clone(), gone.clone(), soup.clone()]);
    assert!(!has(&l, "salt"), "a change of batches does not bring it back");
    let mut again = soup.clone();
    again["again"] = json!(true);
    assert!(has(&list(&[soup.clone(), gone.clone(), again]), "salt"));
    assert!(has(&list(&[soup.clone(), gone, json!({"type": "drop_recipe", "recipe": "Soup"}), soup]), "salt"));
}

#[test]
fn a_row_comes_back_out_of_the_cart_when_more_is_needed() {
    let cart = json!({"type": "cart", "key": "c:milk", "had": "1 cup"});
    let l = list(&[milk("Soup", "1 cup"), cart.clone()]);
    assert_eq!(row(&l, "milk")["in_cart"], true);
    let l = list(&[milk("Soup", "1 cup"), cart.clone(), milk("Sauce", "1 cup")]);
    assert_eq!(row(&l, "milk")["in_cart"], false);
    assert_eq!(row(&l, "milk")["note"], "You have 1 cup in the cart; the list now needs 2 cups.");
    // The shopper saw 1 cup; another phone's addition arrived first. Still not enough.
    let l = list(&[milk("Soup", "1 cup"), milk("Sauce", "1 cup"), cart]);
    assert_eq!(row(&l, "milk")["in_cart"], false);
}

fn price(id: &str, code: Option<&str>, cents: u32, store: &str) -> Value {
    json!({"type": "price", "purchase": id, "key": "c:milk", "code": code, "cents": cents, "store": store})
}

#[test]
fn finishing_a_trip_clears_the_cart_and_remembers_the_price() {
    let cart = json!({"type": "cart", "key": "c:milk", "had": "1 cup"});
    let soup = recipe("Soup", &[("c:milk", "milk", "1 cup"), ("c:salt", "salt", "1 tsp")]);
    let trip = vec![soup.clone(), cart, price("p1", Some("96385074"), 399, "Aldi")];
    let l = list(&trip);
    assert_eq!(l["trip_cents"], 399);
    assert_eq!((row(&l, "milk")["paid"]["store"].as_str().unwrap(), row(&l, "milk")["paid"]["cents"].as_u64().unwrap()), ("Aldi", 399));
    let mut after = trip.clone();
    after.push(json!({"type": "clear_cart"}));
    let l = list(&after);
    assert!(!has(&l, "milk") && has(&l, "salt"));
    assert_eq!(l["trip_cents"], 0);
    let mut next_week = soup.clone();
    next_week["again"] = json!(true);
    after.push(next_week);
    let l = list(&after);
    assert_eq!(row(&l, "milk")["last_cents"], 399);
    assert!(row(&l, "milk")["paid"].is_null() && row(&l, "milk")["in_cart"] == false);
}

#[test]
fn a_price_taken_back_with_its_item_is_not_remembered_and_there_is_no_default_store() {
    assert_eq!(list(&[])["store"], "");
    let guessed = list(&[price("p0", None, 399, "Costco")]);
    assert_eq!((&guessed["store"], &guessed["stores"]), (&json!(""), &json!([])), "the store an older page stamped on a price is not offered");
    let l = list(&[milk("Soup", "1 cup"), price("p1", None, 399, "Costco"), json!({"type": "uncart", "key": "c:milk"})]);
    assert!(row(&l, "milk")["last_cents"].is_null());
    // The same purchase id corrects a price.
    let l = list(&[milk("Soup", "1 cup"), price("p1", None, 399, "Costco"), price("p1", None, 449, "Costco")]);
    assert_eq!(row(&l, "milk")["last_cents"], 449);
}

fn scanned(e: &mut Engine, events: &[Value], code: &str, name: &str) -> Value {
    let scans = json!([{"type": "product", "code": code, "at": 1, "source": "manual", "name": name}]);
    run(e, json!({"op": "shopping", "events": events, "code": code, "scans": scans}))["scanned"].clone()
}

#[test]
fn a_barcode_is_offered_by_name_once_and_known_after_it_is_taught() {
    let mut e = engine();
    let code = "3017620422003";
    let events = vec![milk("Soup", "1 cup"), recipe("Balls", &[("i:bisquick", "Bisquick baking mix", "1 cup")])];
    let s = scanned(&mut e, &events, code, "Bisquick");
    assert!(s["linked"].is_null());
    assert_eq!(s["candidates"][0]["key"], "i:bisquick");
    let mut taught = events.clone();
    taught.push(json!({"type": "link", "code": code, "key": "i:bisquick"}));
    let s = scanned(&mut e, &taught, code, "Something else entirely");
    assert_eq!(s["linked"], "i:bisquick");
    let s = scanned(&mut e, &[milk("Soup", "1 cup"), json!({"type": "link", "code": code, "key": "i:bisquick"})], code, "Bisquick");
    assert_eq!(s["known_elsewhere"], true);
    taught.push(json!({"type": "link", "code": code, "key": null}));
    assert!(scanned(&mut e, &taught, code, "Bisquick")["linked"].is_null());
}

#[test]
fn events_this_build_does_not_know_are_passed_over() {
    let l = list(&[json!({"type": "from_the_future"}), json!(7), milk("Soup", "1 cup"), json!({"type": "cart", "key": "c:gone", "had": ""})]);
    assert_eq!(l["rows"].as_array().unwrap().len(), 1);
}

#[test]
fn an_everyday_name_joins_a_row_only_when_one_row_goes_by_it() {
    let line = |key: &str, name: &str, general: &str| json!({"key": key, "name": name, "also": [general], "qty": "1 cup", "times": 1.0});
    let soup = json!({"type": "recipe", "recipe": "Soup", "name": "Soup", "batches": 1.0, "lines": [line("i:milk-whole", "Whole milk", "milk")]});
    let l = list(&[soup.clone(), add("m1", "1 cup milk")]);
    assert_eq!(row(&l, "Whole milk")["amount"], "2 cups");
    assert_eq!(l["rows"].as_array().unwrap().len(), 1);
    let two = json!({"type": "recipe", "recipe": "Balls", "name": "Balls", "batches": 1.0, "lines": [line("i:a", "Sharp cheddar, block", "cheddar"), line("i:b", "Extra-sharp cheddar, block", "cheddar")]});
    let l = list(&[two, add("m2", "cheddar")]);
    assert_eq!(l["rows"].as_array().unwrap().len(), 3, "which cheddar was meant is not guessed");
}

#[test]
fn a_typed_word_finds_the_product_a_recipe_picked() {
    let mut e = engine();
    let mut mac = run(&mut e, json!({"op": "contribution", "cook": "patrick", "recipe": "p:mac-and-cheese-nana", "batches": 1.0}));
    mac["type"] = json!("recipe");
    let l = run(&mut e, json!({"op": "shopping", "events": [mac, add("m1", "1 cup milk")]}));
    assert_eq!(row(&l, "Whole milk")["amount"], "3 cups");
    assert!(!has(&l, "milk"));
}
