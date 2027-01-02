//! The grocery list: a projection of the recipes on a cook's list.
//!
//! Each recipe is resolved the same way the sheet is, so picks, the pantry and
//! variations are already applied. Amounts are summed per ingredient, only within
//! one kind of measure: volumes with volumes, weights with weights, and each
//! counted unit with itself. Anything that cannot be read as a number is carried
//! through word for word. Nothing is converted between volume and weight.

use crate::model::{Body, NodeId, Profile};
use crate::resolve::{RSlot, Resolved, Resolver};
use crate::state::{ShopLine, State};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, Serialize)]
pub struct Grocery {
    pub recipes: Vec<Listed>,
    /// One row per ingredient, sorted by name. The data has no store sections.
    pub items: Vec<Item>,
    /// Recipes on the list that could not be shopped for, in plain words.
    pub problems: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Listed {
    pub recipe: NodeId,
    pub name: String,
    pub batches: f64,
    pub yields: String,
    /// Where the recipe came from, from its "source: " labels.
    pub sources: Vec<String>,
    /// Notes from the variations that fired.
    pub variations: Vec<String>,
    /// Steps a variation added. They can name things no ingredient line carries.
    pub added_steps: Vec<String>,
    /// Places the list had to assume something.
    pub assumptions: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Item {
    /// Stable across quantity changes: the ingredient, not the amount.
    pub key: String,
    pub name: String,
    /// What the recipes call for, such as "½ cup" or "2 cups + 8 oz".
    pub amount: String,
    /// Packages to buy, when the ingredient says how it is sold.
    pub buy: Option<Buy>,
    /// The amount holds measures that could not be added together.
    pub mixed: bool,
    /// No ingredient is picked for at least one use.
    pub needs_choice: bool,
    pub uses: Vec<Use>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Buy {
    pub text: String,
    pub note: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Use {
    /// What the picked item is a kind of: "Milk" for whole milk.
    #[serde(skip)]
    also: Vec<String>,
    pub recipe: String,
    pub role: String,
    pub qty: String,
    /// How many times `qty` is needed.
    pub times: f64,
}

// ---------- amounts ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dim {
    Volume,
    Weight,
}

/// `size` is in teaspoons for volume and grams for weight.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Unit {
    dim: Dim,
    size: f64,
    metric: bool,
}

const TSP_ML: f64 = 4.928_921_593_75;
const OZ_G: f64 = 28.349_523_125;
const LB_G: f64 = 453.592_37;
const CUP: f64 = 48.0;
const EPS: f64 = 1e-6;

fn unit(word: &str) -> Option<Unit> {
    let v = |size, metric| Some(Unit { dim: Dim::Volume, size, metric });
    let w = |size, metric| Some(Unit { dim: Dim::Weight, size, metric });
    match word {
        "tsp" | "teaspoon" | "teaspoons" => v(1.0, false),
        "tbsp" | "tbs" | "tablespoon" | "tablespoons" => v(3.0, false),
        "fl oz" | "fluid ounce" | "fluid ounces" => v(6.0, false),
        "cup" | "cups" => v(CUP, false),
        "pt" | "pint" | "pints" => v(96.0, false),
        "qt" | "quart" | "quarts" => v(192.0, false),
        "gal" | "gallon" | "gallons" => v(768.0, false),
        "ml" | "milliliter" | "milliliters" | "millilitre" | "millilitres" => v(1.0 / TSP_ML, true),
        "l" | "liter" | "liters" | "litre" | "litres" => v(1000.0 / TSP_ML, true),
        "oz" | "ounce" | "ounces" => w(OZ_G, false),
        "lb" | "lbs" | "pound" | "pounds" => w(LB_G, false),
        "g" | "gram" | "grams" => w(1.0, true),
        "kg" | "kilogram" | "kilograms" => w(1000.0, true),
        _ => None,
    }
}

/// Counted units, singular and plural. Anything else after a number is kept as written.
const COUNTS: [(&str, &str); 11] = [
    ("bowl", "bowls"), ("bunch", "bunches"), ("can", "cans"), ("clove", "cloves"), ("head", "heads"), ("package", "packages"),
    ("pan", "pans"), ("slice", "slices"), ("sprig", "sprigs"), ("stick", "sticks"), ("block", "blocks"),
];

fn count_unit(word: &str) -> Option<&'static str> {
    COUNTS.iter().find(|(one, many)| *one == word || *many == word).map(|(one, _)| *one)
}

#[derive(Clone, Debug)]
pub(crate) enum Amount {
    Measured(f64, Unit),
    /// A counted thing: "" for bare numbers ("¼" onion).
    Count(f64, String),
}

fn fraction_char(c: char) -> Option<&'static str> {
    Some(match c {
        '¼' => "1/4", '½' => "1/2", '¾' => "3/4", '⅓' => "1/3", '⅔' => "2/3",
        '⅛' => "1/8", '⅜' => "3/8", '⅝' => "5/8", '⅞' => "7/8",
        _ => return None,
    })
}

