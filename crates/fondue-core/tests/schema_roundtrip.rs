//! schema.org Recipe import and export.
//!
//! The fixture is the published Recipe JSON-LD from
//! https://thecozycook.com/chicken-potato-soup/
//! (The Cozy Cook, "Chicken Potato Soup", Stephanie). Broccoli is not an
//! ingredient of that Recipe. The page links Broccoli Potato Soup beside it.
//! Reviews were left out of the fixture.

use fondue_core::api::Engine;
use fondue_core::seed_events;
use serde_json::{json, Value};

const COZY: &str = include_str!("fixtures/cozy-cook-chicken-potato-soup.jsonld");

fn engine() -> Engine {
    let mut e = Engine::default();
    let r: Value = serde_json::from_str(&e.call(&json!({"op": "load", "events": seed_events()}).to_string())).unwrap();
    assert_eq!(r["ok"], true);
    e
}

fn run(e: &mut Engine, cmd: Value) -> Value {
    serde_json::from_str(&e.call(&cmd.to_string())).unwrap()
}

fn events(e: &mut Engine) -> usize {
    run(e, json!({"op": "events"}))["data"].as_array().unwrap().len()
}

fn face(tree: &Value) -> (String, String, Vec<String>, Vec<String>) {
    let name = tree["name"].as_str().unwrap().to_string();
    let yields = tree["yields"].as_str().unwrap_or("").to_string();
    let lines = tree["slots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            let qty = s["qty"].as_str().unwrap_or("").trim();
            let role = s["role"].as_str().unwrap_or("").trim();
            if qty.is_empty() {
                role.to_string()
            } else if role.is_empty() {
                qty.to_string()
            } else {
                format!("{qty} {role}")
            }
        })
        .collect();
    let steps = tree["steps"].as_array().unwrap().iter().map(|s| s["text"].as_str().unwrap().to_string()).collect();
    (name, yields, lines, steps)
}

fn open(e: &mut Engine, node: &str) -> (String, String, Vec<String>, Vec<String>) {
    let v = run(e, json!({"op": "view", "root": node, "cook": "patrick"}));
    assert_eq!(v["ok"], true, "{}", v);
    face(&v["data"]["tree"])
}

#[test]
fn cozy_cook_round_trips_through_schema_org_recipe_jsonld() {
    let fixture: Value = serde_json::from_str(COZY).unwrap();
    assert_eq!(fixture["name"], "Chicken Potato Soup");
    assert_eq!(fixture["url"], "https://thecozycook.com/chicken-potato-soup/");
    assert!(fixture["recipeIngredient"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains("yukon gold potatoes")));

    let mut first = engine();
    let before = events(&mut first);
    let imported = run(&mut first, json!({"op": "import", "recipe": fixture, "cook": "patrick"}));
    assert_eq!(imported["ok"], true, "{}", imported);
    assert!(events(&mut first) > before, "import appended no events");
    let node = imported["data"]["node"].as_str().unwrap().to_string();
    let snap = open(&mut first, &node);

    let exported = run(&mut first, json!({"op": "export", "node": node}));
    assert_eq!(exported["ok"], true, "{}", exported);
    let doc = &exported["data"];
    assert_eq!(doc["@type"], "Recipe");
    assert_eq!(doc["@context"], "https://schema.org");
    assert_eq!(doc["name"], snap.0);
    assert_eq!(doc["recipeYield"], snap.1);
    let exported_lines: Vec<&str> = doc["recipeIngredient"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert_eq!(exported_lines, snap.2);
    let exported_steps: Vec<&str> = doc["recipeInstructions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            assert_eq!(s["@type"], "HowToStep");
            s["text"].as_str().unwrap()
        })
        .collect();
    assert_eq!(exported_steps, snap.3);

    let mut second = engine();
    let again = run(&mut second, json!({"op": "import", "recipe": doc, "cook": "patrick"}));
    assert_eq!(again["ok"], true, "{}", again);
    assert_eq!(open(&mut second, again["data"]["node"].as_str().unwrap()), snap);
}

#[test]
fn the_same_recipe_imports_from_json_text_and_from_one_ld_json_block() {
    let mut as_text = engine();
    let from_text = run(&mut as_text, json!({"op": "import", "recipe": COZY, "cook": "patrick"}));
    assert_eq!(from_text["ok"], true, "{}", from_text);
    let snap = open(&mut as_text, from_text["data"]["node"].as_str().unwrap());

    let html = format!(
        "<!doctype html><html><head><script type=\"application/ld+json\">{json}</script></head><body><p>Chicken Potato Soup</p></body></html>",
        json = COZY
    );
    let mut as_html = engine();
    let from_html = run(&mut as_html, json!({"op": "import", "recipe": html, "cook": "patrick"}));
    assert_eq!(from_html["ok"], true, "{}", from_html);
    assert_eq!(open(&mut as_html, from_html["data"]["node"].as_str().unwrap()), snap);

    let typed = json!({
        "@context": ["https://schema.org"],
        "@type": ["https://schema.org/Recipe"],
        "name": "Typed Soup",
        "recipeYield": { "@type": "QuantitativeValue", "value": 4, "unitText": "bowls" },
        "recipeIngredient": [{ "@type": "HowToSupply", "name": "1 onion" }],
        "recipeInstructions": { "@type": "HowToSection", "itemListElement": [{ "@type": "HowToStep", "text": "Simmer the onion." }] }
    });
    let mut as_typed = engine();
    let from_typed = run(&mut as_typed, json!({"op": "import", "recipe": typed, "cook": "patrick"}));
    assert_eq!(from_typed["ok"], true, "{}", from_typed);
    assert_eq!(open(&mut as_typed, "p:typed-soup"), ("Typed Soup".into(), "4 bowls".into(), vec!["1 onion".into()], vec!["Simmer the onion.".into()]));
}

