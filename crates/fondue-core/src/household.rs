//! The household log: every event any of the household's phones made, each in an
//! envelope with its id and the time its phone stamped. A server only stores and
//! hands them out; each phone folds them here, so phones that hold the same
//! events show the same thing whatever order the events arrived in.
//!
//! The order is (time, id). The caller keeps time from running backwards past
//! anything it has seen (a hybrid logical clock), so an Undo sorts after what it
//! undoes; if a phone's clock still put it first, it waits for its target.

use crate::flags::{FlagState, Switches};
use crate::grocery::contribution;
use crate::model::{NodeId, Profile};
use crate::rebase::Carry;
use crate::scan::{self, barcode, Named, ScanEvent, Scans, Wanted};
use crate::shopping::{self, Shopping};
use crate::state::{read_log, Event, EventId, Logged, State};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Envelope {
    pub id: EventId,
    /// Milliseconds since 1970, from the phone that made the event.
    #[serde(default, alias = "client_ts")]
    pub ts: u64,
    pub body: Value,
}

pub fn kind(body: &Value) -> &str {
    body.get("type").and_then(Value::as_str).unwrap_or("")
}

/// The envelopes in the household's order, each id once. Which copy of a
/// repeated id is kept does not matter: a server keeps the first it was sent.
pub fn ordered(mut events: Vec<Envelope>) -> Vec<Envelope> {
    events.sort_by(|a, b| a.ts.cmp(&b.ts).then_with(|| a.id.cmp(&b.id)).then_with(|| a.body.to_string().cmp(&b.body.to_string())));
    let mut seen = BTreeSet::new();
    events.retain(|e| seen.insert(e.id.clone()));
    events
}

/// Events of the recipe log. The rest belong to the list, the trip and the flags.
const RECIPE: [&str; 14] = ["commit", "head", "canon", "profile", "pref", "cook_log", "publish", "session", "shop", "time_log", "label", "retract", "edit", "undo"];

/// "Put everything back to the start" drops the recipe events before it; an
/// `unreset` naming it takes that back. Nothing is removed from the log.
fn since_reset(events: &[Envelope]) -> usize {
    let taken_back: BTreeSet<&str> = events.iter().filter(|e| kind(&e.body) == "unreset").filter_map(|e| e.body.get("reset").and_then(Value::as_str)).collect();
    events.iter().rposition(|e| kind(&e.body) == "reset" && !taken_back.contains(e.id.as_str())).map_or(0, |at| at + 1)
}

pub struct Merged {
    pub state: State,
    pub applied: usize,
    /// Events that do not fit this seed or what came before them. Every phone
    /// skips the same ones.
    pub skipped: Vec<EventId>,
}

/// `edit` is both the list's new amount and the recipe log's record of an edit.
/// The list's one names a row.
fn is_list_edit(body: &Value) -> bool {
    kind(body) == "edit" && body.get("key").is_some()
}

fn target(ev: &Event) -> Option<&str> {
    match ev {
        Event::Undo { undoes, .. } => Some(undoes),
        Event::Retract { retracts, .. } => Some(retracts),
        _ => None,
    }
}

/// The seed with the household's recipe events replayed on it.
pub fn merge(seed: Vec<Value>, events: Vec<Envelope>) -> Result<Merged, String> {
    let events = ordered(events);
    let from = since_reset(&events);
    let recipe: Vec<&Envelope> = events[from..].iter().filter(|e| RECIPE.contains(&kind(&e.body)) && !is_list_edit(&e.body)).collect();
    let ids: BTreeSet<&str> = recipe.iter().map(|e| e.id.as_str()).collect();
    let mut carry = Carry::new(State::from_log(read_log(seed)?)?);
    let (mut applied, mut skipped) = (0, vec![]);
    let mut waiting: BTreeMap<EventId, Vec<Logged>> = BTreeMap::new();
    for env in &recipe {
        let Ok(event) = serde_json::from_value::<Event>(env.body.clone()) else {
            skipped.push(env.id.clone());
            continue;
        };
        if let Some(t) = target(&event) {
            if carry.st.position(t).is_none() && ids.contains(t) {
                waiting.entry(t.to_string()).or_default().push(Logged { id: env.id.clone(), event });
                continue;
            }
        }
        let mut next = vec![Logged { id: env.id.clone(), event }];
        while let Some(l) = next.pop() {
            let id = l.id.clone();
            match carry.replay(l) {
                Ok(new) => applied += usize::from(new),
                Err(_) => skipped.push(id.clone()),
            }
            let mut held = waiting.remove(&id).unwrap_or_default();
            held.reverse();
            next.extend(held);
        }
    }
    skipped.extend(waiting.into_values().flatten().map(|l| l.id));
    Ok(Merged { state: carry.st, applied, skipped })
}