fn number(token: &str) -> Option<f64> {
    if let Some((a, b)) = token.split_once('/') {
        let (a, b): (u32, u32) = (a.parse().ok()?, b.parse().ok()?);
        return (b != 0).then(|| f64::from(a) / f64::from(b));
    }
    if !token.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
        return None;
    }
    token.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// The leading number of "1 3/4 cups", "1¾ cups" or "8oz", and the words after it.
/// A range ("4–6", "2 to 3") is not one number, so it is not read at all.
fn leading_number(s: &str) -> Option<(f64, Vec<String>)> {
    let mut spaced = String::new();
    let mut prev = ' ';
    for c in s.chars() {
        if let Some(f) = fraction_char(c) {
            spaced.push(' ');
            spaced.push_str(f);
            spaced.push(' ');
        } else {
            if c.is_ascii_alphabetic() && prev.is_ascii_digit() {
                spaced.push(' ');
            }
            spaced.push(c);
        }
        prev = c;
    }
    let tokens: Vec<String> = spaced.split_whitespace().map(str::to_string).collect();
    let mut n = number(tokens.first()?)?;
    let mut used = 1;
    if !tokens[0].contains('/') {
        if let Some(f) = tokens.get(1).filter(|t| t.contains('/')).and_then(|t| number(t)) {
            n += f;
            used = 2;
        }
    }
    let rest: Vec<String> = tokens[used..].to_vec();
    let range = rest.first().is_some_and(|t| t == "to" || t == "or" || t.starts_with('-') || t.starts_with('–'));
    (!range && n > 0.0).then_some((n, rest))
}

fn clean(word: &str) -> String {
    word.trim_end_matches(['.', ',']).to_ascii_lowercase()
}

/// An ingredient line's amount ("4 Tbsp", "¼"). None for words such as "pinch".
pub(crate) fn parse_qty(qty: &str) -> Option<Amount> {
    let (n, rest) = leading_number(qty)?;
    let word = rest.iter().map(|w| clean(w)).collect::<Vec<_>>().join(" ");
    Some(match unit(&word) {
        Some(u) => Amount::Measured(n, u),
        None => Amount::Count(n, count_unit(&word).map(str::to_string).unwrap_or(word)),
    })
}

/// A whole imported line ("2 cups chicken broth") split into amount and name.
pub(crate) fn parse_line(line: &str) -> (Option<Amount>, String) {
    let whole = || (None, line.trim().to_string());
    let Some((n, rest)) = leading_number(line) else { return whole() };
    if rest.first().is_none_or(|w| w.starts_with('(')) {
        return whole();
    }
    let two = rest.iter().take(2).map(|w| clean(w)).collect::<Vec<_>>().join(" ");
    let one = clean(&rest[0]);
    let (amount, used) = if let Some(u) = unit(&two).filter(|_| rest.len() > 1) {
        (Amount::Measured(n, u), 2)
    } else if let Some(u) = unit(&one) {
        (Amount::Measured(n, u), 1)
    } else if let Some(c) = count_unit(&one) {
        (Amount::Count(n, c.to_string()), 1)
    } else {
        (Amount::Count(n, String::new()), 0)
    };
    let mut name = &rest[used..];
    if name.first().is_some_and(|w| w.eq_ignore_ascii_case("of")) {
        name = &name[1..];
    }
    if name.is_empty() {
        return whole();
    }
    (Some(amount), name.join(" "))
}

