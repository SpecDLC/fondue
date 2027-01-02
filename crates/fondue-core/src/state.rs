//! The event log and the projection folded from it. Nothing here is edited in
//! place: every change is an appended event, and `State` is rebuilt by replay.
//!
//! Events may be written with revision aliases; `apply` resolves them and the
//! log stores the concrete event, so replay never depends on alias semantics.
//!   "^"      the node's main head (its newest revision if main has none)
//!   "@tip"   the node's newest revision
//!   "@first" the node's first revision

use crate::model::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Names one event, on every device that holds it. The device that makes an
/// event picks a random one; an event that arrives without one (the seed, a log
/// saved before events had ids) gets one derived from its content, the same
/// everywhere. Undo, Retract and scan decisions point at these, never at a
/// position, so logs from two phones can be merged in any arrival order.
pub type EventId = String;

/// Bump when the hashed shape of a revision changes. Part of every content id.
pub const SCHEMA: &str = "fondue/1";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Event {
    /// Add a revision to a node. The revision id is a content hash.
    Commit {
        node: NodeId,
        #[serde(default)]
        parent: Option<RevId>,
        author: String,
        #[serde(default)]
        msg: String,
        body: Body,
        #[serde(default)]
        forked_from: Option<Pin>,
    },
    /// Point a scope's head at a revision. Scopes: "main", "canon:<id>", "cook:<id>".
    Head {
        scope: String,
        node: NodeId,
        rev: RevId,
        #[serde(default)]
        by: String,
    },
    /// Publish or replace a canon definition.
    Canon { canon: Canon, author: String },
    /// Replace a cook's whole profile (bulk import). Prefer `Pref` for edits.
    Profile {
        profile: Profile,
        #[serde(default)]
        by: String,
    },
    /// Change one field of a cook's profile. Two devices editing different
    /// fields no longer overwrite each other.
    Pref { cook: String, set: PrefOp },
    /// An outcome: someone cooked a revision and rated it.
    CookLog {
        cook: String,
        node: NodeId,
        rev: RevId,
        rating: u8,
        #[serde(default)]
        note: String,
    },
    /// Evidence or a decorator attached without changing the revision.
    Label { node: NodeId, rev: RevId, label: String, by: String },
    /// Make a revision visible in the public portal.
    Publish { node: NodeId, rev: RevId, by: String },
    /// Where a cook is in the kitchen right now: the open recipe, the step they
    /// are on, running timers. Replaces the cook's whole session, so undoing a
    /// move is appending the earlier session. `Pref` stays for lasting settings.
    Session { cook: String, session: Session },
    /// What is on a cook's grocery list: which recipes, and how many batches of
    /// each. Replaces the whole list, so undoing a change is appending the
    /// earlier list. The ingredients are projected from it, never stored.
    Shop { cook: String, list: Vec<ShopLine> },
    /// How long a cook found something really took: one step, named by its own
    /// words, or the whole recipe when `step` is empty. This is the record that
    /// estimates are checked against.
    TimeLog {
        cook: String,
        node: NodeId,
        rev: RevId,
        #[serde(default)]
        step: String,
        mins: f64,
        #[serde(default)]
        note: String,
    },
    /// Take back a `CookLog` or a `TimeLog` by its event id. The log itself is
    /// never edited: this event removes the record from the projection.
    Retract { retracts: EventId, by: String },
    /// Names one edit, made by hand or by an agent, and the events that put it
    /// back. Appended right after the edit's own events. `after` is filled in by
    /// the engine: the value each undo event's field held once the edit was made,
    /// so a later Undo can tell whether that field has changed since.
    Edit {
        by: String,
        text: String,
        #[serde(default)]
        undo: Vec<Event>,
        #[serde(default)]
        after: Vec<Value>,
    },
    /// Reverse the edit recorded by the event `undoes` by applying its undo events. One
    /// labeled event; the log only grows. Refused if that edit was already
    /// undone, or if any field it set has changed since.
    Undo { undoes: EventId, by: String },
}

/// Equality that reads 2 and 2.0 as one number: a saved log passes through
/// JavaScript, which writes both as 2.
fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same_value(x, y)),
        (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same_value(v, w))),
        _ => a == b,
    }
}

