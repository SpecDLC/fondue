//! Barcode scans: a second event log, folded into what is known about each code
//! and what was scanned. It is kept apart from the recipe log on purpose: what a
//! barcode means does not depend on the seed, and a seed update or reset must not
//! drop it. Like the recipe log it is append-only, and every view is a projection.
//!
//! The engine has no clock and no network. The caller stamps `at` (epoch
//! milliseconds) and does the lookups.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ScanEvent {
    /// A barcode was seen. The event's id names the scan.
    Scan { code: String, at: u64 },
    /// What a code is, as one source said it. Per code, what the cook confirmed
    /// beats what a database said, which beats an unconfirmed guess; among
    /// equals the newest wins.
    Product {
        code: String,
        at: u64,
        /// A database ("openfoodfacts", "usda", …), "manual" for the cook's own
        /// words, or "local-vision" for a model's reading of photos.
        source: String,
        name: String,
        #[serde(default)]
        brand: String,
        #[serde(default)]
        size: String,
        #[serde(default)]
        generic: String,
        #[serde(default)]
        categories: Vec<String>,
        /// A proposal nobody has checked.
        #[serde(default)]
        unverified: bool,
        #[serde(default)]
        ingredients: String,
        #[serde(default)]
        nutrition: Vec<Nutrient>,
    },
    /// A source was asked about a code and did not know it.
    Miss { code: String, at: u64, source: String },
    /// What the cook said a scan was on the grocery list: `key` is the list
    /// line it checked off, or null for "not on my list". The newest one wins.
    Decide {
        #[serde(deserialize_with = "scan_ref")]
        scan: String,
        at: u64,
        #[serde(default)]
        key: Option<String>,
        #[serde(default)]
        item: Option<String>,
    },
    /// A scan made by mistake. It leaves the history; the log keeps it.
    Void {
        #[serde(deserialize_with = "scan_ref")]
        scan: String,
        at: u64,
    },
}

/// A scan log with no event ids (one page's own, in order) names a scan "#<position>".
fn scan_ref<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Ref {
        Id(String),
        Position(usize),
    }
    Ok(match Ref::deserialize(d)? {
        Ref::Id(id) => id,
        Ref::Position(n) => format!("#{n}"),
    })
}

/// One line of a label: "Protein", "3 g per 100 g".
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Nutrient {
    pub name: String,
    pub amount: String,
}

