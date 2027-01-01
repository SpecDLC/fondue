//! Barcode scans: one spelling per code, a fold that refuses bad events, and
//! offers that only name list lines the product plausibly is.

use fondue_core::api::Engine;
use fondue_core::scan::{barcode, match_receipt};
use fondue_core::seed_events;
use serde_json::{json, Value};

const NUTELLA: &str = "3017620422003";

fn run(e: &mut Engine, cmd: Value) -> Value {
    serde_json::from_str(&e.call(&cmd.to_string())).unwrap()
}
fn ok(e: &mut Engine, cmd: Value) -> Value {
    let r = run(e, cmd);
    assert_eq!(r["ok"], true, "{}", r);
    r["data"].clone()
}
/// The seed with Uncle Mark's sausage balls on the grocery list.
fn engine() -> Engine {
    let mut e = Engine::default();
    ok(&mut e, json!({"op": "load", "events": seed_events()}));
    ok(&mut e, json!({"op": "append", "event": {"type": "shop", "cook": "patrick", "list": [{"recipe": "p:uncle-marks-sausage-balls", "batches": 1}]}}));
    e
}
fn scans(e: &mut Engine, events: &[Value]) -> Value {
    ok(e, json!({"op": "scans", "cook": "patrick", "events": events}))
}
fn product(code: &str, name: &str, brand: &str, categories: &[&str]) -> Value {
    json!({"type": "product", "code": code, "at": 2, "source": "openfoodfacts", "name": name, "brand": brand, "categories": categories})
}
fn scan(code: &str) -> Value {
    json!({"type": "scan", "code": code, "at": 1})
}
fn offered(name: &str, brand: &str, categories: &[&str]) -> Vec<String> {
    let g = scans(&mut engine(), &[scan(NUTELLA), product(NUTELLA, name, brand, categories)]);
    g["history"][0]["matches"].as_array().unwrap().iter().map(|m| m["name"].as_str().unwrap().to_lowercase()).collect()
}

#[test]
fn a_code_has_one_spelling() {
    assert_eq!(barcode("036000291452", Some("upc_a")).unwrap(), "0036000291452");
    assert_eq!(barcode("0036000291452", Some("ean_13")).unwrap(), "0036000291452");
    assert_eq!(barcode(" 0 36000 29145 2 ", None).unwrap(), "0036000291452");
    assert_eq!(barcode("04252614", Some("upc_e")).unwrap(), "0042100005264");
    assert_eq!(barcode("04252614", None).unwrap(), "0042100005264", "typed, and not an EAN-8");
    assert_eq!(barcode("96385074", None).unwrap(), "96385074", "an EAN-8 stays eight digits");
    assert_eq!(barcode("4065", None).unwrap(), "4065", "a produce PLU");
    assert_eq!(barcode("94011", None).unwrap(), "94011", "an organic one");
    assert!(barcode("4065", Some("ean_8")).is_err());
    assert_eq!(barcode("(01)00036000291452", Some("databar_expanded")).unwrap(), "0036000291452", "the GTIN inside a DataBar");
    assert_eq!(barcode("00036000291452", Some("databar")).unwrap(), "0036000291452");
    for bad in ["036000291453", "12345", "03600029145x", ""] {
        assert!(barcode(bad, None).is_err(), "{bad}");
    }
}

#[test]
fn a_product_is_offered_only_for_a_line_it_plausibly_is() {
    let sausage = offered("Premium Pork Sausage Hot", "Jimmy Dean", &["en:meats", "en:sausages"]);
    assert!(sausage.iter().any(|n| n.contains("sausage")), "{sausage:?}");
    let mix = offered("Original All-Purpose Baking Mix", "Bisquick", &[]);
    assert!(mix.iter().any(|n| n.contains("bisquick")), "{mix:?}");
    let cheese = offered("Sharp Cheddar", "Tillamook", &["en:dairies", "en:cheeses", "en:cheddar-cheese"]);
    assert!(cheese.iter().any(|n| n.contains("cheddar")), "{cheese:?}");
    // A box the source calls only by its brand name, with another company as brand.
    let bare = offered("Bisquick", "Betty Crocker", &[]);
    assert!(bare.iter().any(|n| n.contains("bisquick")), "{bare:?}");
    assert_eq!(offered("Hazelnut spread", "Nutella", &["en:spreads", "en:cocoa-and-hazelnut-spreads"]), Vec::<String>::new());
    // Sharing a word that is not the head noun is not enough.
    assert_eq!(offered("Hot Sauce", "", &[]), Vec::<String>::new());
    assert_eq!(offered("Pork Rinds", "", &[]), Vec::<String>::new());
}