fn field_name(ev: &Event) -> &'static str {
    match ev {
        Event::Pref { set: PrefOp::Pantry { .. }, .. } => "that pantry item",
        Event::Pref { set: PrefOp::Choose { .. }, .. } => "that pick",
        Event::Pref { set: PrefOp::Dial { .. }, .. } => "the rules setting",
        Event::Pref { set: PrefOp::Canons { .. }, .. } => "the house style",
        Event::Pref { set: PrefOp::Know { .. }, .. } => "that \"I know this\" setting",
        Event::Session { .. } => "the cook in progress",
        Event::Shop { .. } => "your grocery list",
        Event::Head { .. } => "that recipe's version",
        Event::Retract { .. } => "that record",
        _ => "something it changed",
    }
}

/// One recipe on a grocery list.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ShopLine {
    pub recipe: NodeId,
    /// How many times the recipe's own yield. Above 0, at most `MAX_BATCHES`.
    pub batches: f64,
}

pub const MAX_BATCHES: f64 = 100.0;
pub const MAX_SHOP_LINES: usize = 50;

/// A cook's moment-to-moment state. Not a kitchen setting.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct Session {
    /// The recipe currently open.
    #[serde(default)]
    pub recipe: Option<NodeId>,
    /// A cook is in progress.
    #[serde(default)]
    pub active: bool,
    /// Zero-based position in the flattened step sequence.
    #[serde(default)]
    pub step: usize,
    /// Free text the cook gave ("6:30 PM"). Stored, never computed on.
    #[serde(default)]
    pub serve_at: Option<String>,
    #[serde(default)]
    pub timers: Vec<Timer>,
    /// Recipes the cook took back; hidden from the catalog views.
    #[serde(default)]
    pub retired: Vec<NodeId>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Timer {
    pub id: String,
    pub step: usize,
    pub label: String,
    pub mins: f64,
    /// Epoch milliseconds when it started. The caller supplies it: the engine has no clock.
    pub at: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum PrefOp {
    Dial { dial: Dial },
    Canons { canons: Vec<String> },
    /// `node: null` clears the pantry entry.
    Pantry { concept: NodeId, #[serde(default)] node: Option<NodeId> },
    Know { concept: NodeId, on: bool },
    /// `node: null` clears the choice.
    Choose { key: String, #[serde(default)] node: Option<NodeId> },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct CookLogRec {
    pub id: EventId,
    pub cook: String,
    pub node: NodeId,
    pub rev: RevId,
    pub rating: u8,
    pub note: String,
    pub seq: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct TimeRec {
    pub id: EventId,
    pub cook: String,
    pub node: NodeId,
    pub rev: RevId,
    /// The step's text, or empty for the whole recipe.
    pub step: String,
    pub mins: f64,
    pub note: String,
    pub seq: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LabelRec {
    pub node: NodeId,
    pub rev: RevId,
    pub label: String,
    pub by: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct State {
    /// The log as stored: aliases already resolved to concrete ids.
    pub log: Vec<Event>,
    /// `ids[i]` names `log[i]`.
    pub ids: Vec<EventId>,
    #[serde(skip)]
    positions: BTreeMap<EventId, usize>,
    pub revs: BTreeMap<RevId, Revision>,
    /// Revisions per node, in log order.
    pub node_revs: BTreeMap<NodeId, Vec<RevId>>,
    /// scope -> node -> rev
    pub heads: BTreeMap<String, BTreeMap<NodeId, RevId>>,
    pub canons: BTreeMap<String, Canon>,
    pub profiles: BTreeMap<String, Profile>,
    pub logs: Vec<CookLogRec>,
    /// Recorded times, oldest first.
    pub times: Vec<TimeRec>,
    pub labels: Vec<LabelRec>,
    pub published: BTreeSet<RevId>,
    pub sessions: BTreeMap<String, Session>,
    /// Each cook's grocery list.
    pub shops: BTreeMap<String, Vec<ShopLine>>,
    /// Ids of `Edit` records that have been undone.
    pub undone: BTreeSet<EventId>,
}

// ---------- content ids ----------

fn fnv1a(bytes: &[u8], basis: u64) -> u64 {
    let mut h = basis;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Drop nulls, empty strings and empty containers, so adding a new optional
/// field with an empty default does not change existing ids.
fn prune(v: &Value) -> Option<Value> {
    match v {
        Value::Null => None,
        Value::String(s) if s.is_empty() => None,
        Value::Array(a) => {
            // Array positions are meaningful (steps, slots): keep pruned entries as null.
            if a.is_empty() {
                None
            } else {
                Some(Value::Array(a.iter().map(|x| prune(x).unwrap_or(Value::Null)).collect()))
            }
        }
        Value::Object(m) => {
            let out: serde_json::Map<String, Value> = m.iter().filter_map(|(k, x)| prune(x).map(|p| (k.clone(), p))).collect();
            if out.is_empty() {
                None
            } else {
                Some(Value::Object(out))
            }
        }
        other => Some(other.clone()),
    }
}

/// Canonical JSON: keys sorted explicitly (independent of serde_json's
/// `preserve_order` feature), no whitespace.
fn write_canonical(v: &Value, out: &mut String) {
    match v {
        Value::Object(m) => {
            out.push('{');
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).unwrap());
                out.push(':');
                write_canonical(&m[*k], out);
            }
            out.push('}');
        }
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(x, out);
            }
            out.push(']');
        }
        other => out.push_str(&serde_json::to_string(other).unwrap()),
    }
}

/// A short content id for any JSON value (used for the seed id).
pub fn digest(v: &Value) -> String {
    let c = canonical_json(v);
    format!("{:016x}{:016x}", fnv1a(c.as_bytes(), 0xcbf29ce484222325), fnv1a(c.as_bytes(), 0x84222325cbf29ce4))
}

pub fn canonical_json(v: &Value) -> String {
    let mut s = String::new();
    write_canonical(&prune(v).unwrap_or(Value::Null), &mut s);
    s
}

/// 128-bit id from two FNV-1a passes. A placeholder for blake3; the canonical
/// encoding and schema tag are the parts meant to last.
pub fn content_id(node: &str, parent: &Option<RevId>, author: &str, msg: &str, body: &Body, forked: &Option<Pin>) -> RevId {
    let v = serde_json::json!({
        "schema": SCHEMA, "node": node, "parent": parent, "author": author,
        "msg": msg, "body": body, "forked_from": forked,
    });
    let c = canonical_json(&v);
    format!("{:016x}{:016x}", fnv1a(c.as_bytes(), 0xcbf29ce484222325), fnv1a(c.as_bytes(), 0x84222325cbf29ce4))
}

/// One event of a saved log with its id.
#[derive(Clone, Debug, PartialEq)]
pub struct Logged {
    pub id: EventId,
    pub event: Event,
}

fn derived_id(ev: &Event) -> EventId {
    format!("h{}", digest(&serde_json::to_value(ev).unwrap_or(Value::Null)))
}

fn numbered(base: &str, n: usize) -> EventId {
    if n == 1 { base.to_string() } else { format!("{base}-{n}") }
}

pub fn check_id(id: &str) -> Result<(), String> {
    if (8..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        Ok(())
    } else {
        Err(format!("id: {:?} must be 8 to 64 letters, digits, - or _", id))
    }
}

pub fn with_id(ev: &Event, id: &str) -> Value {
    let mut v = serde_json::to_value(ev).unwrap_or(Value::Null);
    if let Value::Object(m) = &mut v {
        m.insert("id".into(), Value::String(id.into()));
    }
    v
}

/// Point a reference saved as a log position at the id of the event that was there.
fn by_position(v: &mut Value, ids: &[EventId]) {
    let Some(m) = v.as_object_mut() else { return };
    match m.get("type").and_then(Value::as_str) {
        Some("undo") => {
            if let Some(n) = m.get("undoes").and_then(Value::as_u64) {
                m.insert("undoes".into(), Value::String(position_ref(ids, n)));
            }
        }
        Some("retract") => {
            if let Some(n) = m.remove("seq").and_then(|x| x.as_u64()) {
                m.insert("retracts".into(), Value::String(position_ref(ids, n)));
            }
        }
        Some("edit") => {
            if let Some(undo) = m.get_mut("undo").and_then(Value::as_array_mut) {
                for u in undo {
                    by_position(u, ids);
                }
            }
        }
        _ => {}
    }
}

fn position_ref(ids: &[EventId], n: u64) -> EventId {
    usize::try_from(n).ok().and_then(|n| ids.get(n).cloned()).unwrap_or_else(|| format!("no-event-{n}"))
}

/// Read a saved log: each event's id (given, or derived from its content), with
/// old position references turned into ids. A repeated id is dropped.
pub fn read_log(values: Vec<Value>) -> Result<Vec<Logged>, String> {
    let mut ids: Vec<EventId> = vec![];
    let mut seen: BTreeSet<EventId> = BTreeSet::new();
    let mut out = vec![];
    for (i, mut v) in values.into_iter().enumerate() {
        let given = match v.as_object_mut().and_then(|m| m.remove("id")) {
            Some(Value::String(id)) => {
                check_id(&id).map_err(|e| format!("event {i}: {e}"))?;
                Some(id)
            }
            Some(_) => return Err(format!("event {i}: id: must be a string")),
            None => None,
        };
        by_position(&mut v, &ids);
        let event: Event = serde_json::from_value(v).map_err(|e| format!("event {i}: {e}"))?;
        let id = given.unwrap_or_else(|| {
            let base = derived_id(&event);
            (1..).map(|n| numbered(&base, n)).find(|id| !seen.contains(id)).unwrap_or(base)
        });
        ids.push(id.clone());
        if seen.insert(id.clone()) {
            out.push(Logged { id, event });
        }
    }
    Ok(out)
}

impl State {
    pub fn from_events(events: Vec<Event>) -> Result<State, String> {
        let mut s = State::default();
        for (i, e) in events.into_iter().enumerate() {
            s.apply(e).map_err(|err| format!("event {}: {}", i, err))?;
        }
        Ok(s)
    }

    /// Replay a log read by `read_log`. Refuses the whole log if any event is refused.
    pub fn from_log(log: Vec<Logged>) -> Result<State, String> {
        let mut s = State::default();
        for (i, l) in log.into_iter().enumerate() {
            s.apply_as(l.event, Some(l.id)).map_err(|err| format!("event {}: {}", i, err))?;
        }
        Ok(s)
    }

    /// The log as it is saved and sent: each event with its id.
    pub fn events(&self) -> Vec<Value> {
        self.log.iter().zip(&self.ids).map(|(e, id)| with_id(e, id)).collect()
    }

    pub fn tip(&self, node: &str) -> Option<&RevId> {
        self.node_revs.get(node).and_then(|v| v.last())
    }

    pub fn head(&self, scope: &str, node: &str) -> Option<&RevId> {
        self.heads.get(scope).and_then(|m| m.get(node))
    }

    /// Divergent tips: revisions of a node that no other revision names as parent.
    pub fn tips(&self, node: &str) -> Vec<RevId> {
        let revs = match self.node_revs.get(node) {
            Some(v) => v,
            None => return vec![],
        };
        let parents: BTreeSet<&RevId> = revs.iter().filter_map(|r| self.revs[r].parent.as_ref()).collect();
        revs.iter().filter(|r| !parents.contains(r)).cloned().collect()
    }

    /// Resolve "^", "@tip", "@first"; check a concrete id belongs to `node`.
    pub fn resolve_rev(&self, node: &str, rev: &str) -> Result<RevId, String> {
        let id = match rev {
            "^" => self.head("main", node).or_else(|| self.tip(node)).cloned(),
            "@tip" => self.tip(node).cloned(),
            "@first" => self.node_revs.get(node).and_then(|v| v.first()).cloned(),
            other => Some(other.to_string()),
        }
        .ok_or_else(|| format!("{} has no revisions", node))?;
        match self.revs.get(&id) {
            Some(r) if r.node == node => Ok(id),
            Some(r) => Err(format!("rev {} belongs to {}, not {}", id, r.node, node)),
            None => Err(format!("unknown rev {} for {}", id, node)),
        }
    }

    fn resolve_pin(&self, p: &Pin) -> Result<Pin, String> {
        if !self.node_revs.contains_key(&p.node) {
            return Err(format!("pin to unknown node {}", p.node));
        }
        Ok(Pin { node: p.node.clone(), rev: match &p.rev { Some(r) => Some(self.resolve_rev(&p.node, r)?), None => None } })
    }

    fn resolve_body_pins(&self, body: &Body) -> Result<Body, String> {
        let mut b = body.clone();
        let slots: Option<&mut Vec<Slot>> = match &mut b {
            Body::Preparation(p) => Some(&mut p.slots),
            Body::Gathering(g) => Some(&mut g.slots),
            _ => None,
        };
        if let Some(slots) = slots {
            for s in slots.iter_mut() {
                if let Some(p) = &s.bind {
                    s.bind = Some(self.resolve_pin(p)?);
                }
            }
        }
        Ok(b)
    }

    /// Where the event `id` sits in the log.
    pub fn position(&self, id: &str) -> Option<usize> {
        self.positions.get(id).copied()
    }

    /// An id for an event that has none: from its content, numbered when the
    /// same content appears again.
    fn free_id(&self, ev: &Event) -> EventId {
        let base = derived_id(ev);
        (1..).map(|n| numbered(&base, n)).find(|id| !self.positions.contains_key(id)).unwrap_or(base)
    }

    fn push(&mut self, id: EventId, ev: Event) {
        self.positions.insert(id.clone(), self.log.len());
        self.ids.push(id);
        self.log.push(ev);
    }

    /// Apply one event with an id derived from it. On error nothing changes.
    /// Returns a short description.
    pub fn apply(&mut self, ev: Event) -> Result<String, String> {
        self.apply_as(ev, None)
    }

    /// Apply one event under `id`. An id already in the log changes nothing, so
    /// the same event can arrive any number of times.
    pub fn apply_as(&mut self, ev: Event, id: Option<EventId>) -> Result<String, String> {
        if let Some(id) = &id {
            check_id(id)?;
            if self.positions.contains_key(id) {
                return Ok(format!("{} is already applied", id));
            }
        }
        let id = id.unwrap_or_else(|| self.free_id(&ev));
        let seq = self.log.len();
        match ev {
            Event::Edit { by, text, undo, after } => {
                if text.trim().is_empty() {
                    return Err("edit: text is missing".into());
                }
                if undo.iter().any(|u| matches!(u, Event::Edit { .. } | Event::Undo { .. })) {
                    return Err("edit: undo events cannot be edits or undos".into());
                }
                // `after` is what the fields held on the device that made the edit. A
                // merge keeps it; an edit made here records it now.
                let after = if after.len() == undo.len() { after } else { undo.iter().map(|u| self.probe(u)).collect() };
                let out = format!("edit by {}: {}", by, text);
                self.push(id, Event::Edit { by, text, undo, after });
                Ok(out)
            }
            Event::Undo { undoes, by } => {
                let (text, undo) = self.check_undo(&undoes)?;
                // Apply the undo events on a scratch copy; keep the projection, not their log entries.
                let mut next = self.clone();
                for u in undo {
                    // A change to the shared list is kept outside this log: the household fold takes it back.
                    if matches!(&u, Event::Retract { retracts, .. } if self.position(retracts).is_none()) {
                        continue;
                    }
                    next.apply(u).map_err(|e| format!("This can't be undone: {}. Nothing was changed.", e))?;
                }
                next.log.truncate(seq);
                next.ids.truncate(seq);
                next.positions.retain(|_, at| *at < seq);
                next.undone.insert(undoes.clone());
                *self = next;
                let out = format!("undo: {}", text);
                self.push(id, Event::Undo { undoes, by });
                Ok(out)
            }
            ev => self.apply_plain(ev, id, seq),
        }
    }

    /// The current value of the field an undo event would write, or null for
    /// events that write no single field.
    pub fn probe(&self, ev: &Event) -> Value {
        use serde_json::json;
        match ev {
            Event::Pref { cook, set } => {
                let p = self.profiles.get(cook).cloned().unwrap_or_else(|| Profile { cook: cook.clone(), ..Default::default() });
                match set {
                    PrefOp::Dial { .. } => json!(p.dial),
                    PrefOp::Canons { .. } => json!(p.canons),
                    PrefOp::Pantry { concept, .. } => json!(p.pantry.get(concept)),
                    PrefOp::Know { concept, .. } => json!(p.known.contains(concept)),
                    PrefOp::Choose { key, .. } => json!(p.choices.get(key)),
                }
            }
            Event::Session { cook, .. } => json!(self.sessions.get(cook).cloned().unwrap_or_default()),
            Event::Shop { cook, .. } => json!(self.shops.get(cook).cloned().unwrap_or_default()),
            Event::Head { scope, node, .. } => json!(self.heads.get(scope).and_then(|m| m.get(node))),
            Event::Retract { retracts, .. } => json!(self.logs.iter().any(|l| l.id == *retracts) || self.times.iter().any(|t| t.id == *retracts)),
            _ => Value::Null,
        }
    }

    /// Why the edit `id` can't be undone now, in plain words, or its text and undo events.
    pub fn check_undo(&self, id: &str) -> Result<(String, Vec<Event>), String> {
        let (text, undo, after) = match self.position(id).map(|at| &self.log[at]) {
            Some(Event::Edit { text, undo, after, .. }) => (text, undo, after),
            _ => return Err(format!("{} is not an edit that can be undone", id)),
        };
        if undo.is_empty() {
            return Err(format!("\"{}\" can't be undone.", text));
        }
        if self.undone.contains(id) {
            return Err(format!("\"{}\" was already undone.", text));
        }
        for (u, a) in undo.iter().zip(after.iter()) {
            if !same_value(&self.probe(u), a) {
                return Err(format!("\"{}\" can't be undone: {} has changed since. Nothing was changed.", text, field_name(u)));
            }
        }
        Ok((text.clone(), undo.clone()))
    }

    fn apply_plain(&mut self, ev: Event, id: EventId, seq: usize) -> Result<String, String> {
        // Resolve aliases first; `stored` is what goes in the log.
        let stored = match ev {
            Event::Commit { node, parent, author, msg, body, forked_from } => {
                let parent = match parent {
                    Some(p) => Some(self.resolve_rev(&node, &p)?),
                    None => None,
                };
                let body = self.resolve_body_pins(&body)?;
                let forked_from = match forked_from {
                    Some(f) => Some(self.resolve_pin(&f)?),
                    None => None,
                };
                Event::Commit { node, parent, author, msg, body, forked_from }
            }
            Event::Head { scope, node, rev, by } => Event::Head { rev: self.resolve_rev(&node, &rev)?, scope, node, by },
            Event::CookLog { cook, node, rev, rating, note } => Event::CookLog { rev: self.resolve_rev(&node, &rev)?, cook, node, rating, note },
            Event::TimeLog { cook, node, rev, step, mins, note } => Event::TimeLog { rev: self.resolve_rev(&node, &rev)?, cook, node, step, mins, note },
            Event::Label { node, rev, label, by } => Event::Label { rev: self.resolve_rev(&node, &rev)?, node, label, by },
            Event::Publish { node, rev, by } => Event::Publish { rev: self.resolve_rev(&node, &rev)?, node, by },
            Event::Session { cook, session } => {
                if let Some(r) = &session.recipe {
                    if !self.node_revs.contains_key(r) {
                        return Err(format!("session names unknown recipe {}", r));
                    }
                }
                if session.timers.iter().any(|t| t.mins < 0.0 || !t.mins.is_finite()) {
                    return Err("timer mins must be a non-negative number".into());
                }
                Event::Session { cook, session }
            }
            Event::Shop { cook, list } => {
                if list.len() > MAX_SHOP_LINES {
                    return Err(format!("list: at most {} recipes", MAX_SHOP_LINES));
                }
                for (i, line) in list.iter().enumerate() {
                    let kind = self.tip(&line.recipe).map(|r| self.revs[r].body.kind());
                    if !matches!(kind, Some("preparation" | "gathering")) {
                        return Err(format!("list[{}].recipe: unknown recipe {}", i, line.recipe));
                    }
                    if !(line.batches > 0.0 && line.batches <= MAX_BATCHES) {
                        return Err(format!("list[{}].batches: must be above 0 and at most {}", i, MAX_BATCHES));
                    }
                    if list[..i].iter().any(|x| x.recipe == line.recipe) {
                        return Err(format!("list[{}].recipe: {} is on the list twice", i, line.recipe));
                    }
                }
                Event::Shop { cook, list }
            }
            other => other,
        };

        let out = match &stored {
            Event::Commit { node, parent, author, msg, body, forked_from } => {
                if let Some(first) = self.node_revs.get(node).and_then(|v| v.first()) {
                    let k = self.revs[first].body.kind();
                    if k != body.kind() {
                        return Err(format!("{} is a {}; a revision cannot make it a {}", node, k, body.kind()));
                    }
                }
                if parent.is_none() && self.node_revs.contains_key(node) {
                    return Err(format!("{} already exists; a new revision needs a parent", node));
                }
                if let Body::Preparation(p) = body {
                    for s in p.steps.iter().chain(p.variants.iter().flat_map(|v| v.delta.add_steps.iter())) {
                        s.check_time()?;
                    }
                }
                self.check_no_cycle(node, body)?;
                let id = content_id(node, parent, author, msg, body, forked_from);
                if self.revs.contains_key(&id) {
                    return Err(format!("{}@{} already exists (identical commit)", node, short(&id)));
                }
                let main_head = self.head("main", node).cloned();
                let advances_main = main_head.is_none() || main_head.as_ref() == parent.as_ref();
                self.revs.insert(
                    id.clone(),
                    Revision { id: id.clone(), node: node.clone(), parent: parent.clone(), author: author.clone(), msg: msg.clone(), body: body.clone(), forked_from: forked_from.clone(), seq },
                );
                self.node_revs.entry(node.clone()).or_default().push(id.clone());
                if advances_main {
                    self.heads.entry("main".into()).or_default().insert(node.clone(), id.clone());
                    format!("commit {}@{}", node, short(&id))
                } else {
                    format!("commit {}@{} (diverges; main stays at {})", node, short(&id), short(main_head.as_deref().unwrap_or("")))
                }
            }
            Event::Head { scope, node, rev, .. } => {
                // Moving a head changes what un-pinned slots resolve to, so it can close a loop too.
                let body = self.revs[rev].body.clone();
                let mut trial = self.clone();
                trial.heads.entry(scope.clone()).or_default().insert(node.clone(), rev.clone());
                trial.check_no_cycle(node, &body)?;
                self.heads.entry(scope.clone()).or_default().insert(node.clone(), rev.clone());
                format!("head {} {} -> {}", scope, node, short(rev))
            }
            Event::Canon { canon, .. } => {
                self.canons.insert(canon.id.clone(), canon.clone());
                format!("canon {}", canon.id)
            }
            Event::Profile { profile, .. } => {
                self.profiles.insert(profile.cook.clone(), profile.clone());
                format!("profile {}", profile.cook)
            }
            Event::Pref { cook, set } => {
                let p = self.profiles.entry(cook.clone()).or_insert_with(|| Profile { cook: cook.clone(), ..Default::default() });
                match set {
                    PrefOp::Dial { dial } => p.dial = *dial,
                    PrefOp::Canons { canons } => p.canons = canons.clone(),
                    PrefOp::Pantry { concept, node } => match node {
                        Some(n) => {
                            p.pantry.insert(concept.clone(), n.clone());
                        }
                        None => {
                            p.pantry.remove(concept);
                        }
                    },
                    PrefOp::Know { concept, on } => {
                        if *on {
                            p.known.insert(concept.clone());
                        } else {
                            p.known.remove(concept);
                        }
                    }
                    PrefOp::Choose { key, node } => match node {
                        Some(n) => {
                            p.choices.insert(key.clone(), n.clone());
                        }
                        None => {
                            p.choices.remove(key);
                        }
                    },
                }
                format!("pref {} {:?}", cook, set)
            }
            Event::CookLog { cook, node, rev, rating, note } => {
                if !(1..=5).contains(rating) {
                    return Err("rating must be 1–5".into());
                }
                self.logs.push(CookLogRec { id: id.clone(), cook: cook.clone(), node: node.clone(), rev: rev.clone(), rating: *rating, note: note.clone(), seq });
                format!("cook_log {} rated {}@{} {}", cook, node, short(rev), rating)
            }
            Event::TimeLog { cook, node, rev, step, mins, note } => {
                if !(*mins > 0.0 && *mins <= MAX_STEP_MINS) {
                    return Err(format!("mins: must be above 0 and at most {}", MAX_STEP_MINS));
                }
                let body = &self.revs[rev].body;
                let known = match body {
                    Body::Preparation(p) => step.is_empty() || p.steps.iter().chain(p.variants.iter().flat_map(|v| v.delta.add_steps.iter())).any(|s| &s.text == step),
                    Body::Gathering(_) => step.is_empty(),
                    _ => return Err(format!("{} is not a recipe", node)),
                };
                if !known {
                    return Err(format!("step: {} has no step that says {:?}", node, step));
                }
                self.times.push(TimeRec { id: id.clone(), cook: cook.clone(), node: node.clone(), rev: rev.clone(), step: step.clone(), mins: *mins, note: note.clone(), seq });
                format!("time_log {} {}@{} {} min", cook, node, short(rev), mins)
            }
            Event::Label { node, rev, label, by } => {
                self.labels.push(LabelRec { node: node.clone(), rev: rev.clone(), label: label.clone(), by: by.clone() });
                format!("label {}@{} {}", node, short(rev), label)
            }
            Event::Publish { node, rev, .. } => {
                self.published.insert(rev.clone());
                format!("publish {}@{}", node, short(rev))
            }
            Event::Session { cook, session } => {
                self.sessions.insert(cook.clone(), session.clone());
                format!("session {}", cook)
            }
            Event::Shop { cook, list } => {
                self.shops.insert(cook.clone(), list.clone());
                format!("shop {}", cook)
            }
            Event::Retract { retracts, .. } => {
                if !matches!(self.position(retracts).map(|at| &self.log[at]), Some(Event::CookLog { .. } | Event::TimeLog { .. })) {
                    return Err(format!("{} is not a cook_log or a time_log", retracts));
                }
                let before = self.logs.len() + self.times.len();
                self.logs.retain(|l| l.id != *retracts);
                self.times.retain(|t| t.id != *retracts);
                if self.logs.len() + self.times.len() == before {
                    return Err(format!("record {} was already taken back", retracts));
                }
                format!("retract {}", retracts)
            }
            Event::Edit { .. } | Event::Undo { .. } => unreachable!("handled in apply"),
        };
        self.push(id, stored);
        Ok(out)
    }

    /// Every revision an un-pinned or pinned reference to `pin` could resolve
    /// to, for any cook: the pinned rev, or every scope's head plus the tip.
    fn candidates(&self, pin: &Pin) -> Vec<RevId> {
        if let Some(r) = &pin.rev {
            return vec![r.clone()];
        }
        let mut v: BTreeSet<RevId> = self.heads.values().filter_map(|m| m.get(&pin.node).cloned()).collect();
        if let Some(t) = self.tip(&pin.node) {
            v.insert(t.clone());
        }
        v.into_iter().collect()
    }

    /// Composition must stay a DAG for every cook. Follows pinned revisions
    /// and every scope's head, so it is conservative: if any cook could see a
    /// loop through recipe-author pins, the commit or head move is refused.
    /// (Loops a cook closes with their own choices are caught at resolve.)
    fn check_no_cycle(&self, node: &str, body: &Body) -> Result<(), String> {
        let mut stack: Vec<(Pin, Vec<NodeId>)> = body.slots().iter().filter_map(|s| s.bind.clone()).map(|p| { let n = p.node.clone(); (p, vec![node.to_string(), n]) }).collect();
        let mut seen: BTreeSet<RevId> = BTreeSet::new();
        while let Some((pin, path)) = stack.pop() {
            if pin.node == node {
                return Err(format!("composition cycle: {}", path.join(" → ")));
            }
            for rid in self.candidates(&pin) {
                if !seen.insert(rid.clone()) {
                    continue;
                }
                if let Some(r) = self.revs.get(&rid) {
                    for s in r.body.slots() {
                        if let Some(p) = &s.bind {
                            let mut np = path.clone();
                            np.push(p.node.clone());
                            stack.push((p.clone(), np));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Does `body` implement `concept`, directly or through `extends`?
    pub fn implements(&self, body: &Body, concept: &str) -> bool {
        body.implements().iter().any(|c| self.concept_is_a(c, concept))
    }

    pub fn concept_is_a(&self, c: &str, target: &str) -> bool {
        self.concept_chain(c).iter().any(|x| x == target)
    }

    /// `c` followed by everything it extends.
    pub fn concept_chain(&self, c: &str) -> Vec<NodeId> {
        let mut out = vec![];
        let mut cur = Some(c.to_string());
        while let Some(x) = cur {
            if out.contains(&x) || out.len() > 32 {
                break;
            }
            out.push(x.clone());
            cur = self.tip(&x).and_then(|r| match &self.revs[r].body {
                Body::Concept(cb) => cb.extends.clone(),
                _ => None,
            });
        }
        out
    }

    /// (count, average) of ratings on one revision.
    pub fn outcome_rev(&self, rev: &str) -> (usize, f64) {
        avg(self.logs.iter().filter(|l| l.rev == rev).map(|l| l.rating))
    }

    /// (count, average) of ratings across all revisions of a node.
    pub fn outcome_node(&self, node: &str) -> (usize, f64) {
        avg(self.logs.iter().filter(|l| l.node == node).map(|l| l.rating))
    }
}

fn avg(it: impl Iterator<Item = u8>) -> (usize, f64) {
    let rs: Vec<u8> = it.collect();
    if rs.is_empty() {
        (0, 0.0)
    } else {
        (rs.len(), rs.iter().map(|r| *r as f64).sum::<f64>() / rs.len() as f64)
    }
}

pub fn short(id: &str) -> &str {
    &id[..id.len().min(7)]
}
