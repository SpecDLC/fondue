//! The grocery list (FONDUE-SITE-13): ingredients are summed within one kind of
//! measure, picks and variations are applied, and what is on the list lives in the
//! log like everything else.

use fondue_core::api::Engine;
use fondue_core::seed_events;
use serde_json::{json, Value};

const BALLS: &str = "p:uncle-marks-sausage-balls";
const MAC: &str = "p:mac-and-cheese-nana";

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
fn line(recipe: &str, batches: f64) -> Value {
    json!({"recipe": recipe, "batches": batches})
}
fn list(e: &mut Engine, lines: &[Value]) -> Value {
    ok(e, json!({"op": "grocery", "cook": "patrick", "list": lines}))
}
fn item<'a>(g: &'a Value, key: &str) -> &'a Value {
    find(g, key).unwrap_or_else(|| panic!("no {key} in {}", keys(g).join(", ")))
}
fn find<'a>(g: &'a Value, key: &str) -> Option<&'a Value> {
    g["items"].as_array().unwrap().iter().find(|i| i["key"] == key)
}
fn keys(g: &Value) -> Vec<String> {
    g["items"].as_array().unwrap().iter().map(|i| i["key"].as_str().unwrap().to_string()).collect()
}
fn amount(g: &Value, key: &str) -> String {
    item(g, key)["amount"].as_str().unwrap().to_string()
}
fn pref(e: &mut Engine, set: Value) {
    ok(e, json!({"op": "append", "event": {"type": "pref", "cook": "patrick", "set": set}}));
}

/// Import one recipe whose lines all use one ingredient, in these amounts.
fn amounts_of(e: &mut Engine, id: &str, qtys: &[&str]) -> Value {
    let slots: Vec<Value> = qtys.iter().enumerate().map(|(i, q)| json!({"id": format!("s{i}"), "role": "test", "concept": "c:test-thing", "qty": q, "bind": "i:test-thing"})).collect();
    let recipe = json!({"id": id, "title": id, "slots": slots, "steps": [{"verb": "MIX", "text": "Mix.", "mins": 1, "attend": false, "uses": [], "cue": ""}]});
    ok(e, json!({"op": "import", "recipe": recipe, "cook": "t"}));
    let g = list(e, &[line(&format!("p:{id}"), 1.0)]);
    item(&g, "i:test-thing").clone()
}

#[test]
fn sausage_balls_shop_as_two_blocks_of_cheese_with_half_the_sharp_one_used() {
    let g = list(&mut engine(), &[line(BALLS, 1.0)]);
    assert_eq!(keys(&g), ["i:bisquick", "i:cheddar-extra-sharp-block", "i:jimmy-dean-hot", "i:cheddar-block"], "sorted by name");
    assert_eq!(amount(&g, "i:bisquick"), "1¾ cups");
    assert_eq!(amount(&g, "i:jimmy-dean-hot"), "1 lb");
    let extra = item(&g, "i:cheddar-extra-sharp-block");
    assert_eq!(extra["buy"], json!({"text": "1 × 8 oz block", "note": "uses the whole block"}));
    let sharp = item(&g, "i:cheddar-block");
    assert_eq!(sharp["amount"], "4 oz");
    assert_eq!(sharp["buy"], json!({"text": "1 × 8 oz block", "note": "uses half of the block (4 oz)"}));
    assert!(sharp["uses"][0]["role"].as_str().unwrap().contains("hand-grated"));
    assert_eq!(g["recipes"][0]["yields"], "48 sausage balls");
    assert!(g["recipes"][0]["sources"][0].as_str().unwrap().contains("https://youtu.be/gGaX8IHLVyk"), "{}", g["recipes"][0]);
}

