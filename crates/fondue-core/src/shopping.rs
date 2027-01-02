//! The shared shopping list: the list the whole household takes to the store.
//!
//! Every phone writes to it. Each folds the same events here, in the same order,
//! so they all add up the same way. An event that no longer fits (the row it
//! names is gone) does nothing, since another phone may have got there first.
//!
//! Only a person takes something out of the cart: unticking it, or voiding the
//! scan that put it there when nothing else holds it.

use crate::grocery::{parse_line, parse_qty, Buy, Line, Sum};
use crate::scan::{score, Match, Product};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ListEvent {
    /// A recipe's lines. It replaces what that recipe had before. `again` is a
    /// person adding it or changing its batches, so lines deleted or bought
    /// earlier come back.
    Recipe {
        recipe: String,
        name: String,
        batches: f64,
        lines: Vec<Line>,
        #[serde(default)]
        again: bool,
    },
    DropRecipe { recipe: String },
    /// Something typed by hand. Without a `qty`, the amount is read from the name.
    Add {
        item: String,
        name: String,
        #[serde(default)]
        qty: String,
        /// Where it is to be bought; empty for anywhere.
        #[serde(default)]
        store: String,
        /// Other words a scanned product may go by.
        #[serde(default, rename = "match")]
        words: Vec<String>,
    },
    /// The shopper's own amount, in place of `was`. An empty `qty` goes back.
    Edit {
        key: String,
        #[serde(default)]
        qty: String,
        #[serde(default)]
        was: String,
    },
    Remove { key: String },
    /// Take a removal back.
    Restore { key: String },
    /// Into the cart, holding `had`: if the list later needs a different amount,
    /// the row comes back. `scan` is the scan that did it, if one did.
    Cart {
        key: String,
        #[serde(default)]
        had: String,
        #[serde(default)]
        code: Option<String>,
        #[serde(default)]
        scan: Option<String>,
        /// Got this instead of what the row asks for.
        #[serde(default)]
        instead: bool,
    },
    /// The shopper takes the row out of the cart, whatever put it there.
    Uncart { key: String },
    /// A scan was a mistake: release what that scan alone was holding.
    Void { scan: String },
    /// The trip is over: what is in the cart has been bought. `keys` are the rows
    /// the shopper was looking at; one put in meanwhile by another phone stays.
    /// `store` is where the trip was. What was bought is read in `household`.
    ClearCart {
        #[serde(default)]
        keys: Option<Vec<String>>,
        /// Read loosely, so an odd value cannot keep the cart from clearing.
        #[serde(default)]
        store: Value,
    },
    /// This barcode is that row, from now on. No key forgets it.
    Link {
        code: String,
        #[serde(default)]
        key: Option<String>,
    },
    /// What something cost. The same `purchase` id corrects it.
    Price {
        purchase: String,
        key: String,
        #[serde(default)]
        code: Option<String>,
        cents: u32,
        store: String,
    },
}

struct Recipe {
    id: String,
    name: String,
    batches: f64,
    lines: Vec<Line>,
    removed: BTreeSet<String>,
}

#[derive(Clone)]
struct Manual {
    name: String,
    qty: String,
    store: String,
    words: Vec<String>,
}

/// Something remembered about a row. A row's key changes when a recipe that
/// knows the ingredient joins or leaves the list, so the name is kept too.
struct Mark<T> {
    key: String,
    name: String,
    value: T,
}

struct InCart {
    had: String,
    code: Option<String>,
    /// What holds it in the cart: a scan id, or None for a tick by hand.
    holds: Vec<(Option<String>, bool)>,
}

struct Removed {
    key: String,
    name: String,
    amount: String,
    store: String,
    manual: Vec<(String, Manual)>,
    recipes: Vec<String>,
}

struct Bought {
    purchase: String,
    key: String,
    name: String,
    code: Option<String>,
    cents: u32,
    store: String,
    trip: u32,
    void: bool,
}