// ---------- what the household sees ----------

const SCAN: [&str; 5] = ["scan", "product", "miss", "decide", "void"];
const LIST: [&str; 9] = ["add", "edit", "remove", "restore", "cart", "uncart", "clear_cart", "link", "price"];
/// Receipt corrections, in the shape the prototype's trip-corrections.json used.
const RECEIPT_KINDS: [&str; 5] = ["PriceRecorded", "ProductIdentified", "SubstitutionRecorded", "TripTotalRecorded", "Retracted"];

#[derive(Clone, Debug, Serialize)]
pub struct Photo {
    /// The event's id, which is also where the picture is kept.
    pub id: EventId,
    pub code: String,
    /// "front" or "label".
    pub kind: String,
}

#[derive(Serialize)]
pub struct Household {
    pub list: Shopping,
    pub scans: Scans,
    /// Codes a person said not to ask about again.
    pub dismissed: BTreeSet<String>,
    pub photos: Vec<Photo>,
    /// The receipt events still in force.
    pub receipts: Vec<Value>,
    pub flags: Vec<FlagState>,
    /// Events that could not be read; the rest still count.
    pub skipped: Vec<EventId>,
}

/// An event named by a later one's `corrects` is replaced; a `Retracted` only withdraws.
fn in_force(events: Vec<Value>) -> Vec<Value> {
    let text = |e: &Value, k: &str| e.get(k).and_then(Value::as_str).map(str::to_string);
    let mut gone: BTreeSet<String> = events.iter().filter_map(|e| text(e, "corrects")).collect();
    let mut kept: Vec<Value> = vec![];
    for e in events {
        let Some(id) = text(&e, "id") else { continue };
        let kind = text(&e, "type").unwrap_or_default();
        if kind != "Retracted" && RECEIPT_KINDS.contains(&kind.as_str()) && !gone.contains(&id) {
            gone.insert(id);
            kept.push(e);
        }
    }
    kept
}

/// What a recipe on the list needs, at the place in the log where a person put it
/// there. A batch change, or adding it again, brings back rows removed before.
struct Markers {
    /// recipe -> (batches, the position it joined, positions of later changes)
    seen: BTreeMap<NodeId, (f64, usize, Vec<usize>)>,
}

impl Markers {
    fn read(events: &[Envelope], cook: &str) -> Markers {
        let mut seen: BTreeMap<NodeId, (f64, usize, Vec<usize>)> = BTreeMap::new();
        for (at, env) in events.iter().enumerate() {
            if kind(&env.body) != "shop" {
                continue;
            }
            let Ok(Event::Shop { cook: who, list }) = serde_json::from_value::<Event>(env.body.clone()) else { continue };
            if who != cook {
                continue;
            }
            seen.retain(|r, _| list.iter().any(|l| l.recipe == *r));
            for line in list {
                match seen.get_mut(&line.recipe) {
                    Some((batches, _, changes)) => {
                        if *batches != line.batches {
                            *batches = line.batches;
                            changes.push(at);
                        }
                    }
                    None => {
                        seen.insert(line.recipe, (line.batches, at, vec![]));
                    }
                }
            }
        }
        Markers { seen }
    }
}