#[test]
fn batches_scale_every_amount_and_the_blocks_to_buy() {
    let g = list(&mut engine(), &[line(BALLS, 2.0)]);
    assert_eq!(amount(&g, "i:bisquick"), "3½ cups");
    assert_eq!(amount(&g, "i:jimmy-dean-hot"), "2 lb");
    assert_eq!(item(&g, "i:cheddar-extra-sharp-block")["buy"], json!({"text": "2 × 8 oz blocks", "note": "uses all the blocks"}));
    assert_eq!(item(&g, "i:cheddar-block")["buy"], json!({"text": "1 × 8 oz block", "note": "uses the whole block"}));
    let half = list(&mut engine(), &[line(BALLS, 0.5)]);
    assert_eq!(amount(&half, "i:bisquick"), "¾ cup + 2 Tbsp");
    assert_eq!(amount(&half, "i:jimmy-dean-hot"), "8 oz");
}

#[test]
fn two_recipes_add_the_ingredient_they_share() {
    let g = list(&mut engine(), &[line(BALLS, 1.0), line(MAC, 1.0)]);
    let sharp = item(&g, "i:cheddar-block");
    assert_eq!(sharp["amount"], "12 oz");
    assert_eq!(sharp["buy"], json!({"text": "2 × 8 oz blocks", "note": "uses 12 oz; 4 oz left over"}));
    assert_eq!(sharp["uses"].as_array().unwrap().len(), 2);
}

#[test]
fn a_building_block_is_shopped_by_its_ingredients_and_picks_apply() {
    let mut e = engine();
    let g = list(&mut e, &[line(MAC, 1.0)]);
    assert!(find(&g, "p:bechamel-nana").is_none() && find(&g, "c:bechamel").is_none(), "{:?}", keys(&g));
    assert_eq!(amount(&g, "i:milk-whole"), "2 cups");
    assert_eq!(amount(&g, "i:butter-unsalted"), "3 Tbsp");
    assert_eq!(amount(&g, "i:onion-yellow"), "¼");
    assert_eq!(amount(&g, "i:nutmeg"), "pinch");
    // Picking another béchamel changes the list; so does a pantry habit.
    pref(&mut e, json!({"op": "choose", "key": format!("{MAC}/sauce"), "node": "p:bechamel-olive-oil"}));
    let g = list(&mut e, &[line(MAC, 1.0)]);
    assert_eq!(amount(&g, "i:olive-oil-ev"), "4 Tbsp");
    assert!(find(&g, "i:onion-yellow").is_none());
}

#[test]
fn a_variation_drops_its_ingredients_and_says_what_it_added() {
    let mut e = engine();
    assert!(find(&list(&mut e, &[line(MAC, 1.0)]), "i:salt-kosher").is_some());
    pref(&mut e, json!({"op": "pantry", "concept": "c:butter", "node": "i:butter-salted"}));
    let g = list(&mut e, &[line(MAC, 1.0)]);
    assert!(find(&g, "i:salt-kosher").is_none(), "salted butter drops the added salt: {:?}", keys(&g));
    assert!(g["recipes"][0]["variations"][0].as_str().unwrap().contains("Salted butter"));

    pref(&mut e, json!({"op": "pantry", "concept": "c:melting-cheese", "node": "i:velveeta"}));
    let g = list(&mut e, &[line(MAC, 1.0)]);
    assert!(find(&g, "i:milk-whole").is_none(), "the béchamel drops out");
    assert_eq!(amount(&g, "i:velveeta"), "8 oz");
    // The variation's own step needs milk, which no ingredient line carries: the list has to say so.
    let added = g["recipes"][0]["added_steps"].to_string();
    assert!(added.contains("1 cup milk"), "{added}");
}

#[test]
fn a_melting_cheese_habit_never_swaps_the_cheese_in_the_sausage_balls() {
    let mut e = engine();
    for node in ["i:cheddar-shredded", "i:velveeta"] {
        pref(&mut e, json!({"op": "pantry", "concept": "c:melting-cheese", "node": node}));
        let g = list(&mut e, &[line(BALLS, 1.0)]);
        assert!(find(&g, "i:cheddar-block").is_some() && find(&g, "i:cheddar-extra-sharp-block").is_some(), "{node}: {:?}", keys(&g));
        assert!(find(&g, node).is_none(), "{node}");
    }
}

