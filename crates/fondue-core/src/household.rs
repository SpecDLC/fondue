//! The household log: every event any of the household's phones made, each in an
//! envelope with its id and the time its phone stamped. A server only stores and
//! hands them out; each phone folds them here, so phones that hold the same
//! events show the same thing whatever order the events arrived in.
//!
//! The order is (time, id). The caller keeps time from running backwards past
//! anything it has seen (a hybrid logical clock), so an Undo sorts after what it
//! undoes; if a phone's clock still put it first, it waits for its target.

use crate::flags::{FlagState, Switches};
use crate::grocery::{contribution, Line};
use crate::model::{NodeId, Profile};
use crate::rebase::Carry;
use crate::scan::{self, barcode, Named, ScanEvent, Scans, Wanted};
use crate::shopping::{self, Listed, Shopping};
use crate::state::{read_log, Event, EventId, Logged, ShopLine, State, MAX_BATCHES};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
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

/// Deeper than any event the app makes, and shallow enough that the saved log,
/// which wraps each event again, still parses.
const MAX_DEPTH: usize = 64;

/// The household's events as read from a command, plus the ids of those that
/// could not be read. One bad event must never take the rest with it.
#[derive(Default)]
pub struct Log {
    pub events: Vec<Envelope>,
    pub unreadable: Vec<EventId>,
}

fn deeper_than(v: &Value, limit: usize) -> bool {
    match v {
        Value::Array(a) => limit == 0 || a.iter().any(|c| deeper_than(c, limit - 1)),
        Value::Object(m) => limit == 0 || m.values().any(|c| deeper_than(c, limit - 1)),
        _ => false,
    }
}

