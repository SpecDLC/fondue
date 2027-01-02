//! A JSON-in, JSON-out command surface. The browser (through WASM) and native
//! tests both drive the engine through `Engine::call`.

use crate::grocery::{contribution, grocery};
use crate::household::read_envelopes;
use crate::shopping;
use crate::model::*;
use crate::resolve::{diff, lock, portal, Resolver};
use crate::scan::{self, Wanted};
use crate::state::{read_log, Event, EventId, ShopLine, State};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{json, Value};
use std::borrow::Cow;
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Cmd {
    /// Replace the whole log and replay it. Each event may carry an `id`.
    Load { events: Vec<Value> },
    /// Append one event. With an `id` already in the log, nothing happens.
    Append { event: Value },
    /// Resolve a node for a cook. `profile` overrides the stored profile.
    View { root: NodeId, cook: String, #[serde(default)] profile: Option<Profile> },
    /// Every implementation of a concept, as this cook sees it.
    Portal { concept: NodeId, cook: String, #[serde(default)] profile: Option<Profile> },
    Diff { a: RevId, b: RevId },
    /// A revision's raw body, for forking.
    Get { rev: RevId },
    /// The node catalog grouped by kind.
    Catalog {},
    Events {},
    /// Turn a recipe into commits, atomically. Accepts Fondue JSON, a schema.org
    /// Recipe, JSON-LD that contains one Recipe, or HTML whose only Recipe is
    /// an `application/ld+json` block.
    /// With `id`, the events are named `<id>-<n>`, so a device can give them
    /// names no other event has; `stored` returns them for the household log.
    Import { recipe: Value, cook: String, #[serde(default)] id: Option<String> },
    /// schema.org Recipe JSON-LD. One node, or every preparation and gathering
    /// on the log when `node` is omitted.
    Export { #[serde(default)] node: Option<String> },
    /// A cook's session (empty if they have none).
    Session { cook: String },
    /// The recipes on a cook's grocery list (empty if they have none).
    Shop { cook: String },
    /// The ingredients for a cook's grocery list, or for `list` when given.
    Grocery { cook: String, #[serde(default)] list: Option<Vec<ShopLine>>, #[serde(default)] profile: Option<Profile> },
    /// One spelling for a scanned or typed barcode, or why it is not one.
    Barcode { code: String, #[serde(default)] format: Option<String> },
    /// Fold a scan log (kept apart from the recipe log) and match each scan
    /// against `wanted`, or else the cook's grocery list. Changes nothing.
    Scans { events: Vec<Value>, cook: String, #[serde(default)] wanted: Option<Vec<Wanted>> },
    /// What one recipe would put on the shared shopping list.
    Contribution { cook: String, recipe: String, batches: f64 },
    /// Fold the shared shopping list's log. With `code`, also say which row a
    /// scanned barcode is, using `scans` for what the code is. Changes nothing.
    Shopping { events: Vec<Value>, #[serde(default)] code: Option<String>, #[serde(default)] scans: Vec<Value> },
    Profile { cook: String },
    Canons {},
    /// Every recorded edit, oldest first, with whether its Undo can run now.
    Edits {},
    /// A content id for a seed log, stored next to the saved log so a newer seed can be noticed.
    SeedId { events: Value },
    /// Load `seed`, then replay what the visitor added after the first `saved_seed_len`
    /// events of `saved`: their imported and saved recipes, and their `pref`, `cook_log`,
    /// `time_log`, `session`, `shop`, `edit` and `undo` events. See `rebase`.
    Rebase { seed: Vec<Value>, saved: Vec<Value>, #[serde(default)] saved_seed_len: Option<usize> },
    /// How long cooks said one recipe's steps really took.
    Times { node: NodeId },
}

/// The two commands that carry the household log. Their events stay as text
/// until each is parsed on its own, so they are not variants of `Cmd`.
#[derive(Deserialize)]
struct Op<'a> {
    #[serde(borrow)]
    op: Cow<'a, str>,
}

/// Replace the log with `seed` plus the household's recipe events, in the
/// household's order. Events that do not fit are skipped and named.
#[derive(Deserialize)]
struct Merge<'a> {
    seed: Vec<Value>,
    #[serde(borrow)]
    events: Vec<&'a RawValue>,
}

/// What the household's events add up to: the grocery list, the trip's scans,
/// receipt corrections and feature flags. With `code`, also which row that
/// barcode is. Changes nothing.
#[derive(Deserialize)]
struct Household<'a> {
    cook: String,
    #[serde(borrow)]
    events: Vec<&'a RawValue>,
    #[serde(default)]
    code: Option<String>,
}

fn args<'a, T: Deserialize<'a>>(input: &'a str) -> Result<T, String> {
    serde_json::from_str(input).map_err(|e| format!("bad command: {}", e))
}

#[derive(Default)]
pub struct Engine {
    pub state: State,
}

impl Engine {
    pub fn call(&mut self, input: &str) -> String {
        let out = match args::<Op>(input).as_ref().map(|o| &*o.op) {
            Ok("merge") => args(input).and_then(|c| self.merge(c)),
            Ok("household") => args(input).and_then(|c| self.household(c)),
            _ => args(input).and_then(|c| self.run(c)),
        };
        match out {
            Ok(v) => json!({ "ok": true, "data": v }).to_string(),
            Err(e) => json!({ "ok": false, "error": e }).to_string(),
        }
    }

    fn profile(&self, cook: &str, over: Option<Profile>) -> Profile {
        over.or_else(|| self.state.profiles.get(cook).cloned()).unwrap_or(Profile { cook: cook.into(), ..Default::default() })
    }

    fn merge(&mut self, cmd: Merge) -> Result<Value, String> {
        let m = crate::household::merge(cmd.seed, read_envelopes(&cmd.events))?;
        self.state = m.state;
        Ok(json!({ "applied": m.applied, "skipped": m.skipped, "events": self.state.log.len() }))
    }

    fn household(&mut self, cmd: Household) -> Result<Value, String> {
        let out = crate::household::project(read_envelopes(&cmd.events), &self.state, &cmd.cook, cmd.code.as_deref())?;
        serde_json::to_value(out).map_err(|e| e.to_string())
    }

    fn run(&mut self, cmd: Cmd) -> Result<Value, String> {
        match cmd {
            Cmd::Load { events } => {
                let n = events.len();
                self.state = State::from_log(read_log(events)?)?;
                Ok(json!({ "events": n, "revisions": self.state.revs.len() }))
            }
            Cmd::Append { mut event } => {
                let id: Option<EventId> = match event.as_object_mut().and_then(|m| m.remove("id")) {
                    Some(Value::String(id)) => Some(id),
                    Some(_) => return Err("id: must be a string".into()),
                    None => None,
                };
                let event: Event = serde_json::from_value(event).map_err(|e| format!("bad command: {}", e))?;
                if let Some(at) = id.as_deref().and_then(|id| self.state.position(id)) {
                    return Ok(json!({ "applied": "already applied", "seq": at, "id": id, "duplicate": true }));
                }
                // `apply_as` leaves the state as it was when it refuses.
                let msg = self.state.apply_as(event, id)?;
                let seq = self.state.log.len() - 1;
                let id = &self.state.ids[seq];
                // The stored form (aliases resolved) is what goes to other devices.
                Ok(json!({ "applied": msg, "seq": seq, "id": id, "event": crate::state::with_id(&self.state.log[seq], id) }))
            }
            Cmd::View { root, cook, profile } => {
                let p = self.profile(&cook, profile);
                let mut r = Resolver::new(&self.state, &p);
                let tree = r.resolve_root(&root)?;
                let lk = lock(&tree);
                Ok(json!({ "tree": tree, "lock": lk, "profile": p }))
            }
            Cmd::Portal { concept, cook, profile } => {
                let p = self.profile(&cook, profile);
                Ok(serde_json::to_value(portal(&self.state, &p, &concept)).unwrap())
            }
            Cmd::Diff { a, b } => Ok(json!(diff(&self.state, &a, &b)?)),
            Cmd::Get { rev } => {
                let r = self.state.revs.get(&rev).ok_or_else(|| format!("unknown rev {}", rev))?;
                Ok(serde_json::to_value(r).unwrap())
            }
            Cmd::Catalog {} => {
                let mut items = vec![];
                for (node, revs) in &self.state.node_revs {
                    let tip = revs.last().unwrap();
                    let r = &self.state.revs[tip];
                    items.push(json!({
                        "node": node, "kind": r.body.kind(), "name": r.body.name(),
                        "implements": r.body.implements(), "revs": revs.len(),
                        "tips": self.state.tips(node),
                    }));
                }
                Ok(json!(items))
            }
            Cmd::Import { recipe, cook, id } => self.import(&recipe, &cook, id.as_deref()),
            Cmd::Export { node } => self.export(node.as_deref()),
            Cmd::Session { cook } => Ok(serde_json::to_value(self.state.sessions.get(&cook).cloned().unwrap_or_default()).unwrap()),
            Cmd::Shop { cook } => Ok(serde_json::to_value(self.state.shops.get(&cook).cloned().unwrap_or_default()).unwrap()),
            Cmd::Grocery { cook, list, profile } => {
                let p = self.profile(&cook, profile);
                let list = list.or_else(|| self.state.shops.get(&cook).cloned()).unwrap_or_default();
                Ok(serde_json::to_value(grocery(&self.state, &p, &list)).unwrap())
            }
            Cmd::Barcode { code, format } => {
                scanner_built()?;
                Ok(json!(scan::barcode(&code, format.as_deref())?))
            }
            Cmd::Scans { events, cook, wanted } => {
                scanner_built()?;
                let wanted = wanted.unwrap_or_else(|| {
                    let p = self.profile(&cook, None);
                    let list = self.state.shops.get(&cook).cloned().unwrap_or_default();
                    grocery(&self.state, &p, &list).items.into_iter().map(|i| Wanted { key: i.key, name: i.name }).collect()
                });
                Ok(serde_json::to_value(scan::project(&scan::read_log(events)?, &wanted)?).unwrap())
            }
            Cmd::Contribution { cook, recipe, batches } => {
                if !(batches > 0.0 && batches <= 100.0) {
                    return Err("batches: must be a number above 0, at most 100".into());
                }
                let p = self.profile(&cook, None);
                Ok(serde_json::to_value(contribution(&self.state, &p, &ShopLine { recipe, batches })?).unwrap())
            }
            Cmd::Shopping { events, code, scans } => {
                let found = match &code {
                    Some(c) => scan::project(&scan::read_log(scans)?, &[])?.products.remove(c),
                    None => None,
                };
                Ok(serde_json::to_value(shopping::project(&events, code.as_deref(), found.as_ref())).unwrap())
            }
            Cmd::Events {} => Ok(Value::Array(self.state.events())),
            Cmd::Profile { cook } => Ok(serde_json::to_value(self.profile(&cook, None)).unwrap()),
            Cmd::Edits {} => {
                let st = &self.state;
                let out: Vec<Value> = st.log.iter().enumerate().filter_map(|(seq, ev)| match ev {
                    Event::Edit { by, text, undo, .. } => {
                        let id = &st.ids[seq];
                        let check = st.check_undo(id);
                        let undone = st.undone.contains(id);
                        Some(json!({ "seq": seq, "id": id, "by": by, "text": text, "can_undo": !undo.is_empty(), "undone": undone,
                                     "stale": !undo.is_empty() && !undone && check.is_err(), "reason": check.err() }))
                    }
                    _ => None,
                }).collect();
                Ok(json!(out))
            }
            Cmd::SeedId { events } => Ok(json!(crate::state::digest(&events))),
            Cmd::Rebase { seed, saved, saved_seed_len } => {
                let r = crate::rebase::rebase(seed, saved, saved_seed_len)?;
                self.state = r.state;
                Ok(json!({ "replayed": r.replayed, "skipped": r.skipped, "events": self.state.log.len() }))
            }
            Cmd::Times { node } => Ok(serde_json::to_value(self.state.times.iter().filter(|t| t.node == node).collect::<Vec<_>>()).unwrap()),
            Cmd::Canons {} => Ok(serde_json::to_value(&self.state.canons).unwrap()),
        }
    }

    /// Validate a recipe, build every event it needs, and apply them to a copy.
    /// Only a fully applied recipe replaces the state, so a refusal appends nothing.
    /// Errors name the bad field ("steps[2].verb: missing").
    fn import(&mut self, recipe: &Value, cook: &str, prefix: Option<&str>) -> Result<Value, String> {
        let native = crate::schema::normalize_import(recipe)?;
        let r = parse_recipe(&native)?;
        let node = format!("p:{}", r.id);
        let st = &self.state;
        if let Some(first) = st.node_revs.get(&node).and_then(|v| v.first()) {
            if !st.revs[first].msg.starts_with(IMPORT_MSG) {
                return Err(format!("id: {} is already a built-in recipe", r.id));
            }
            if st.revs[first].body.kind() != "preparation" {
                return Err(format!("id: {} is already in use", r.id));
            }
        }
        let mut events: Vec<Event> = vec![];
        let mut made: Vec<String> = vec![];
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut ensure = |events: &mut Vec<Event>, made: &mut Vec<String>, id: &str, body: Body, field: &str, st: &State| -> Result<(), String> {
            if st.node_revs.contains_key(id) || !seen.insert(id.to_string()) {
                return Ok(());
            }
            let _ = field;
            made.push(id.to_string());
            events.push(Event::Commit { node: id.into(), parent: None, author: cook.into(), msg: format!("{}{}", IMPORT_MSG, r.title), body, forked_from: None });
            Ok(())
        };
        let mut slots = vec![];
        for (i, s) in r.slots.iter().enumerate() {
            if let Some(k) = st.node_revs.get(&s.concept).map(|_| st.revs[&st.node_revs[&s.concept][0]].body.kind()) {
                if k != "concept" {
                    return Err(format!("slots[{}].concept: {} is a {}, not a concept", i, s.concept, k));
                }
            }
            ensure(&mut events, &mut made, &s.concept, Body::Concept(ConceptBody { name: pretty(&s.concept), extends: None, note: String::new() }), "concept", st)?;
            if let Some(b) = &s.bind {
                if let Some(first) = st.node_revs.get(b) {
                    let body = &st.revs[&first[0]].body;
                    if !matches!(body, Body::Item(_) | Body::Preparation(_)) || !st.implements(body, &s.concept) {
                        return Err(format!("slots[{}].bind: {} does not implement {}", i, b, s.concept));
                    }
                } else if b.starts_with("i:") {
                    ensure(&mut events, &mut made, b, Body::Item(ItemBody { name: pretty(b), implements: vec![s.concept.clone()], facts: Facts::new(), brand: None, source: None }), "bind", st)?;
                } else {
                    return Err(format!("slots[{}].bind: unknown recipe {}", i, b));
                }
            }
            slots.push(Slot { id: s.id.clone(), role: s.role.clone(), concept: s.concept.clone(), qty: s.qty.clone(), bind: s.bind.clone().map(|n| Pin { node: n, rev: None }) });
        }
        let body = Body::Preparation(PrepBody {
            name: r.title.clone(),
            implements: vec![],
            yields: r.serves.clone(),
            facts: Facts::new(),
            slots,
            steps: r.steps.clone(),
            variants: vec![],
        });
        let prev = st.head("main", &node).cloned();
        let same = prev.as_ref().map(|p| st.revs[p].body == body).unwrap_or(false);
        // The same text seen before (a load that was taken back, then repeated) points main at it
        // again; committing it a second time would be refused as an identical commit.
        let earlier = st.node_revs.get(&node).and_then(|v| v.iter().rev().find(|r| st.revs[*r].body == body)).cloned();
        if !same {
            match earlier {
                Some(rev) => events.push(Event::Head { scope: "main".into(), node: node.clone(), rev, by: cook.into() }),
                None => events.push(Event::Commit { node: node.clone(), parent: prev.clone().map(|_| "^".to_string()), author: cook.into(), msg: format!("{}{}", IMPORT_MSG, r.title), body, forked_from: None }),
            }
        }
        let mut next = self.state.clone();
        for (i, e) in events.into_iter().enumerate() {
            next.apply_as(e, prefix.map(|p| format!("{p}-{i}")))?;
        }
        let rev = next.head("main", &node).cloned().unwrap_or_default();
        let had = self.state.log.len();
        let stored: Vec<Value> = next.log[had..].iter().zip(&next.ids[had..]).map(|(e, id)| crate::state::with_id(e, id)).collect();
        self.state = next;
        Ok(json!({ "node": node, "rev": rev, "prev_rev": prev, "created": made, "events": stored.len(), "unchanged": same, "stored": stored }))
    }

    fn export(&self, node: Option<&str>) -> Result<Value, String> {
        let Some(raw) = node.map(str::trim).filter(|s| !s.is_empty()) else {
            let mut graph = vec![];
            for (id, revs) in &self.state.node_revs {
                let Some(rev) = self.state.head("main", id).or_else(|| revs.last()) else { continue };
                if let Some(doc) = crate::schema::recipe_from_body(&self.state.revs[rev].body) {
                    graph.push(doc);
                }
            }
            return Ok(json!({ "@context": "https://schema.org", "@graph": graph }));
        };
        let id = self.recipe_node(raw)?;
        let rev = self
            .state
            .head("main", &id)
            .or_else(|| self.state.tip(&id))
            .cloned()
            .ok_or_else(|| format!("unknown recipe {raw}"))?;
        crate::schema::recipe_from_body(&self.state.revs[&rev].body).ok_or_else(|| format!("{id} is not a recipe"))
    }

    fn recipe_node(&self, raw: &str) -> Result<String, String> {
        let bare = raw.strip_prefix("p:").or_else(|| raw.strip_prefix("g:")).unwrap_or(raw);
        for id in [raw.to_string(), format!("p:{bare}"), format!("g:{bare}")] {
            let Some(rev) = self.state.head("main", &id).or_else(|| self.state.tip(&id)) else { continue };
            if crate::schema::recipe_from_body(&self.state.revs[rev].body).is_some() {
                return Ok(id);
            }
        }
        Err(format!("unknown recipe {raw}"))
    }
}

/// Scanning is refused when the build leaves it out (Cargo feature `scanner`).
fn scanner_built() -> Result<(), String> {
    if crate::flags::FeatureFlag::Scanner.info().compiled {
        Ok(())
    } else {
        Err("this build has no barcode scanning".into())
    }
}

/// Marks revisions written by `import`, so a re-import may replace them but never a built-in recipe.
const IMPORT_MSG: &str = "import: ";

struct RecipeIn {
    id: String,
    title: String,
    serves: String,
    slots: Vec<SlotIn>,
    steps: Vec<Step>,
}

struct SlotIn {
    id: String,
    role: String,
    concept: String,
    qty: String,
    bind: Option<String>,
}

fn pretty(id: &str) -> String {
    let s = id.split_once(':').map(|x| x.1).unwrap_or(id).replace('-', " ");
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

fn field<'a>(o: &'a serde_json::Map<String, Value>, path: &str, key: &str) -> Result<&'a Value, String> {
    o.get(key).filter(|v| !v.is_null()).ok_or_else(|| format!("{}{}: missing", path, key))
}

fn text(o: &serde_json::Map<String, Value>, path: &str, key: &str, allow_empty: bool) -> Result<String, String> {
    match field(o, path, key)? {
        Value::String(s) if allow_empty || !s.trim().is_empty() => Ok(s.clone()),
        Value::String(_) => Err(format!("{}{}: must not be empty", path, key)),
        _ => Err(format!("{}{}: must be a string", path, key)),
    }
}

fn node_id(path: &str, key: &str, v: &str, prefixes: &[&str]) -> Result<(), String> {
    let ok = prefixes.iter().any(|p| v.strip_prefix(p).map(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')).unwrap_or(false));
    if ok {
        Ok(())
    } else {
        Err(format!("{}{}: {:?} must look like {}lower-case-name", path, key, v, prefixes.join(" or ")))
    }
}

fn parse_recipe(v: &Value) -> Result<RecipeIn, String> {
    let o = v.as_object().ok_or("recipe: must be a JSON object")?;
    let id = text(o, "", "id", false)?;
    let id = id.strip_prefix("p:").unwrap_or(&id).to_string();
    node_id("", "id", &format!("p:{}", id), &["p:"])?;
    let title = text(o, "", "title", false)?;
    let serves = match o.get("serves") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(_) => return Err("serves: must be a string".into()),
    };
    let slots_v = field(o, "", "slots")?.as_array().ok_or("slots: must be a list")?;
    let steps_v = field(o, "", "steps")?.as_array().ok_or("steps: must be a list")?;
    if steps_v.is_empty() {
        return Err("steps: must have at least one step".into());
    }
    let mut slots: Vec<SlotIn> = vec![];
    for (i, sv) in slots_v.iter().enumerate() {
        let path = format!("slots[{}].", i);
        let so = sv.as_object().ok_or(format!("slots[{}]: must be an object", i))?;
        let sid = text(so, &path, "id", false)?;
        if slots.iter().any(|s| s.id == sid) {
            return Err(format!("{}id: {:?} is used twice", path, sid));
        }
        let concept = text(so, &path, "concept", false)?;
        node_id(&path, "concept", &concept, &["c:"])?;
        let bind = match so.get("bind") {
            None | Some(Value::Null) => None,
            Some(Value::String(b)) => {
                node_id(&path, "bind", b, &["i:", "p:"])?;
                Some(b.clone())
            }
            Some(_) => return Err(format!("{}bind: must be a string", path)),
        };
        slots.push(SlotIn { id: sid, role: text(so, &path, "role", false)?, concept, qty: text(so, &path, "qty", true)?, bind });
    }
    let mut steps = vec![];
    for (i, sv) in steps_v.iter().enumerate() {
        let path = format!("steps[{}].", i);
        let so = sv.as_object().ok_or(format!("steps[{}]: must be an object", i))?;
        let mins = field(so, &path, "mins")?.as_f64().filter(|m| *m >= 0.0 && m.is_finite()).ok_or(format!("{}mins: must be a number of minutes, 0 or more", path))?;
        let attend = field(so, &path, "attend")?.as_bool().ok_or(format!("{}attend: must be true or false", path))?;
        let uses_v = field(so, &path, "uses")?.as_array().ok_or(format!("{}uses: must be a list of slot ids", path))?;
        let mut uses = vec![];
        for (j, u) in uses_v.iter().enumerate() {
            let u = u.as_str().ok_or(format!("{}uses[{}]: must be a string", path, j))?;
            if !slots.iter().any(|s| s.id == u) {
                return Err(format!("{}uses[{}]: no slot named {:?}", path, j, u));
            }
            uses.push(u.to_string());
        }
        let why = match so.get("why") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(w)) => w.trim().to_string(),
            Some(_) => return Err(format!("{}why: must be a string", path)),
        };
        let estimate = match so.get("estimate") {
            None | Some(Value::Null) => None,
            Some(e) => Some(serde_json::from_value::<Estimate>(e.clone()).map_err(|_| format!("{}estimate: must be {{ \"low\": minutes, \"high\": minutes }}", path))?),
        };
        let step = Step { verb: text(so, &path, "verb", false)?, text: text(so, &path, "text", false)?, mins, attend, uses, cue: text(so, &path, "cue", true)?, why, estimate };
        step.check_time().map_err(|e| format!("{}estimate: {}", path, e))?;
        steps.push(step);
    }
    Ok(RecipeIn { id, title, serves, slots, steps })
}