#[test]
fn a_bad_schema_document_appends_nothing_and_two_recipes_are_refused() {
    let mut e = engine();
    let before = events(&mut e);
    let missing = run(&mut e, json!({"op": "import", "recipe": {"@context": "https://schema.org", "@type": "Recipe"}, "cook": "patrick"}));
    assert_eq!(missing["ok"], false);
    assert!(missing["error"].as_str().unwrap().contains("name"), "{}", missing["error"]);
    assert_eq!(events(&mut e), before);

    let html = r#"<html><head>
      <script type="application/ld+json">{"@type":"Recipe","name":"One","recipeInstructions":[{"@type":"HowToStep","text":"Cook."}]}</script>
      <script type="application/ld+json">{"@type":"Recipe","name":"Two","recipeInstructions":[{"@type":"HowToStep","text":"Cook."}]}</script>
    </head></html>"#;
    let many = run(&mut e, json!({"op": "import", "recipe": html, "cook": "patrick"}));
    assert_eq!(many["ok"], false, "{}", many);
    assert!(many["error"].as_str().unwrap().contains("2 schema.org Recipes"), "{}", many["error"]);
    assert_eq!(events(&mut e), before);

    let none = run(&mut e, json!({"op": "import", "recipe": "<html><p>no recipe</p></html>", "cook": "patrick"}));
    assert_eq!(none["ok"], false);
    assert_eq!(events(&mut e), before);
}

#[test]
fn every_seed_recipe_exports_as_schema_org_recipe() {
    let mut e = engine();
    let all = run(&mut e, json!({"op": "export"}));
    assert_eq!(all["ok"], true, "{}", all);
    let graph = all["data"]["@graph"].as_array().unwrap();
    let names: Vec<&str> = graph
        .iter()
        .map(|doc| {
            assert_eq!(doc["@type"], "Recipe");
            assert_eq!(doc["@context"], "https://schema.org");
            doc["name"].as_str().unwrap()
        })
        .collect();
    for want in ["Nana's Béchamel", "Olive-Oil Béchamel", "Nana's Mac & Cheese", "Green Salad", "Sunday Dinner"] {
        assert!(names.contains(&want), "{want} missing from {names:?}");
    }
    let catalog = run(&mut e, json!({"op": "catalog"}));
    let recipes = catalog["data"].as_array().unwrap().iter().filter(|c| matches!(c["kind"].as_str(), Some("preparation" | "gathering"))).count();
    assert_eq!(graph.len(), recipes);

    let one = run(&mut e, json!({"op": "export", "node": "p:mac-and-cheese-nana"}));
    assert_eq!(one["data"]["@type"], "Recipe");
    assert_eq!(one["data"]["name"], "Nana's Mac & Cheese");
    assert_eq!(one["data"]["recipeYield"], "4–6");
    let lines = one["data"]["recipeIngredient"].as_array().unwrap();
    assert!(lines.iter().any(|l| l.as_str().unwrap().contains("cheese sauce base")));
    let steps = one["data"]["recipeInstructions"].as_array().unwrap();
    assert_eq!(steps.len(), 3);
    assert_eq!(steps[0]["text"], "Elbows into salted water.");
}

#[test]
fn fondue_native_import_still_appends_the_same_commits() {
    let mut e = engine();
    let recipe = json!({
        "id": "native-soup",
        "title": "Native Soup",
        "serves": "2",
        "slots": [{ "id": "fat", "role": "fat", "concept": "c:cooking-fat", "qty": "1 Tbsp", "bind": "i:butter-unsalted" }],
        "steps": [{ "verb": "SWEAT", "text": "Onion in the fat.", "mins": 5, "attend": false, "uses": ["fat"], "cue": "soft" }]
    });
    let r = run(&mut e, json!({"op": "import", "recipe": recipe, "cook": "patrick"}));
    assert_eq!(r["ok"], true, "{}", r);
    let tree = &run(&mut e, json!({"op": "view", "root": "p:native-soup", "cook": "patrick"}))["data"]["tree"];
    assert_eq!(tree["name"], "Native Soup");
    assert_eq!(tree["slots"][0]["child"]["node"], "i:butter-unsalted");
    assert_eq!(tree["steps"][0]["verb"], "SWEAT");
}