/// Parse each envelope on its own. One that does not parse (a lone surrogate,
/// nesting past the parser's limit, a negative time), has no typed body, or nests
/// absurdly deep is set aside by id. The page sends `unreadable` as the type of a
/// body it had to drop itself.
pub fn read_envelopes(raw: &[&RawValue]) -> Log {
    #[derive(Deserialize)]
    struct Named {
        id: EventId,
    }
    let mut log = Log::default();
    for (i, r) in raw.iter().enumerate() {
        match serde_json::from_str::<Envelope>(r.get()) {
            Ok(e) if !matches!(kind(&e.body), "" | "unreadable") && !deeper_than(&e.body, MAX_DEPTH) => log.events.push(e),
            Ok(e) => log.unreadable.push(e.id),
            Err(_) => log.unreadable.push(serde_json::from_str::<Named>(r.get()).map_or_else(|_| format!("envelope-{i}"), |n| n.id)),
        }
    }
    log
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
pub fn merge(seed: Vec<Value>, log: Log) -> Result<Merged, String> {
    let events = ordered(log.events);
    let from = since_reset(&events);
    let recipe: Vec<&Envelope> = events[from..].iter().filter(|e| RECIPE.contains(&kind(&e.body)) && !is_list_edit(&e.body)).collect();
    let ids: BTreeSet<&str> = recipe.iter().map(|e| e.id.as_str()).collect();
    let mut carry = Carry::new(State::from_log(read_log(seed)?)?);
    let (mut applied, mut skipped) = (0, log.unreadable);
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
    /// Every recipe on the list, including those with nothing left to buy.
    pub shop: Vec<Listed>,
    /// Edits to `shop` whose Undo would now undo something newer.
    pub stale: Vec<EventId>,
    /// Finished trips still in force, oldest first.
    pub trips: Vec<Trip>,
    pub scans: Scans,
    /// Codes a person said not to ask about again.
    pub dismissed: BTreeSet<String>,
    pub photos: Vec<Photo>,
    /// The receipt events still in force.
    pub receipts: Vec<Value>,
    pub flags: Vec<FlagState>,
    /// Events that changed nothing here; the rest still count.
    pub skipped: Vec<EventId>,
    /// The ones among them that could not be read at all, for the page to count.
    pub unreadable: Vec<EventId>,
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

/// One line bought on a trip, as the shopper saw it when finishing.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Purchase {
    pub key: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub amount: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scans: Vec<String>,
    /// Which of `scans` were substitutes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub instead: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cents: Option<u32>,
}

/// A finished trip: a `clear_cart` that says what was bought.
#[derive(Clone, Debug, Serialize)]
pub struct Trip {
    /// The finish event's id and time.
    pub id: EventId,
    pub at: u64,
    pub store: String,
    pub bought: Vec<Purchase>,
    pub can_undo: bool,
}

#[derive(Deserialize)]
struct Finish {
    #[serde(default)]
    store: String,
    #[serde(default)]
    bought: Option<Vec<Purchase>>,
}

/// The trips in force, and the positions of the `clear_cart` events that no
/// longer count: undone finishes and every Undo. An Undo is a `clear_cart` whose
/// `undoes` names a finish. It counts only for the latest finish in force, and
/// only while nothing has gone into the cart since.
fn fold_trips(events: &[Envelope]) -> (Vec<Trip>, BTreeSet<usize>) {
    // (position, whether something went into the cart after it)
    let mut finishes: Vec<(usize, bool)> = vec![];
    let mut gone = BTreeSet::new();
    for (i, env) in events.iter().enumerate() {
        match kind(&env.body) {
            "cart" | "clear_cart" if !shopping::readable(&env.body) => {}
            "cart" => {
                if let Some(last) = finishes.last_mut() {
                    last.1 = true;
                }
            }
            "clear_cart" => match env.body.get("undoes").filter(|u| !u.is_null()) {
                None => finishes.push((i, false)),
                Some(target) => {
                    gone.insert(i);
                    if let Some(&(at, false)) = finishes.last() {
                        if target.as_str() == Some(events[at].id.as_str()) {
                            gone.insert(at);
                            finishes.pop();
                        }
                    }
                }
            },
            _ => {}
        }
    }
    let latest = finishes.last().copied();
    let trips = finishes
        .into_iter()
        .filter_map(|(at, _)| {
            let env = &events[at];
            let finish = Finish::deserialize(&env.body).ok()?;
            Some(Trip { id: env.id.clone(), at: env.ts, store: finish.store, bought: finish.bought?, can_undo: latest == Some((at, false)) })
        })
        .collect();
    (trips, gone)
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

/// One recipe put on the shared list, changed there, or taken off. Each names
/// only its own recipe, so two phones adding different ones both count.
#[derive(Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum RecipeEvent {
    Recipe {
        recipe: NodeId,
        name: String,
        batches: f64,
        lines: Vec<Line>,
        #[serde(default)]
        again: bool,
    },
    DropRecipe {
        recipe: NodeId,
    },
}

impl RecipeEvent {
    fn read(body: &Value) -> Option<RecipeEvent> {
        let ev = RecipeEvent::deserialize(body).ok()?;
        match &ev {
            RecipeEvent::Recipe { batches, .. } if !(*batches > 0.0 && *batches <= MAX_BATCHES) => None,
            _ => Some(ev),
        }
    }

    fn recipe(&self) -> &str {
        match self {
            RecipeEvent::Recipe { recipe, .. } | RecipeEvent::DropRecipe { recipe } => recipe,
        }
    }

    /// The event as the list folds it: what the recipe needs as this cook would
    /// make it now, or the lines it was sent with when the recipe is unknown here.
    fn resolved(self, state: &State, profile: &Profile) -> Option<Value> {
        let ev = match self {
            RecipeEvent::Recipe { recipe, name, batches, lines, again } => match contribution(state, profile, &ShopLine { recipe: recipe.clone(), batches }) {
                Ok(c) => RecipeEvent::Recipe { recipe, name: c.name, batches, lines: c.lines, again },
                Err(_) => RecipeEvent::Recipe { recipe, name, batches, lines, again },
            },
            drop => drop,
        };
        serde_json::to_value(ev).ok()
    }
}

/// The recipe events still in force, by position in the log.
#[derive(Default)]
struct RecipeChanges {
    /// recipe -> positions of its events in force, oldest first
    by_recipe: BTreeMap<NodeId, Vec<usize>>,
    /// Where the last trip finished.
    finished: Option<usize>,
}

impl RecipeChanges {
    /// Whether something newer than the event at `at` would be undone with it.
    fn changed_since(&self, recipe: &str, at: usize) -> bool {
        self.finished.is_some_and(|f| f > at) || self.by_recipe.get(recipe).and_then(|v| v.last()).is_some_and(|last| *last > at)
    }
}

/// The list events an edit's Undo takes back.
fn retracted<'a>(state: &'a State, edit: &str, changes: &BTreeMap<&str, (usize, RecipeEvent)>) -> Vec<&'a str> {
    let Some(Event::Edit { undo, .. }) = state.position(edit).map(|at| &state.log[at]) else { return vec![] };
    undo.iter().filter_map(|u| match u {
        Event::Retract { retracts, .. } if changes.contains_key(retracts.as_str()) => Some(retracts.as_str()),
        _ => None,
    }).collect()
}