/// The share of a building block's yield that a line asks for, when both are in the same measure.
fn share_of_yield(qty: &str, yields: &str) -> Option<f64> {
    match (parse_qty(qty)?, parse_qty(yields)?) {
        (Amount::Measured(a, u), Amount::Measured(b, v)) if u.dim == v.dim => Some((a * u.size) / (b * v.size)),
        (Amount::Count(a, u), Amount::Count(b, v)) if !u.is_empty() && u == v => Some(a / b),
        _ => None,
    }
}

// ---------- writing amounts ----------

const QUARTERS_AND_THIRDS: [(f64, &str); 6] = [(0.0, ""), (0.25, "¼"), (1.0 / 3.0, "⅓"), (0.5, "½"), (2.0 / 3.0, "⅔"), (0.75, "¾")];
const HALVES: [(f64, &str); 2] = [(0.0, ""), (0.5, "½")];
const SPOONS: [(f64, &str); 7] = [(0.0, ""), (0.125, "⅛"), (0.25, "¼"), (1.0 / 3.0, "⅓"), (0.5, "½"), (2.0 / 3.0, "⅔"), (0.75, "¾")];

/// `v` as a kitchen number ("1¾"), or None when it is not one.
fn kitchen(v: f64, fractions: &[(f64, &str)]) -> Option<String> {
    let whole = (v + EPS).floor();
    let part = v - whole;
    let (_, glyph) = fractions.iter().find(|(f, _)| (part - f).abs() < EPS)?;
    Some(match (whole as u64, *glyph) {
        (0, "") => return None,
        (0, g) => g.to_string(),
        (w, g) => format!("{w}{g}"),
    })
}

fn decimal(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn number_text(v: f64) -> String {
    kitchen(v, &SPOONS).unwrap_or_else(|| format!("≈ {}", decimal(v)))
}

fn cups_word(v: f64) -> &'static str {
    if v > 1.0 + EPS { "cups" } else { "cup" }
}

/// US volume from teaspoons, starting at the largest unit the recipes used.
fn us_volume(tsp: f64, largest: f64) -> String {
    for (size, one, many) in [(768.0, "gallon", "gallons"), (192.0, "quart", "quarts"), (96.0, "pint", "pints")] {
        if (largest - size).abs() < EPS {
            if let Some(n) = kitchen(tsp / size, &QUARTERS_AND_THIRDS) {
                return format!("{n} {}", if tsp / size > 1.0 + EPS { many } else { one });
            }
        }
    }
    let mut largest = largest;
    if largest < 3.0 && tsp >= 3.0 - EPS && kitchen(tsp / 3.0, &HALVES).is_some() {
        largest = 3.0;
    }
    if largest >= 3.0 && largest < CUP && tsp >= CUP - EPS {
        largest = CUP;
    }
    let mut left = tsp;
    let mut parts = vec![];
    if largest >= CUP {
        let v = left / CUP;
        if v >= 0.25 - EPS {
            if let Some(n) = kitchen(v, &QUARTERS_AND_THIRDS) {
                return format!("{n} {}", cups_word(v));
            }
        }
        let quarters = (left / (CUP / 4.0) + EPS).floor() / 4.0;
        if quarters > 0.0 {
            parts.push(format!("{} {}", number_text(quarters), cups_word(quarters)));
            left -= quarters * CUP;
        }
    }
    if largest >= 3.0 {
        if let Some(n) = kitchen(left / 3.0, &HALVES) {
            parts.push(format!("{n} Tbsp"));
            return parts.join(" + ");
        }
        let halves = (left / 1.5 + EPS).floor() / 2.0;
        if halves > 0.0 {
            parts.push(format!("{} Tbsp", number_text(halves)));
            left -= halves * 3.0;
        }
    }
    if left > EPS {
        parts.push(format!("{} tsp", number_text(left)));
    }
    parts.join(" + ")
}

