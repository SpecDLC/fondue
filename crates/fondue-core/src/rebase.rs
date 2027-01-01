//! Moving a visitor's saved log onto a newer seed.
//!
//! The new seed is loaded, then everything the visitor added after their old seed
//! is replayed on top of it: the recipes they imported or saved, and their
//! settings, ratings, cook, grocery list, edits and undos.
//!
//! Revision ids are content hashes, so a recipe that pointed at a built-in
//! revision that has since changed gets a new id when it is replayed. Every later
//! event that named the old revision or a renamed recipe is rewritten to match.
//! Event ids never change, so Undo and Retract need no rewriting.

use crate::model::{Body, NodeId, Pin, RevId};
use crate::state::{content_id, read_log, Event, EventId, Logged, PrefOp, State};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub struct Rebased {
    pub state: State,
    pub replayed: usize,
    /// Visitor events that no longer fit the new seed.
    pub skipped: usize,
}

/// Replays events made on one log onto another.
pub(crate) struct Carry {
    pub(crate) st: State,
    /// Recipes of the visitor's that had to take another id.
    nodes: BTreeMap<NodeId, NodeId>,
    revs: BTreeMap<RevId, RevId>,
}

pub fn rebase(seed: Vec<Value>, saved: Vec<Value>, saved_seed_len: Option<usize>) -> Result<Rebased, String> {
    let (seed, saved) = (read_log(seed)?, read_log(saved)?);
    let old_len = match saved_seed_len {
        Some(n) if n <= saved.len() => n,
        Some(n) => return Err(format!("saved log is shorter than its seed ({} < {})", saved.len(), n)),
        // A log saved before seeds had ids: treat it as seeded if it starts with the same kinds of events.
        None => {
            let n = seed.len();
            let same = saved.len() >= n && saved[..n].iter().zip(seed.iter()).all(|(a, b)| std::mem::discriminant(&a.event) == std::mem::discriminant(&b.event));
            if !same {
                return Err("saved log does not start with a seed".into());
            }
            n
        }
    };
    // A rating or a recorded time that was taken back directly is dropped with its retract.
    let taken_back: BTreeSet<EventId> = saved[old_len..].iter().filter_map(|l| match &l.event { Event::Retract { retracts, .. } => Some(retracts.clone()), _ => None }).collect();
    let mut carry = Carry::new(State::from_log(seed)?);
    let (mut replayed, mut skipped) = (0, 0);
    for l in saved.into_iter().skip(old_len) {
        match l.event {
            Event::CookLog { .. } | Event::TimeLog { .. } if taken_back.contains(&l.id) => continue,
            Event::Canon { .. } | Event::Profile { .. } | Event::Retract { .. } => continue,
            _ => {}
        }
        match carry.replay(l) {
            // The new seed already holds it.
            Ok(false) => continue,
            Ok(true) => replayed += 1,
            Err(_) => skipped += 1,
        }
    }
    Ok(Rebased { state: carry.st, replayed, skipped })
}

impl Carry {
    pub(crate) fn new(st: State) -> Carry {
        Carry { st, nodes: BTreeMap::new(), revs: BTreeMap::new() }
    }

    /// Apply one event from elsewhere. Ok(false): there is nothing to add. Err:
    /// it does not fit here, and the log is as it was.
    pub(crate) fn replay(&mut self, l: Logged) -> Result<bool, String> {
        let ev = match l.event {
            Event::Commit { .. } => match self.commit(l.event) {
                Some(commit) => commit,
                None => return Ok(false),
            },
            ev => self.rewrite(ev),
        };
        if self.st.position(&l.id).is_some() {
            return Ok(false);
        }
        self.st.apply_as(ev, Some(l.id)).map(|_| true)
    }

    fn node(&self, n: &str) -> NodeId {
        self.nodes.get(n).cloned().unwrap_or_else(|| n.to_string())
    }

    fn rev(&self, r: &str) -> RevId {
        self.revs.get(r).cloned().unwrap_or_else(|| r.to_string())
    }

    fn head(&self, node: &str) -> Option<RevId> {
        self.st.head("main", node).or_else(|| self.st.tip(node)).cloned()
    }

    /// A pin that resolves in the new log: the same node and revision when both
    /// are still there, the node alone when only the revision is gone.
    fn pin(&self, p: Pin) -> Option<Pin> {
        let node = self.node(&p.node);
        if !self.st.node_revs.contains_key(&node) {
            return None;
        }
        let rev = p.rev.map(|r| self.rev(&r)).filter(|r| self.st.revs.get(r).is_some_and(|x| x.node == node));
        Some(Pin { node, rev })
    }