#[test]
fn history_is_newest_first_and_later_knowledge_fills_it_in() {
    let mut e = engine();
    let miss = json!({"type": "miss", "code": NUTELLA, "at": 2, "source": "openfoodfacts"});
    let g = scans(&mut e, &[scan(NUTELLA), miss.clone()]);
    assert_eq!(g["history"][0]["missed"], true);
    assert_eq!(g["history"][0]["product"], Value::Null);
    let named = json!({"type": "product", "code": NUTELLA, "at": 3, "source": "manual", "name": "Nutella", "size": "400 g"});
    let g = scans(&mut e, &[scan(NUTELLA), miss, named, scan("0036000291452")]);
    assert_eq!(g["history"][0]["code"], "0036000291452");
    assert_eq!(g["history"][1]["product"]["name"], "Nutella");
    assert_eq!(g["history"][1]["product"]["size"], "400 g");
    assert_eq!(g["history"][1]["missed"], false);
    assert_eq!(g["products"][NUTELLA]["source"], "manual");
}

#[test]
fn what_the_cook_confirmed_beats_a_database_which_beats_a_guess() {
    let p = |source: &str, name: &str, unverified: bool| json!({"type": "product", "code": NUTELLA, "at": 2, "source": source, "name": name, "unverified": unverified});
    let named = |events: &[Value]| {
        let mut all = vec![scan(NUTELLA)];
        all.extend_from_slice(events);
        scans(&mut engine(), &all)["history"][0]["product"]["name"].as_str().unwrap().to_string()
    };
    let guess = p("local-vision", "guess", true);
    let db = p("usda", "database", false);
    let confirmed = p("local-vision", "confirmed", false);
    assert_eq!(named(&[guess.clone()]), "guess");
    assert_eq!(named(&[guess.clone(), db.clone()]), "database");
    assert_eq!(named(&[db.clone(), guess.clone()]), "database");
    assert_eq!(named(&[confirmed.clone(), db.clone()]), "confirmed");
    assert_eq!(named(&[db, confirmed, p("manual", "typed", false), guess]), "typed");
}

#[test]
fn a_label_reading_keeps_its_ingredients_and_nutrition() {
    let ev = json!({"type": "product", "code": NUTELLA, "at": 2, "source": "local-vision", "name": "Snacks", "unverified": true,
                    "ingredients": "wheat flour, beef", "nutrition": [{"name": "Crude protein", "amount": "15% min"}]});
    let g = scans(&mut engine(), &[scan(NUTELLA), ev]);
    let p = &g["history"][0]["product"];
    assert_eq!(p["unverified"], true);
    assert_eq!(p["ingredients"], "wheat flour, beef");
    assert_eq!(p["nutrition"][0]["amount"], "15% min");
}

#[test]
fn the_newest_decision_wins_and_a_void_scan_leaves_the_history() {
    let mut e = engine();
    let check = json!({"type": "decide", "scan": 0, "at": 2, "key": "k", "item": "Bisquick"});
    let no = json!({"type": "decide", "scan": 0, "at": 3});
    let g = scans(&mut e, &[scan(NUTELLA), check.clone()]);
    assert_eq!(g["history"][0]["checked"]["item"], "Bisquick");
    let g = scans(&mut e, &[scan(NUTELLA), check.clone(), no]);
    assert_eq!(g["history"][0]["checked"], Value::Null);
    assert_eq!(g["history"][0]["declined"], true);
    let g = scans(&mut e, &[scan(NUTELLA), check, json!({"type": "void", "scan": 0, "at": 4})]);
    assert_eq!(g["history"].as_array().unwrap().len(), 0);
}

#[test]
fn bad_scan_events_are_refused() {
    let mut e = engine();
    for bad in [
        json!([{"type": "scan", "code": "036000291452", "at": 1}]),
        json!([{"type": "decide", "scan": 0, "at": 1}]),
        json!([{"type": "void", "scan": 3, "at": 1}]),
        json!([{"type": "product", "code": NUTELLA, "at": 1, "source": "manual", "name": "  "}]),
    ] {
        assert_eq!(run(&mut e, json!({"op": "scans", "cook": "patrick", "events": bad}))["ok"], false, "{bad}");
    }
}

#[test]
fn receipt_matching_is_a_stub_that_matches_nothing() {
    let m = match_receipt(&[], &["TLMK SHRP CHDR".to_string()]);
    assert_eq!(m.len(), 1);
    assert!(m[0].scan.is_none());
}