fn us_weight(grams: f64) -> String {
    let oz = grams / OZ_G;
    if oz >= 16.0 - EPS {
        if let Some(n) = kitchen(oz / 16.0, &[(0.0, ""), (0.25, "¼"), (0.5, "½"), (0.75, "¾")]) {
            return format!("{n} lb");
        }
        let lb = (oz / 16.0 + EPS).floor();
        return format!("{} lb {} oz", decimal(lb), number_text(oz - lb * 16.0));
    }
    format!("{} oz", number_text(oz))
}

fn metric(v: f64, small: &str, big: &str) -> String {
    let (v, u) = if v >= 1000.0 - EPS { (v / 1000.0, big) } else { (v, small) };
    let about = if (decimal(v).parse::<f64>().unwrap_or(v) - v).abs() > EPS { "≈ " } else { "" };
    format!("{about}{} {u}", decimal(v))
}

/// Everything summed for one ingredient.
#[derive(Default)]
pub(crate) struct Sum {
    name: String,
    /// Teaspoons, the largest unit used, and whether any of it was US.
    volume: Option<(f64, f64, bool)>,
    /// Grams, and whether any of it was US.
    weight: Option<(f64, bool)>,
    counts: BTreeMap<String, f64>,
    /// Amounts that are not numbers, with how many times each is needed.
    loose: BTreeMap<String, f64>,
    pub(crate) package: Option<String>,
    needs_choice: bool,
    uses: Vec<Use>,
}

impl Sum {
    pub(crate) fn add(&mut self, amount: Option<Amount>, raw: &str, times: f64) {
        match amount {
            Some(Amount::Measured(n, u)) => {
                let base = n * u.size * times;
                match u.dim {
                    Dim::Volume => {
                        let (total, largest, us) = self.volume.unwrap_or((0.0, 0.0, false));
                        let largest = if u.metric { largest } else { largest.max(u.size) };
                        self.volume = Some((total + base, largest, us || !u.metric));
                    }
                    Dim::Weight => {
                        let (total, us) = self.weight.unwrap_or((0.0, false));
                        self.weight = Some((total + base, us || !u.metric));
                    }
                }
            }
            Some(Amount::Count(n, u)) => *self.counts.entry(u).or_default() += n * times,
            None => *self.loose.entry(raw.trim().to_string()).or_default() += times,
        }
    }

    pub(crate) fn amount(&self) -> (String, bool) {
        let mut parts = vec![];
        if let Some((tsp, largest, us)) = self.volume {
            parts.push(if us { us_volume(tsp, largest) } else { metric(tsp * TSP_ML, "ml", "L") });
        }
        if let Some((grams, us)) = self.weight {
            parts.push(if us { us_weight(grams) } else { metric(grams, "g", "kg") });
        }
        for (u, n) in &self.counts {
            let word = match COUNTS.iter().find(|(one, _)| one == u) {
                Some((_, many)) if *n > 1.0 + EPS => many,
                _ => u.as_str(),
            };
            parts.push(format!("{} {word}", number_text(*n)).trim_end().to_string());
        }
        let measured = parts.len();
        for (text, times) in &self.loose {
            let times = if (times - 1.0).abs() < EPS { String::new() } else { format!("×{}", decimal(*times)) };
            let both = format!("{text} {times}").trim().to_string();
            if !both.is_empty() {
                parts.push(both);
            }
        }
        // Words alongside a number ("1 tsp + pinch") are also two things that were not added.
        (parts.join(" + "), measured > 1 || (measured == 1 && parts.len() > 1))
    }