#[test]
fn amounts_add_within_one_measure_and_never_across() {
    let cases: [(&[&str], &str, bool); 11] = [
        (&["1/2 tsp", "¾ tsp"], "1¼ tsp", false),
        (&["2 tsp", "1 tsp"], "1 Tbsp", false),
        (&["2 Tbsp", "1/4 cup"], "⅜ cup", false),
        (&["1 3/4 cups", "1¾ cups"], "3½ cups", false),
        (&["8oz", "1 lb"], "1½ lb", false),
        (&["100 g", "1.5 kg"], "1.6 kg", false),
        (&["2 cloves", "1 clove"], "3 cloves", false),
        (&["8 oz", "1 cup"], "1 cup + 8 oz", true),
        (&["1 can", "2 cups"], "2 cups + 1 can", true),
        (&["1 tsp", "pinch"], "1 tsp + pinch", true),
        (&["pinch", "pinch"], "pinch ×2", false),
    ];
    let mut e = engine();
    for (i, (qtys, want, mixed)) in cases.iter().enumerate() {
        let got = amounts_of(&mut e, &format!("case-{i}"), qtys);
        // "⅜ cup" is not a kitchen measure here; it is written as the parts you would pour.
        let want = if *want == "⅜ cup" { "¼ cup + 2 Tbsp" } else { want };
        assert_eq!(got["amount"], want, "{qtys:?}");
        assert_eq!(got["mixed"], *mixed, "{qtys:?}");
    }
    // Words are carried through, and a range is not read as its first number.
    let got = amounts_of(&mut e, "case-range", &["4–6 cups", "to taste"]);
    assert_eq!(got["amount"], "4–6 cups + to taste");
}

#[test]
fn imported_lines_merge_by_their_name_not_by_their_position() {
    let mut e = engine();
    for (name, lines) in [("Soup", ["2 cups chicken broth", "1 onion"]), ("Stew", ["1 lb beef", "1 cup chicken broth"])] {
        let doc = json!({"@type": "Recipe", "name": name, "recipeIngredient": lines, "recipeInstructions": ["Simmer."]});
        ok(&mut e, json!({"op": "import", "recipe": doc, "cook": "t"}));
    }
    let g = list(&mut e, &[line("p:soup", 1.0), line("p:stew", 1.0)]);
    assert_eq!(keys(&g), ["line:beef", "line:chicken broth", "line:onion"]);
    assert_eq!(amount(&g, "line:chicken broth"), "3 cups");
    assert_eq!(amount(&g, "line:beef"), "1 lb");
}

#[test]
fn part_of_a_building_blocks_yield_is_shopped_as_that_part() {
    let mut e = engine();
    for (id, qty) in [("half-sauce", "1 cup"), ("some-sauce", "a ladle")] {
        let recipe = json!({"id": id, "title": id, "slots": [{"id": "sauce", "role": "sauce", "concept": "c:bechamel", "qty": qty, "bind": "p:bechamel-classic"}],
            "steps": [{"verb": "POUR", "text": "Pour.", "mins": 1, "attend": false, "uses": ["sauce"], "cue": ""}]});
        ok(&mut e, json!({"op": "import", "recipe": recipe, "cook": "t"}));
    }
    // The béchamel makes 2 cups, so 1 cup of it takes half its milk.
    let g = list(&mut e, &[line("p:half-sauce", 1.0)]);
    assert_eq!(amount(&g, "i:milk-whole"), "1 cup");
    assert_eq!(g["recipes"][0]["assumptions"], json!([]));
    // An amount that cannot be compared with the yield counts one batch, and says so.
    let g = list(&mut e, &[line("p:some-sauce", 1.0)]);
    assert_eq!(amount(&g, "i:milk-whole"), "2 cups");
    assert!(g["recipes"][0]["assumptions"][0].as_str().unwrap().contains("one batch"), "{}", g["recipes"][0]);
}

#[test]
fn a_line_with_nothing_picked_is_listed_as_such_and_a_meal_is_shopped_dish_by_dish() {
    let mut e = engine();
    pref(&mut e, json!({"op": "canons", "canons": ["none"]}));
    let g = list(&mut e, &[line("g:sunday-dinner", 1.0)]);
    let sauce = item(&g, "c:bechamel");
    assert_eq!(sauce["needs_choice"], true);
    assert_eq!(sauce["amount"], "2 cups");
    assert!(find(&g, "i:mixed-greens").is_some() && find(&g, "i:elbows").is_some());
    assert_eq!(g["recipes"][0]["assumptions"], json!([]), "a meal's '1 pan' is one batch");
}