#[derive(Default)]
struct List {
    /// In the order they were first added.
    recipes: Vec<Recipe>,
    manual: Vec<(String, Manual)>,
    /// (the shopper's amount, the amount it replaced)
    edits: Vec<Mark<(String, String)>>,
    cart: Vec<Mark<InCart>>,
    removed: Vec<Removed>,
    links: BTreeMap<String, Mark<()>>,
    bought: Vec<Bought>,
    trip: u32,
    store: String,
    /// Where finished trips were.
    visited: BTreeSet<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Need {
    pub recipe: String,
    pub qty: String,
    pub role: String,
    pub times: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Paid {
    pub purchase: String,
    pub cents: u32,
    pub store: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Row {
    pub key: String,
    pub name: String,
    /// What to get: the shopper's amount if they set one.
    pub amount: String,
    /// What the recipes and hand-added items come to.
    pub computed: String,
    pub edited: bool,
    pub buy: Option<Buy>,
    pub mixed: bool,
    /// Who needs it.
    pub needs: Vec<Need>,
    /// The store a hand-added item names, or empty.
    pub store: String,
    /// The hand-added items in this row.
    pub items: Vec<String>,
    pub in_cart: bool,
    /// The barcode that put it in the cart.
    pub code: Option<String>,
    /// The scans holding it in the cart, and which of them were substitutes.
    pub scans: Vec<String>,
    pub instead: Vec<String>,
    pub note: Option<String>,
    /// Paid on this trip.
    pub paid: Option<Paid>,
    /// The last price paid for this row, on any trip.
    pub last_cents: Option<u32>,
}

/// A row a person removed, which they can put back.
#[derive(Clone, Debug, Serialize)]
pub struct Gone {
    pub key: String,
    pub name: String,
    pub amount: String,
    pub store: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct OnList {
    pub recipe: String,
    pub name: String,
    pub batches: f64,
}

/// A recipe on the list, even when none of its rows are left.
#[derive(Clone, Debug, Serialize)]
pub struct Listed {
    pub recipe: String,
    pub name: String,
    pub batches: f64,
    /// Some of its lines were bought or removed.
    pub partial: bool,
}

/// What a scanned barcode is on this list.
#[derive(Clone, Debug, Serialize)]
pub struct Scanned {
    /// The row this code was taught as, when that row is on the list.
    pub linked: Option<String>,
    /// It was taught, but nothing on the list is that now.
    pub known_elsewhere: bool,
    /// Rows still to get that the product's name or brand could be, best first.
    pub candidates: Vec<Match>,
    pub last_cents: Option<u32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Price {
    pub purchase: String,
    pub cents: u32,
    pub store: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Shopping {
    /// Sorted by name.
    pub rows: Vec<Row>,
    pub removed: Vec<Gone>,
    pub recipes: Vec<OnList>,
    #[serde(skip)]
    pub(crate) listed: Vec<Listed>,
    /// Where the last finished trip was; empty until one says. Stores on prices
    /// are not learned: older ones were a guess.
    pub store: String,
    /// Stores of finished trips and of rows on the list.
    pub stores: Vec<String>,
    pub trip_cents: u64,
    /// Every price in force, across trips.
    pub prices: Vec<Price>,
    pub links: BTreeMap<String, String>,
    pub scanned: Option<Scanned>,
}

fn singular(w: &str) -> &str {
    if w.len() > 4 && w.ends_with("oes") {
        return &w[..w.len() - 2];
    }
    match w.strip_suffix('s') {
        Some(stem) if stem.len() > 2 && !stem.ends_with('s') && !stem.ends_with('u') => stem,
        _ => w,
    }
}

/// A name as compared: "Eggs" and "egg" are one thing.
fn norm(name: &str) -> String {
    name.to_lowercase().split_whitespace().map(singular).collect::<Vec<_>>().join(" ")
}

/// The rows there are now: key and compared name, without their amounts.
struct Index(Vec<(String, String)>);

impl Index {
    fn has(&self, key: &str) -> bool {
        self.0.iter().any(|(k, _)| k == key)
    }

    /// The row an event means by `key`: that row, or the one that now goes by a
    /// hand-typed name.
    fn row(&self, key: &str) -> Option<&(String, String)> {
        self.0.iter().find(|(k, _)| k == key).or_else(|| {
            let name = key.strip_prefix("line:")?;
            self.0.iter().find(|(_, n)| n == name)
        })
    }

    /// Whether a mark is about the row (`key`, `name`).
    fn about<T>(&self, mark: &Mark<T>, key: &str, name: &str) -> bool {
        mark.key == key || (mark.name == name && !self.has(&mark.key))
    }
}

impl List {
    /// Lines from an imported recipe or typed by hand carry only a name. Where a
    /// recipe knows the ingredient by that name, they are the same row. An
    /// everyday name ("milk") counts only when one row on the list goes by it.
    fn names(&self) -> BTreeMap<String, String> {
        let known = || self.recipes.iter().flat_map(|r| &r.lines).filter(|l| !l.key.starts_with("line:"));
        let mut general: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
        for l in known() {
            for g in &l.also {
                general.entry(norm(g)).or_default().insert(&l.key);
            }
        }
        let mut names: BTreeMap<String, String> = general.into_iter().filter(|(_, keys)| keys.len() == 1).map(|(n, keys)| (n, keys.into_iter().collect())).collect();
        names.extend(known().map(|l| (norm(&l.name), l.key.clone())));
        names
    }

    fn key_of(names: &BTreeMap<String, String>, key: &str, name: &str) -> String {
        if !key.starts_with("line:") {
            return key.to_string();
        }
        let n = norm(name);
        names.get(&n).cloned().unwrap_or_else(|| format!("line:{n}"))
    }

    fn manual_parts(m: &Manual) -> (Option<crate::grocery::Amount>, String, &str) {
        if m.qty.trim().is_empty() {
            let (amount, name) = parse_line(&m.name);
            (amount, name, "")
        } else {
            (parse_qty(&m.qty), m.name.trim().to_string(), m.qty.as_str())
        }
    }

    fn manual_key(names: &BTreeMap<String, String>, m: &Manual) -> String {
        Self::key_of(names, "line:", &Self::manual_parts(m).1)
    }

    fn index(&self) -> Index {
        let names = self.names();
        let mut out: Vec<(String, String)> = vec![];
        let mut add = |key: String, name: &str| {
            if !out.iter().any(|(k, _)| *k == key) {
                out.push((key, norm(name)));
            }
        };
        for r in &self.recipes {
            for l in &r.lines {
                let key = Self::key_of(&names, &l.key, &l.name);
                if !r.removed.contains(&key) {
                    add(key, &l.name);
                }
            }
        }
        for (_, m) in &self.manual {
            add(Self::manual_key(&names, m), &Self::manual_parts(m).1);
        }
        Index(out)
    }

    fn rows(&self) -> Vec<Row> {
        let names = self.names();
        let index = self.index();
        let mut sums: BTreeMap<String, (String, Sum, Vec<Need>, String, Vec<String>)> = BTreeMap::new();
        for r in &self.recipes {
            for l in &r.lines {
                let key = Self::key_of(&names, &l.key, &l.name);
                if r.removed.contains(&key) {
                    continue;
                }
                let row = sums.entry(key).or_insert_with(|| (l.name.clone(), Sum::default(), vec![], String::new(), vec![]));
                let imported = l.qty.trim().is_empty();
                let amount = if imported { parse_line(&l.role).0 } else { parse_qty(&l.qty) };
                row.1.package = row.1.package.take().or_else(|| l.package.clone());
                row.1.add(amount, &l.qty, l.times);
                let (qty, role) = if imported { (l.role.clone(), String::new()) } else { (l.qty.clone(), l.role.clone()) };
                row.2.push(Need { recipe: r.name.clone(), qty, role, times: l.times });
            }
        }
        for (id, m) in &self.manual {
            let (amount, name, raw) = Self::manual_parts(m);
            let key = Self::manual_key(&names, m);
            let row = sums.entry(key).or_insert_with(|| (name.clone(), Sum::default(), vec![], String::new(), vec![]));
            let qty = if raw.is_empty() && amount.is_some() { m.name.clone() } else { raw.to_string() };
            row.1.add(amount, raw, 1.0);
            row.2.push(Need { recipe: "Added by hand".into(), qty, role: String::new(), times: 1.0 });
            if row.3.is_empty() {
                row.3 = m.store.clone();
            }
            row.4.push(id.clone());
        }
        let mut rows: Vec<Row> = sums
            .into_iter()
            .map(|(key, (name, sum, needs, store, items))| {
                let (computed, mixed) = sum.amount();
                let named = norm(&name);
                let edit = self.edits.iter().rev().find(|m| index.about(m, &key, &named));
                let mine = edit.filter(|m| m.value.1 == computed);
                let amount = mine.map_or_else(|| computed.clone(), |m| m.value.0.clone());
                let mut note = match edit {
                    Some(Mark { value: (qty, was), .. }) if *was != computed => Some(format!("You had set {qty}; the recipes have changed since.")),
                    _ => None,
                };
                let cart = self.cart.iter().rev().find(|m| index.about(m, &key, &named)).map(|m| &m.value);
                let in_cart = cart.is_some_and(|c| c.had == amount);
                if let Some(c) = cart.filter(|_| !in_cart) {
                    note = Some(format!("You have {} in the cart; the list now needs {}.", or_one(&c.had), or_one(&amount)));
                }
                let paid = self.bought.iter().rev().find(|b| !b.void && b.trip == self.trip && (b.key == key || (b.name == named && !index.has(&b.key))));
                let scans = |only_instead: bool| cart.map(|c| c.holds.iter().filter(|(_, i)| *i || !only_instead).filter_map(|(s, _)| s.clone()).collect()).unwrap_or_default();
                Row {
                    buy: if mine.is_some() { None } else { sum.buy() },
                    edited: mine.is_some(),
                    code: cart.and_then(|c| c.code.clone()),
                    scans: scans(false),
                    instead: scans(true),
                    paid: paid.map(|b| Paid { purchase: b.purchase.clone(), cents: b.cents, store: b.store.clone() }),
                    last_cents: self.last(|b| b.key == key || b.name == named),
                    key,
                    name,
                    amount,
                    computed,
                    mixed,
                    needs,
                    store,
                    items,
                    in_cart,
                    note,
                }
            })
            .collect();
        rows.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.key.cmp(&b.key)));
        rows
    }

    fn last(&self, which: impl Fn(&Bought) -> bool) -> Option<u32> {
        self.bought.iter().rev().find(|b| !b.void && which(b)).map(|b| b.cents)
    }

    /// Take a row off: its hand-added items go, and each recipe stops counting it.
    /// Returns what it took, so it can be put back.
    fn take_off(&mut self, key: &str, name: &str) -> (Vec<(String, Manual)>, Vec<String>) {
        let names = self.names();
        let index = self.index();
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.manual).into_iter().partition(|(_, m)| Self::manual_key(&names, m) == key);
        self.manual = kept;
        let mut recipes = vec![];
        for r in &mut self.recipes {
            if r.lines.iter().any(|l| Self::key_of(&names, &l.key, &l.name) == key) {
                r.removed.insert(key.to_string());
                recipes.push(r.id.clone());
            }
        }
        self.edits.retain(|m| !index.about(m, key, name));
        self.cart.retain(|m| !index.about(m, key, name));
        (gone, recipes)
    }

    fn remove(&mut self, key: &str) {
        let Some((key, name)) = self.index().row(key).cloned() else { return };
        let Some(row) = self.rows().into_iter().find(|r| r.key == key) else { return };
        let (manual, recipes) = self.take_off(&key, &name);
        self.removed.retain(|g| g.key != key);
        self.removed.push(Removed { key, name, amount: row.amount, store: row.store, manual, recipes });
    }

    fn restore(&mut self, key: &str) {
        let Some(at) = self.removed.iter().rposition(|g| g.key == key) else { return };
        let gone = self.removed.remove(at);
        for (id, m) in gone.manual {
            if !self.manual.iter().any(|(x, _)| *x == id) {
                self.manual.push((id, m));
            }
        }
        for r in &mut self.recipes {
            if gone.recipes.contains(&r.id) {
                r.removed.remove(&gone.key);
            }
        }
    }

    /// Nothing holds these any more: they leave the cart, and were not bought.
    fn release(&mut self, keys: &[(String, String)]) {
        let (index, trip) = (self.index(), self.trip);
        for (key, name) in keys {
            self.cart.retain(|m| !index.about(m, key, name));
            self.bought.iter_mut().filter(|b| b.trip == trip && (b.key == *key || (b.name == *name && !index.has(&b.key)))).for_each(|b| b.void = true);
        }
    }

    fn apply(&mut self, ev: ListEvent) {
        match ev {
            ListEvent::Recipe { recipe, name, batches, lines, again } => match self.recipes.iter_mut().find(|r| r.id == recipe) {
                Some(r) => {
                    (r.name, r.batches, r.lines) = (name, batches, lines);
                    if again {
                        r.removed.clear();
                    }
                }
                None => self.recipes.push(Recipe { id: recipe, name, batches, lines, removed: BTreeSet::new() }),
            },
            ListEvent::DropRecipe { recipe } => self.recipes.retain(|r| r.id != recipe),
            ListEvent::Add { item, name, qty, store, words } => {
                let known = self.manual.iter().any(|(id, _)| *id == item) || self.removed.iter().any(|g| g.manual.iter().any(|(id, _)| *id == item));
                if !name.trim().is_empty() && !known {
                    self.manual.push((item, Manual { name, qty, store, words }));
                }
            }
            ListEvent::Edit { key, qty, was } => {
                let index = self.index();
                let Some((key, name)) = index.row(&key).cloned() else { return };
                self.edits.retain(|m| !index.about(m, &key, &name));
                if !qty.trim().is_empty() {
                    self.edits.push(Mark { key, name, value: (qty.trim().to_string(), was) });
                }
            }
            ListEvent::Remove { key } => self.remove(&key),
            ListEvent::Restore { key } => self.restore(&key),
            ListEvent::Cart { key, had, code, scan, instead } => {
                let index = self.index();
                let Some((key, name)) = index.row(&key).cloned() else { return };
                let mut entry = match self.cart.iter().rposition(|m| index.about(m, &key, &name)) {
                    Some(at) => self.cart.remove(at).value,
                    None => InCart { had: String::new(), code: None, holds: vec![] },
                };
                entry.had = had;
                entry.code = code.or(entry.code);
                entry.holds.retain(|(s, _)| *s != scan);
                entry.holds.push((scan, instead));
                self.cart.push(Mark { key, name, value: entry });
            }
            ListEvent::Uncart { key } => {
                let index = self.index();
                if let Some(row) = index.row(&key).cloned() {
                    self.release(&[row]);
                }
            }
            ListEvent::Void { scan } => {
                let mut empty = vec![];
                for m in &mut self.cart {
                    let held = m.value.holds.len();
                    m.value.holds.retain(|(s, _)| s.as_deref() != Some(scan.as_str()));
                    if held > 0 && m.value.holds.is_empty() {
                        empty.push((m.key.clone(), m.name.clone()));
                    }
                }
                self.bought.iter_mut().filter(|b| b.purchase == scan).for_each(|b| b.void = true);
                self.release(&empty);
            }
            ListEvent::ClearCart { keys, store } => {
                if let Some(store) = store.as_str().filter(|s| !s.is_empty()) {
                    self.store = store.to_string();
                    self.visited.insert(store.to_string());
                }
                let bought: Vec<String> = self.rows().into_iter().filter(|r| r.in_cart && keys.as_ref().is_none_or(|k| k.contains(&r.key))).map(|r| r.key).collect();
                if bought.is_empty() {
                    return;
                }
                let index = self.index();
                for key in bought {
                    if let Some((key, name)) = index.row(&key).cloned() {
                        self.take_off(&key, &name);
                    }
                }
                self.trip += 1;
            }
            ListEvent::Link { code, key } => match key {
                Some(key) => {
                    let name = self.index().row(&key).map(|(_, n)| n.clone()).unwrap_or_default();
                    self.links.insert(code, Mark { key, name, value: () });
                }
                None => {
                    self.links.remove(&code);
                }
            },
            ListEvent::Price { purchase, key, code, cents, store } => {
                let (key, name) = self.index().row(&key).cloned().unwrap_or_else(|| (key.clone(), String::new()));
                match self.bought.iter_mut().find(|b| b.purchase == purchase) {
                    Some(b) => (b.key, b.name, b.cents, b.store, b.void) = (key, name, cents, store, false),
                    None => self.bought.push(Bought { purchase, key, name, code, cents, store, trip: self.trip, void: false }),
                }
            }
        }
    }
}

fn or_one(amount: &str) -> &str {
    if amount.is_empty() { "one" } else { amount }
}

/// Whether the list can read this event at all.
pub(crate) fn readable(ev: &Value) -> bool {
    ListEvent::deserialize(ev).is_ok()
}

/// Fold the log, already in its order. An event this build does not understand is
/// passed over, so an old copy of the page still shows the list.
pub fn project(events: &[Value], code: Option<&str>, product: Option<&Product>) -> Shopping {
    let mut list = List::default();
    for ev in events {
        if let Ok(ev) = ListEvent::deserialize(ev) {
            list.apply(ev);
        }
    }
    let rows = list.rows();
    let index = list.index();
    let row_for = |m: &Mark<()>| rows.iter().find(|r| index.about(m, &r.key, &norm(&r.name)));
    let links: BTreeMap<String, String> = list.links.iter().map(|(code, m)| (code.clone(), row_for(m).map_or_else(|| m.key.clone(), |r| r.key.clone()))).collect();
    let scanned = code.map(|code| {
        let taught = list.links.get(code);
        let linked = taught.and_then(row_for).map(|r| r.key.clone());
        let mut candidates: Vec<Match> = match product.filter(|_| linked.is_none()) {
            Some(p) => rows
                .iter()
                .filter(|r| !r.in_cart)
                .filter_map(|r| {
                    let words = list.manual.iter().filter(|(id, _)| r.items.contains(id)).flat_map(|(_, m)| &m.words);
                    let best = std::iter::once(&r.name).chain(words).filter_map(|w| score(p, w)).fold(None, |best: Option<f64>, s| Some(best.map_or(s, |b| b.max(s))));
                    best.map(|score| Match { key: r.key.clone(), name: r.name.clone(), score })
                })
                .collect(),
            None => vec![],
        };
        candidates.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.name.cmp(&b.name)));
        candidates.truncate(3);
        let last_cents = list.last(|b| b.code.as_deref() == Some(code)).or_else(|| linked.as_ref().and_then(|k| list.last(|b| b.key == *k)));
        Scanned { known_elsewhere: taught.is_some() && linked.is_none(), linked, candidates, last_cents }
    });
    let listed: BTreeSet<&str> = rows.iter().flat_map(|r| r.needs.iter().map(|n| n.recipe.as_str())).collect();
    let recipes = list.recipes.iter().filter(|r| listed.contains(r.name.as_str())).map(|r| OnList { recipe: r.id.clone(), name: r.name.clone(), batches: r.batches }).collect();
    let names = list.names();
    let every = list.recipes.iter().map(|r| Listed { recipe: r.id.clone(), name: r.name.clone(), batches: r.batches, partial: r.lines.iter().any(|l| r.removed.contains(&List::key_of(&names, &l.key, &l.name))) }).collect();
    let removed = list.removed.iter().filter(|g| !index.has(&g.key)).map(|g| Gone { key: g.key.clone(), name: g.manual.first().map(|(_, m)| List::manual_parts(m).1).unwrap_or_else(|| g.name.clone()), amount: g.amount.clone(), store: g.store.clone() }).collect();
    let stores: BTreeSet<String> = rows.iter().map(|r| r.store.clone()).chain(list.visited.iter().cloned()).filter(|s| !s.is_empty()).collect();
    let trip_cents = rows.iter().filter(|r| r.in_cart).filter_map(|r| r.paid.as_ref()).map(|p| u64::from(p.cents)).sum();
    let prices = list.bought.iter().filter(|b| !b.void).map(|b| Price { purchase: b.purchase.clone(), cents: b.cents, store: b.store.clone() }).collect();
    Shopping { rows, removed, recipes, listed: every, store: list.store, stores: stores.into_iter().collect(), trip_cents, prices, links, scanned }
}