    /// How many packages cover the total, when the whole total is in the package's measure.
    pub(crate) fn buy(&self) -> Option<Buy> {
        let package = self.package.as_deref()?;
        let (n, rest) = leading_number(package)?;
        let u = unit(&clean(rest.first()?))?;
        let noun = count_unit(&clean(rest.get(1)?))?;
        let many = COUNTS.iter().find(|(one, _)| *one == noun)?.1;
        if !self.counts.is_empty() || !self.loose.is_empty() {
            return None;
        }
        let total = match (u.dim, self.volume, self.weight) {
            (Dim::Volume, Some((t, _, _)), None) => t,
            (Dim::Weight, None, Some((g, _))) => g,
            _ => return None,
        };
        let size = n * u.size;
        let count = (total / size - EPS).ceil().max(1.0);
        let left = count * size - total;
        let write = |base: f64| match u.dim {
            Dim::Volume => us_volume(base, u.size),
            Dim::Weight => us_weight(base),
        };
        let one = count < 1.5;
        let note = if left < EPS * size {
            if one { format!("uses the whole {noun}") } else { format!("uses all the {many}") }
        } else if one && (total - size / 2.0).abs() < EPS * size {
            format!("uses half of the {noun} ({})", write(total))
        } else {
            format!("uses {}; {} left over", write(total), write(left))
        };
        Some(Buy { text: format!("{} × {} {} {}", decimal(count), decimal(n), clean(&rest[0]), if one { noun } else { many }), note })
    }
}

// ---------- one recipe's share, for the shared shopping list ----------

/// What one recipe needs, line by line, as this cook would make it now. The
/// shared list keeps these, so every device adds up the same lines.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Line {
    /// The ingredient: the same key means the same thing to buy.
    pub key: String,
    pub name: String,
    /// Everyday names when `name` is a particular kind of the thing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<String>,
    /// As the recipe writes it. Empty for an imported line, whose text is `role`.
    #[serde(default)]
    pub qty: String,
    #[serde(default)]
    pub role: String,
    /// How many times `qty` is needed.
    pub times: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Contribution {
    pub recipe: NodeId,
    pub name: String,
    /// The revision these lines were worked out from.
    pub rev: String,
    pub batches: f64,
    pub lines: Vec<Line>,
}

pub fn contribution(st: &State, p: &Profile, line: &ShopLine) -> Result<Contribution, String> {
    let tree = Resolver::new(st, p).resolve_root(&line.recipe)?;
    let mut walk = Walk { st, sums: BTreeMap::new() };
    let mut listed = Listed { recipe: line.recipe.clone(), name: tree.name.clone(), batches: line.batches, yields: tree.yields.clone(), sources: vec![], variations: vec![], added_steps: vec![], assumptions: vec![] };
    walk.recipe(&tree, line.batches, &mut listed);
    let lines = walk
        .sums
        .into_iter()
        .flat_map(|(key, s)| {
            let (name, package) = (s.name, s.package);
            s.uses.into_iter().map(move |u| Line { key: key.clone(), name: name.clone(), also: u.also, qty: u.qty, role: u.role, times: u.times, package: package.clone() })
        })
        .collect();
    Ok(Contribution { recipe: line.recipe.clone(), name: tree.name, rev: tree.rev, batches: line.batches, lines })
}

// ---------- the walk ----------

struct Walk<'a> {
    st: &'a State,
    sums: BTreeMap<String, Sum>,
}