/// A grocery list line a scan can be matched against.
#[derive(Clone, Debug, Deserialize)]
pub struct Wanted {
    pub key: String,
    pub name: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Product {
    pub code: String,
    pub source: String,
    pub at: u64,
    pub name: String,
    pub brand: String,
    pub size: String,
    pub unverified: bool,
    pub ingredients: String,
    pub nutrition: Vec<Nutrient>,
    #[serde(skip)]
    generic: String,
    #[serde(skip)]
    categories: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Checked {
    pub key: String,
    pub item: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Match {
    pub key: String,
    pub name: String,
    pub score: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Entry {
    /// The id of the scan's event.
    pub scan: String,
    pub code: String,
    pub at: u64,
    pub product: Option<Product>,
    /// A source was asked and did not know the code.
    pub missed: bool,
    pub checked: Option<Checked>,
    /// The cook said it is not on the list.
    pub declined: bool,
    /// List lines this could be, best first.
    pub matches: Vec<Match>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Scans {
    /// Newest first.
    pub history: Vec<Entry>,
    /// The local UPC store.
    pub products: BTreeMap<String, Product>,
}

impl Product {
    /// How much to trust it. The server's catalog ranks the same way.
    fn rank(&self) -> u8 {
        match self.source.as_str() {
            _ if self.unverified => 0,
            "manual" | "local-vision" => 2,
            _ => 1,
        }
    }
}

// ---------- barcodes ----------

/// The GTIN check digit over every digit but the last.
fn check_digit_ok(digits: &[u8]) -> bool {
    let Some((last, body)) = digits.split_last() else { return false };
    let sum: u32 = body.iter().rev().enumerate().map(|(i, d)| u32::from(*d) * if i % 2 == 0 { 3 } else { 1 }).sum();
    u32::from(*last) == (10 - sum % 10) % 10
}

/// A UPC-E's eight digits written out as the UPC-A it stands for.
fn expand_upce(d: &[u8]) -> Option<Vec<u8>> {
    let &[system, a, b, c, x, y, last, check] = d else { return None };
    if system > 1 {
        return None;
    }
    let body = match last {
        0..=2 => [a, b, last, 0, 0, 0, 0, c, x, y],
        3 => [a, b, c, 0, 0, 0, 0, 0, x, y],
        4 => [a, b, c, x, 0, 0, 0, 0, 0, y],
        _ => [a, b, c, x, y, 0, 0, 0, 0, last],
    };
    let mut out = vec![system];
    out.extend_from_slice(&body);
    out.push(check);
    Some(out)
}

/// One spelling per product: EAN-13 (a UPC-A gets its leading 0), EAN-8, or a
/// produce PLU as typed. `format` is the camera's name for the symbol; a typed
/// code has none.
pub fn barcode(raw: &str, format: Option<&str>) -> Result<String, String> {
    let mut text: String = raw.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
    // A GS1 DataBar carries the GTIN after its application identifier, 01.
    if format.is_some_and(|f| f.to_ascii_lowercase().starts_with("databar")) {
        let after = text.strip_prefix("(01)").or_else(|| text.strip_prefix("01").filter(|_| text.len() >= 16));
        if let Some(gtin) = after.and_then(|r| r.get(..14)) {
            text = gtin.to_string();
        }
    }
    let digits: Vec<u8> = text.chars().map(|c| c.to_digit(10).map(|d| d as u8)).collect::<Option<_>>().ok_or("A barcode is digits only.")?;
    // A produce PLU sticker (IFPS: 3000–4999, organic with a leading 9) has no
    // check digit, and a camera never reads one.
    let plu = matches!(digits.as_slice(), [3 | 4, _, _, _] | [9, 3 | 4, _, _, _]);
    if plu && matches!(format, None | Some("stored" | "plu")) {
        return Ok(text);
    }
    let bad = || "Those digits do not add up: check for a typo.".to_string();
    let full = match (digits.len(), format) {
        (8, Some("upc_e")) => expand_upce(&digits).ok_or_else(bad)?,
        (8, Some(_)) => digits,
        // Typed: EAN-8 if it checks out as one, else a UPC-E.
        (8, None) if check_digit_ok(&digits) => digits,
        (8, None) => expand_upce(&digits).ok_or_else(bad)?,
        (12 | 13, _) => digits,
        (14, _) if digits[0] == 0 => digits[1..].to_vec(),
        _ => return Err("A UPC or EAN barcode has 8, 12 or 13 digits.".into()),
    };
    if !check_digit_ok(&full) {
        return Err(bad());
    }
    let s: String = full.iter().map(|d| char::from(b'0' + d)).collect();
    Ok(if s.len() == 12 { format!("0{s}") } else { s })
}

// ---------- matching ----------

/// Words that say nothing about which ingredient something is.
const FILLER: [&str; 20] = [
    "a", "an", "and", "of", "the", "with", "in", "for", "original", "classic", "organic", "natural", "fresh", "premium", "brand", "style", "large", "small", "medium", "pack",
];

const COLOURS: [&str; 5] = ["red", "green", "yellow", "white", "purple"];

fn singular(w: &str) -> String {
    if let Some(stem) = w.strip_suffix("ies").filter(|s| s.len() > 2) {
        return format!("{stem}y");
    }
    if let Some(stem) = w.strip_suffix("oes") {
        return format!("{stem}o");
    }
    match w.strip_suffix('s') {
        Some(stem) if stem.len() > 2 && !stem.ends_with('s') && !stem.ends_with('u') => stem.to_string(),
        _ => w.to_string(),
    }
}

fn words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .replace('\'', "")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !w.chars().all(|c| c.is_numeric()) && !FILLER.contains(w))
        .map(singular)
        .collect()
}

/// How well a product fits a list line, 0 to 1, or None when it is not plausible.
/// The line's last word (its head noun: "sausage" in "hot pork sausage") has to
/// show up, and so does at least half of the line. The exception is a product
/// named by the line's first word ("Bisquick" for "Bisquick baking mix").
pub(crate) fn score(p: &Product, wanted: &str) -> Option<f64> {
    // A list name can carry a note ("cheddar (sharp)", "milk, warmed"): match the ingredient.
    let core = words(wanted.split([',', '(']).next().unwrap_or(wanted));
    let head = core.last()?;
    let mut have = words(&format!("{} {} {}", p.name, p.generic, p.brand));
    // Only the narrowest categories: the broad ones call every cheese a milk product.
    for c in p.categories.iter().rev().take(2) {
        have.extend(words(c.split_once(':').map_or(c.as_str(), |x| x.1)));
    }
    let name = words(&p.name);
    // A red pepper does not tick a line asking for a green one.
    let colour = |ws: &[String]| ws.iter().find(|w| COLOURS.contains(&w.as_str())).cloned();
    if let (Some(theirs), Some(ours)) = (colour(&name), colour(&core)) {
        if theirs != ours {
            return None;
        }
    }
    let hit = core.iter().filter(|w| have.contains(w)).count() as f64 / core.len() as f64;
    let by_name = name.contains(&core[0]) && name.iter().all(|w| core.contains(w));
    (by_name || (hit >= 0.5 && have.contains(head))).then_some(hit)
}

// ---------- the fold ----------

/// One event of a scan log with the id that names it.
#[derive(Clone, Debug)]
pub struct Named {
    pub id: String,
    pub event: ScanEvent,
}

/// Read a scan log. An event without an `id` is named by its position.
pub fn read_log(events: Vec<serde_json::Value>) -> Result<Vec<Named>, String> {
    events
        .into_iter()
        .enumerate()
        .map(|(i, mut v)| {
            let id = v.as_object_mut().and_then(|m| m.remove("id")).and_then(|x| x.as_str().map(str::to_string)).unwrap_or_else(|| format!("#{i}"));
            let event = serde_json::from_value(v).map_err(|e| format!("event {i}: {e}"))?;
            Ok(Named { id, event })
        })
        .collect()
}

/// Replay the scan log against the current grocery list.
pub fn project(events: &[Named], wanted: &[Wanted]) -> Result<Scans, String> {
    let mut products: BTreeMap<String, Product> = BTreeMap::new();
    let mut missed: BTreeMap<String, bool> = BTreeMap::new();
    // In log order; `index` finds a scan by its id.
    let mut scans: Vec<Option<Entry>> = vec![];
    let mut index: BTreeMap<&str, usize> = BTreeMap::new();
    let same_code = |i: usize, code: &str| match barcode(code, Some("stored")) {
        Ok(c) if c == code => Ok(()),
        _ => Err(format!("event {i}: {code:?} is not a stored barcode")),
    };
    for (i, Named { id, event: ev }) in events.iter().enumerate() {
        match ev {
            ScanEvent::Scan { code, at } => {
                same_code(i, code)?;
                index.insert(id, scans.len());
                scans.push(Some(Entry { scan: id.clone(), code: code.clone(), at: *at, product: None, missed: false, checked: None, declined: false, matches: vec![] }));
            }
            ScanEvent::Product { code, at, source, name, brand, size, generic, categories, unverified, ingredients, nutrition } => {
                same_code(i, code)?;
                if name.trim().is_empty() {
                    return Err(format!("event {i}: product name is missing"));
                }
                let new = Product { code: code.clone(), source: source.clone(), at: *at, name: name.clone(), brand: brand.clone(), size: size.clone(), unverified: *unverified, ingredients: ingredients.clone(), nutrition: nutrition.clone(), generic: generic.clone(), categories: categories.clone() };
                if products.get(code).is_none_or(|old| new.rank() >= old.rank()) {
                    products.insert(code.clone(), new);
                }
            }
            ScanEvent::Miss { code, .. } => {
                same_code(i, code)?;
                missed.insert(code.clone(), true);
            }
            ScanEvent::Decide { scan, key, item, .. } => {
                // A decision about a scan another phone voided does nothing.
                let at = *index.get(scan.as_str()).ok_or_else(|| format!("event {i}: {scan} is not a scan"))?;
                let Some(e) = scans[at].as_mut() else { continue };
                e.checked = key.as_ref().map(|k| Checked { key: k.clone(), item: item.clone().unwrap_or_default() });
                e.declined = key.is_none();
            }
            ScanEvent::Void { scan, .. } => {
                let at = *index.get(scan.as_str()).ok_or_else(|| format!("event {i}: {scan} is not a scan"))?;
                scans[at] = None;
            }
        }
    }
    let history = scans
        .into_iter()
        .rev()
        .flatten()
        .map(|mut e| {
            e.product = products.get(&e.code).cloned();
            e.missed = e.product.is_none() && missed.contains_key(&e.code);
            if let Some(p) = &e.product {
                e.matches = wanted.iter().filter_map(|w| score(p, &w.name).map(|score| Match { key: w.key.clone(), name: w.name.clone(), score })).collect();
                e.matches.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.name.cmp(&b.name)));
                e.matches.truncate(3);
            }
            e
        })
        .collect();
    Ok(Scans { history, products })
}

// ---------- receipts ----------

#[derive(Clone, Debug, Serialize)]
pub struct ReceiptMatch {
    pub line: String,
    /// The scan this line paid for, when one is found.
    pub scan: Option<String>,
}

/// TODO: match a receipt's lines to the scan history. Receipts abbreviate hard
/// ("TLMK SHRP CHDR 8Z"), so this needs a store's abbreviations, the sizes and
/// prices, and the scan times to narrow the trip. Until then nothing matches.
pub fn match_receipt(_history: &[Entry], lines: &[String]) -> Vec<ReceiptMatch> {
    lines.iter().map(|l| ReceiptMatch { line: l.clone(), scan: None }).collect()
}