/// Fold the household's events. The recipes on the grocery list and what they
/// call for come from `state`, which holds the recipe log.
pub fn project(events: Vec<Envelope>, state: &State, cook: &str, code: Option<&str>) -> Result<Household, String> {
    let events = ordered(events);
    let mut skipped = vec![];

    // Scans first, then what was decided about them, so a slow clock cannot put a decision before its scan.
    let (mut seen, mut decided, mut voids) = (vec![], vec![], vec![]);
    let mut switches = Switches::default();
    let mut dismissed = BTreeSet::new();
    let mut photos: Vec<Photo> = vec![];
    let mut receipts = vec![];
    for env in &events {
        let text = |k: &str| env.body.get(k).and_then(Value::as_str).map(str::to_string);
        match kind(&env.body) {
            t if SCAN.contains(&t) => match serde_json::from_value::<ScanEvent>(env.body.clone()) {
                Ok(event @ (ScanEvent::Decide { .. } | ScanEvent::Void { .. })) => decided.push(Named { id: env.id.clone(), event }),
                Ok(event) => {
                    let code = match &event {
                        ScanEvent::Scan { code, .. } | ScanEvent::Product { code, .. } | ScanEvent::Miss { code, .. } => code,
                        _ => unreachable!(),
                    };
                    let usable = barcode(code, Some("stored")).is_ok_and(|c| c == *code) && !matches!(&event, ScanEvent::Product { name, .. } if name.trim().is_empty());
                    if usable {
                        seen.push(Named { id: env.id.clone(), event });
                    } else {
                        skipped.push(env.id.clone());
                    }
                }
                Err(_) => skipped.push(env.id.clone()),
            },
            "feature_enabled" | "feature_disabled" => switches.apply(&env.body),
            "dismiss" => dismissed.extend(text("code")),
            "photo" => {
                if let (Some(code), Some(kind)) = (text("code"), text("kind")) {
                    photos.push(Photo { id: env.id.clone(), code, kind });
                }
            }
            "receipt" => receipts.extend(env.body.get("event").cloned()),
            _ => {}
        }
    }
    let scanned: BTreeSet<EventId> = seen.iter().filter(|n| matches!(n.event, ScanEvent::Scan { .. })).map(|n| n.id.clone()).collect();
    let mut gone = BTreeSet::new();
    for n in decided {
        let (scan, void) = match &n.event {
            ScanEvent::Decide { scan, .. } => (scan.clone(), false),
            ScanEvent::Void { scan, .. } => (scan.clone(), true),
            _ => unreachable!(),
        };
        if !scanned.contains(&scan) || (void && !gone.insert(scan)) {
            skipped.push(n.id);
        } else if void {
            voids.push(n);
        } else {
            seen.push(n);
        }
    }
    seen.extend(voids);

    // The list, with each recipe's lines placed where the shop events put it.
    let markers = Markers::read(&events, cook);
    let profile = state.profiles.get(cook).cloned().unwrap_or_else(|| Profile { cook: cook.into(), ..Default::default() });
    let mut before: Vec<Value> = vec![];
    let mut at: BTreeMap<usize, Vec<Value>> = BTreeMap::new();
    for line in state.shops.get(cook).into_iter().flatten() {
        let Ok(c) = contribution(state, &profile, line) else { continue };
        let Ok(mut body) = serde_json::to_value(&c) else { continue };
        body["type"] = "recipe".into();
        match markers.seen.get(&line.recipe) {
            Some((_, joined, changes)) => {
                at.entry(*joined).or_default().push(body.clone());
                body["again"] = true.into();
                for c in changes {
                    at.entry(*c).or_default().push(body.clone());
                }
            }
            None => before.push(body),
        }
    }
    let mut list = before;
    for (i, env) in events.iter().enumerate() {
        list.extend(at.remove(&i).into_iter().flatten());
        let t = kind(&env.body);
        if (LIST.contains(&t) || t == "void") && (t != "edit" || is_list_edit(&env.body)) {
            list.push(env.body.clone());
        }
    }

    let first = scan::project(&seen, &[])?;
    let product = code.and_then(|c| first.products.get(c));
    let shopping = shopping::project(&list, code, product);
    let wanted: Vec<Wanted> = shopping.rows.iter().filter(|r| !r.in_cart).map(|r| Wanted { key: r.key.clone(), name: r.name.clone() }).collect();
    let scans = scan::project(&seen, &wanted)?;
    Ok(Household { list: shopping, scans, dismissed, photos, receipts: in_force(receipts), flags: switches.resolve(), skipped })
}