impl Walk<'_> {
    fn name_of(&self, node: &str) -> String {
        self.st.tip(node).map(|r| self.st.revs[r].body.name().to_string()).unwrap_or_else(|| node.to_string())
    }

    fn recipe(&mut self, n: &Resolved, times: f64, listed: &mut Listed) {
        listed.variations.extend(n.deltas.iter().filter(|d| !d.is_empty()).cloned());
        if let Some(Body::Preparation(body)) = self.st.revs.get(&n.rev).map(|r| &r.body) {
            for s in n.steps.iter().filter(|s| !body.steps.contains(s)) {
                listed.added_steps.push(format!("{}: {}", s.verb, s.text));
            }
        }
        for s in n.slots.iter().filter(|s| !s.dropped) {
            match s.child.as_deref() {
                Some(c) if c.kind == "preparation" || c.kind == "gathering" => {
                    let share = share_of_yield(&s.qty, &c.yields);
                    // A meal's "1 pan" is one batch of the dish. Inside a recipe, say when that was assumed.
                    if share.is_none() && n.kind == "preparation" {
                        listed.assumptions.push(format!("Counted one batch of {} for “{}”.", c.name, s.qty));
                    }
                    self.recipe(c, times * share.unwrap_or(1.0), listed);
                }
                child => self.line(s, child, times, &listed.name),
            }
        }
    }

    fn line(&mut self, s: &RSlot, child: Option<&Resolved>, times: f64, recipe: &str) {
        // An imported line keeps its whole text in `role`, with no separate amount.
        let imported = s.qty.trim().is_empty();
        let (amount, key, name) = match child {
            Some(c) => (parse_qty(&s.qty), c.node.clone(), c.name.clone()),
            None if imported => {
                let (amount, name) = parse_line(&s.role);
                (amount, format!("line:{}", name.to_lowercase()), name)
            }
            None => (parse_qty(&s.qty), s.concept.clone(), self.name_of(&s.concept)),
        };
        let package = child.and_then(|c| c.facts.get("package")).and_then(|v| v.as_str()).map(str::to_string);
        let also: Vec<String> = match child.and_then(|c| self.st.revs.get(&c.rev)).map(|r| &r.body) {
            Some(Body::Item(i)) => i.implements.iter().map(|c| self.name_of(c)).filter(|g| *g != name).collect(),
            _ => vec![],
        };
        let sum = self.sums.entry(key).or_default();
        sum.name = name;
        sum.package = sum.package.take().or(package);
        sum.needs_choice |= s.needs_choice;
        sum.add(amount, &s.qty, times);
        sum.uses.push(Use { also, recipe: recipe.to_string(), role: s.role.clone(), qty: s.qty.clone(), times });
    }
}

/// The list for these recipes, as this cook would make them now.
pub fn grocery(st: &State, p: &Profile, list: &[ShopLine]) -> Grocery {
    let retired = st.sessions.get(&p.cook).map(|s| s.retired.clone()).unwrap_or_default();
    let mut walk = Walk { st, sums: BTreeMap::new() };
    let mut out = Grocery::default();
    for line in list {
        if retired.contains(&line.recipe) {
            out.problems.push(format!("{} was taken back, so it is not counted.", walk.name_of(&line.recipe)));
            continue;
        }
        let tree = match Resolver::new(st, p).resolve_root(&line.recipe) {
            Ok(t) => t,
            Err(e) => {
                out.problems.push(format!("{} could not be read: {e}", walk.name_of(&line.recipe)));
                continue;
            }
        };
        // Labels read "text (who)".
        let sources = tree.labels.iter().filter_map(|l| l.strip_prefix("source: ")).map(|l| l.rsplit_once(" (").map_or(l, |x| x.0).to_string()).collect();
        let mut listed = Listed {
            recipe: line.recipe.clone(),
            name: tree.name.clone(),
            batches: line.batches,
            yields: tree.yields.clone(),
            sources,
            variations: vec![],
            added_steps: vec![],
            assumptions: vec![],
        };
        walk.recipe(&tree, line.batches, &mut listed);
        out.recipes.push(listed);
    }
    out.items = walk
        .sums
        .into_iter()
        .map(|(key, s)| {
            let (amount, mixed) = s.amount();
            let buy = s.buy();
            Item { key, amount, buy, mixed, needs_choice: s.needs_choice, name: s.name, uses: s.uses }
        })
        .collect();
    out.items.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.key.cmp(&b.key)));
    out
}