/// Put the `recipe` and `drop_recipe` events in force at their places in `at`.
/// An Undo drops the event its edit made, unless that recipe had changed again
/// or a trip had finished by the time of the Undo. Returns the edits that can
/// no longer be undone.
fn fold_recipes(events: &[Envelope], undone: &BTreeSet<usize>, state: &State, profile: &Profile, at: &mut BTreeMap<usize, Vec<Value>>, mut unread: impl FnMut(&EventId)) -> Vec<EventId> {
    let from = since_reset(events);
    let mut changes: BTreeMap<&str, (usize, RecipeEvent)> = BTreeMap::new();
    let mut order = vec![];
    for (i, env) in events.iter().enumerate().skip(from) {
        if !matches!(kind(&env.body), "recipe" | "drop_recipe") {
            continue;
        }
        match RecipeEvent::read(&env.body) {
            Some(ev) => {
                changes.insert(&env.id, (i, ev));
                order.push(env.id.as_str());
            }
            None => unread(&env.id),
        }
    }
    if changes.is_empty() {
        return vec![];
    }

    // Where each Undo takes effect: never before its edit, as in `merge`.
    let place: BTreeMap<&str, usize> = events.iter().enumerate().skip(from).map(|(i, e)| (e.id.as_str(), i)).collect();
    let mut undos: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
    for (id, ev) in state.ids.iter().zip(&state.log) {
        let Event::Undo { undoes, .. } = ev else { continue };
        if let (true, Some(&i), Some(&edit)) = (state.undone.contains(undoes), place.get(id.as_str()), place.get(undoes.as_str())) {
            undos.entry(i.max(edit)).or_default().push(undoes);
        }
    }
    let stale = |now: &RecipeChanges, targets: &[&str]| targets.iter().any(|t| now.changed_since(changes[t].1.recipe(), changes[t].0));

    let mut now = RecipeChanges::default();
    let mut gone = BTreeSet::new();
    for (i, env) in events.iter().enumerate().skip(from) {
        if let Some((_, ev)) = changes.get(env.id.as_str()) {
            now.by_recipe.entry(ev.recipe().to_string()).or_default().push(i);
        } else if kind(&env.body) == "clear_cart" && shopping::readable(&env.body) && !undone.contains(&i) {
            now.finished = Some(i);
        }
        for edit in undos.get(&i).into_iter().flatten() {
            let targets = retracted(state, edit, &changes);
            if targets.is_empty() || stale(&now, &targets) {
                continue;
            }
            for t in targets {
                let (pos, ev) = &changes[t];
                now.by_recipe.entry(ev.recipe().to_string()).or_default().retain(|p| p != pos);
                gone.insert(t);
            }
        }
    }

    let outdated = state.ids.iter().filter(|id| !state.undone.contains(*id) && stale(&now, &retracted(state, id, &changes))).cloned().collect();
    for id in order.into_iter().filter(|id| !gone.contains(id)) {
        if let Some((i, ev)) = changes.remove(id) {
            at.entry(i).or_default().extend(ev.resolved(state, profile));
        }
    }
    outdated
}

/// Fold the household's events. The recipes on the grocery list and what they
/// call for come from `state`, which holds the recipe log.
pub fn project(log: Log, state: &State, cook: &str, code: Option<&str>) -> Result<Household, String> {
    let events = ordered(log.events);
    let mut unreadable = log.unreadable;
    let mut skipped = unreadable.clone();
    let mut unread = |id: &EventId, skipped: &mut Vec<EventId>| {
        unreadable.push(id.clone());
        skipped.push(id.clone());
    };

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
                        unread(&env.id, &mut skipped);
                    }
                }
                Err(_) => unread(&env.id, &mut skipped),
            },
            "feature_enabled" | "feature_disabled" => switches.apply(&env.body),
            "dismiss" => dismissed.extend(text("code")),
            "photo" => {
                if let (Some(code), Some(kind)) = (text("code"), text("kind")) {
                    photos.push(Photo { id: env.id.clone(), code, kind });
                }
            }
            "receipt" => receipts.extend(env.body.get("event").cloned()),
            t if LIST.contains(&t) && (t != "edit" || is_list_edit(&env.body)) => {
                if !shopping::readable(&env.body) {
                    unread(&env.id, &mut skipped);
                }
            }
            t if RECIPE.contains(&t) => {
                if serde_json::from_value::<Event>(env.body.clone()).is_err() {
                    unread(&env.id, &mut skipped);
                }
            }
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
    let (trips, undone) = fold_trips(&events);
    let stale = fold_recipes(&events, &undone, state, &profile, &mut at, |id| unread(id, &mut skipped));
    let mut list = before;
    for (i, env) in events.iter().enumerate() {
        list.extend(at.remove(&i).into_iter().flatten());
        let t = kind(&env.body);
        if (LIST.contains(&t) || t == "void") && (t != "edit" || is_list_edit(&env.body)) && !undone.contains(&i) {
            list.push(env.body.clone());
        }
    }

    let first = scan::project(&seen, &[])?;
    let product = code.and_then(|c| first.products.get(c));
    let mut shopping = shopping::project(&list, code, product);
    let shop = std::mem::take(&mut shopping.listed);
    let wanted: Vec<Wanted> = shopping.rows.iter().filter(|r| !r.in_cart).map(|r| Wanted { key: r.key.clone(), name: r.name.clone() }).collect();
    let scans = scan::project(&seen, &wanted)?;
    Ok(Household { list: shopping, shop, stale, trips, scans, dismissed, photos, receipts: in_force(receipts), flags: switches.resolve(), skipped, unreadable })
}