    /// The visitor's commit as it should be made on the new seed, or None when
    /// the seed already has it.
    fn commit(&mut self, ev: Event) -> Option<Event> {
        let Event::Commit { node, parent, author, msg, mut body, forked_from } = ev else { return None };
        let old = content_id(&node, &parent, &author, &msg, &body, &forked_from);
        let mut now = self.node(&node);
        if parent.is_none() {
            if let Some(tip) = self.head(&now) {
                let same = self.st.revs[&tip].body == body;
                // For an ingredient or a kind of ingredient, the built-in definition wins.
                if same || matches!(body, Body::Concept(_) | Body::Item(_)) {
                    self.revs.insert(old, tip);
                    return None;
                }
                // A built-in recipe has taken this id since. Theirs moves beside it.
                let free = (1..).map(|i| if i == 1 { format!("{node}-yours") } else { format!("{node}-yours-{i}") }).find(|n| !self.st.node_revs.contains_key(n))?;
                self.nodes.insert(node.clone(), free.clone());
                now = free;
            }
        }
        if now != node {
            if let Body::Preparation(p) = &mut body {
                p.name.push_str(" (yours)");
            }
        }
        let slots = match &mut body {
            Body::Preparation(p) => Some(&mut p.slots),
            Body::Gathering(g) => Some(&mut g.slots),
            _ => None,
        };
        for s in slots.into_iter().flatten() {
            s.bind = s.bind.take().and_then(|p| self.pin(p));
        }
        // A parent that was a built-in revision, since revised, becomes the recipe's current one.
        let parent = parent.map(|p| self.rev(&p)).and_then(|p| match self.st.revs.get(&p) {
            Some(r) if r.node == now => Some(p),
            _ => self.head(&now),
        });
        let forked_from = forked_from.and_then(|p| self.pin(p));
        let new = content_id(&now, &parent, &author, &msg, &body, &forked_from);
        self.revs.insert(old, new.clone());
        if self.st.revs.contains_key(&new) {
            return None;
        }
        Some(Event::Commit { node: now, parent, author, msg, body, forked_from })
    }

    /// The same event, naming things as the new log knows them.
    fn rewrite(&self, ev: Event) -> Event {
        match ev {
            Event::Head { scope, node, rev, by } => Event::Head { scope, node: self.node(&node), rev: self.rev(&rev), by },
            Event::Publish { node, rev, by } => Event::Publish { node: self.node(&node), rev: self.rev(&rev), by },
            Event::Label { node, rev, label, by } => Event::Label { node: self.node(&node), rev: self.rev(&rev), label, by },
            Event::CookLog { cook, node, rev, rating, note } => Event::CookLog { cook, node: self.node(&node), rev: self.rev(&rev), rating, note },
            Event::TimeLog { cook, node, rev, step, mins, note } => {
                let node = self.node(&node);
                let mut rev = self.rev(&rev);
                // A time was measured for a step's words. Keep it if the recipe was revised but still says them.
                if !self.st.revs.contains_key(&rev) {
                    if let Some(head) = self.head(&node) {
                        rev = head;
                    }
                }
                Event::TimeLog { cook, node, rev, step, mins, note }
            }
            Event::Pref { cook, set } => {
                let set = match set {
                    PrefOp::Choose { key, node } => {
                        let key = match key.split_once('/') {
                            Some((recipe, slot)) => format!("{}/{}", self.node(recipe), slot),
                            None => key,
                        };
                        PrefOp::Choose { key, node: node.map(|n| self.node(&n)) }
                    }
                    PrefOp::Pantry { concept, node } => PrefOp::Pantry { concept, node: node.map(|n| self.node(&n)) },
                    other => other,
                };
                Event::Pref { cook, set }
            }
            Event::Session { cook, mut session } => {
                session.recipe = session.recipe.map(|r| self.node(&r));
                session.retired = session.retired.iter().map(|r| self.node(r)).collect();
                Event::Session { cook, session }
            }
            Event::Shop { cook, mut list } => {
                for line in &mut list {
                    line.recipe = self.node(&line.recipe);
                }
                // One recipe that could not be carried must not bring back an older list.
                list.retain(|l| self.st.node_revs.contains_key(&l.recipe));
                Event::Shop { cook, list }
            }
            // `after` names nodes of the log it came from if any were renamed: let it be recorded again.
            Event::Edit { by, text, undo, after } => {
                let after = if self.nodes.is_empty() && self.revs.is_empty() { after } else { vec![] };
                Event::Edit { by, text, undo: undo.into_iter().map(|u| self.rewrite(u)).collect(), after }
            }
            other => other,
        }
    }
}