fn shop(lines: &[Value]) -> Value {
    json!({"type": "shop", "cook": "patrick", "list": lines})
}
fn on_list(e: &mut Engine) -> Value {
    ok(e, json!({"op": "shop", "cook": "patrick"}))
}
/// Change the list and record the edit, the way the page does. Returns the edit's seq.
fn change(e: &mut Engine, lines: &[Value]) -> u64 {
    let prev = on_list(e);
    ok(e, json!({"op": "append", "event": shop(lines)}));
    let undo = json!([{"type": "shop", "cook": "patrick", "list": prev}]);
    ok(e, json!({"op": "append", "event": {"type": "edit", "by": "patrick", "text": "Changed the grocery list", "undo": undo}}))["seq"].as_u64().unwrap()
}

#[test]
fn the_list_is_in_the_log_and_one_undo_puts_it_back() {
    let mut e = engine();
    change(&mut e, &[line(BALLS, 2.0)]);
    let second = change(&mut e, &[line(BALLS, 2.0), line(MAC, 1.0)]);
    // A reload replays to the same list and the same ingredients.
    let saved = ok(&mut e, json!({"op": "events"}));
    let before = ok(&mut e, json!({"op": "grocery", "cook": "patrick"}));
    let mut fresh = Engine::default();
    ok(&mut fresh, json!({"op": "load", "events": saved}));
    assert_eq!(ok(&mut fresh, json!({"op": "grocery", "cook": "patrick"})), before);
    ok(&mut fresh, json!({"op": "append", "event": {"type": "undo", "undoes": second, "by": "patrick"}}));
    assert_eq!(on_list(&mut fresh), json!([line(BALLS, 2.0)]));
}

#[test]
fn an_undo_older_than_a_later_change_is_refused() {
    let mut e = engine();
    let first = change(&mut e, &[line(BALLS, 1.0)]);
    change(&mut e, &[line(BALLS, 3.0)]);
    let r = run(&mut e, json!({"op": "append", "event": {"type": "undo", "undoes": first, "by": "patrick"}}));
    assert_eq!(r["ok"], false);
    assert!(r["error"].as_str().unwrap().contains("your grocery list has changed since"), "{r}");
    assert_eq!(on_list(&mut e), json!([line(BALLS, 3.0)]));
}

#[test]
fn a_bad_list_is_refused_and_leaves_no_trace() {
    let mut e = engine();
    let n = ok(&mut e, json!({"op": "events"})).as_array().unwrap().len();
    for (lines, field) in [
        (vec![line("p:nope", 1.0)], "list[0].recipe"),
        (vec![line("i:bisquick", 1.0)], "list[0].recipe"),
        (vec![line(BALLS, 0.0)], "list[0].batches"),
        (vec![line(BALLS, 101.0)], "list[0].batches"),
        (vec![line(BALLS, 1.0), line(BALLS, 2.0)], "list[1].recipe"),
    ] {
        let r = run(&mut e, json!({"op": "append", "event": shop(&lines)}));
        assert_eq!(r["ok"], false, "{lines:?}");
        assert!(r["error"].as_str().unwrap().contains(field), "{r}");
    }
    assert_eq!(ok(&mut e, json!({"op": "events"})).as_array().unwrap().len(), n);
    assert_eq!(on_list(&mut e), json!([]));
}

#[test]
fn a_new_seed_keeps_the_visitors_list() {
    let mut e = engine();
    let seed = ok(&mut e, json!({"op": "events"}));
    change(&mut e, &[line(BALLS, 2.0)]);
    let saved = ok(&mut e, json!({"op": "events"}));
    let mut fresh = Engine::default();
    ok(&mut fresh, json!({"op": "rebase", "seed": seed, "saved": saved, "saved_seed_len": seed.as_array().unwrap().len()}));
    assert_eq!(on_list(&mut fresh), json!([line(BALLS, 2.0)]));
}
