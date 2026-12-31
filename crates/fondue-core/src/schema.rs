//! schema.org Recipe JSON-LD, in and out of a Fondue recipe.
//!
//! Import accepts a Recipe object, a JSON-LD document that contains one, or an
//! HTML document whose only Recipe is an `application/ld+json` block. The
//! result is the same plain recipe JSON `import` already commits. Export writes
//! a schema.org Recipe for a preparation or a gathering on the log.

use crate::model::{Body, GatherBody, PrepBody, Slot, Step};
use serde_json::{json, Map, Value};

/// Turn a pasted document into the plain recipe JSON `parse_recipe` expects.
/// A document with no schema.org Recipe is returned unchanged.
pub fn normalize_import(doc: &Value) -> Result<Value, String> {
    let parsed = coerce_document(doc)?;
    let mut recipes = vec![];
    collect_recipes(&parsed, &mut recipes);
    match recipes.len() {
        0 => Ok(parsed),
        1 => schema_to_native(&recipes[0]),
        n => Err(format!("recipe: the document has {n} schema.org Recipes; it must have one")),
    }
}

/// A schema.org Recipe document for one authored recipe.
pub fn recipe_document(name: &str, yields: &str, slots: &[Slot], steps: &[Step]) -> Value {
    json!({
        "@context": "https://schema.org",
        "@type": "Recipe",
        "name": name,
        "recipeYield": yields,
        "recipeIngredient": slots.iter().map(ingredient_line).collect::<Vec<_>>(),
        "recipeInstructions": steps.iter().map(|s| json!({ "@type": "HowToStep", "text": s.text })).collect::<Vec<_>>(),
    })
}

pub fn recipe_from_body(body: &Body) -> Option<Value> {
    match body {
        Body::Preparation(p) => Some(from_prep(p)),
        Body::Gathering(g) => Some(from_gather(g)),
        _ => None,
    }
}

fn from_prep(p: &PrepBody) -> Value {
    recipe_document(&p.name, &p.yields, &p.slots, &p.steps)
}

fn from_gather(g: &GatherBody) -> Value {
    recipe_document(&g.name, g.serve.as_deref().unwrap_or(""), &g.slots, &[])
}

/// The ingredient line a round-trip compares. An imported schema.org line is
/// stored whole in `role` with an empty `qty`, so it comes back unchanged.
pub fn ingredient_line(slot: &Slot) -> String {
    let qty = slot.qty.trim();
    let role = slot.role.trim();
    if qty.is_empty() {
        role.to_string()
    } else if role.is_empty() {
        qty.to_string()
    } else {
        format!("{qty} {role}")
    }
}

fn coerce_document(doc: &Value) -> Result<Value, String> {
    match doc {
        Value::String(s) => parse_text(s),
        other => Ok(other.clone()),
    }
}

fn parse_text(s: &str) -> Result<Value, String> {
    let t = s.trim_start_matches('\u{feff}').trim();
    if t.is_empty() {
        return Err("recipe: missing".into());
    }
    if t.starts_with('{') || t.starts_with('[') {
        return serde_json::from_str(t).map_err(|e| format!("recipe: not valid JSON ({e})"));
    }
    let blocks = ldjson_blocks(t);
    if blocks.is_empty() {
        return Err("recipe: not valid JSON and no application/ld+json recipe".into());
    }
    let mut docs = vec![];
    let mut first_err = None;
    for block in blocks {
        match serde_json::from_str::<Value>(block) {
            Ok(v) => docs.push(v),
            Err(e) => {
                if first_err.is_none() {
                    first_err = Some(e.to_string());
                }
            }
        }
    }
    if docs.is_empty() {
        return Err(format!(
            "recipe: application/ld+json block is not valid JSON ({})",
            first_err.unwrap_or_else(|| "unreadable".into())
        ));
    }
    if docs.len() == 1 {
        Ok(docs.pop().unwrap())
    } else {
        Ok(Value::Array(docs))
    }
}

/// Script bodies whose type is `application/ld+json`. Indexes come from an
/// ASCII-lowercased copy, which has the same length, so the body is the
/// original text.
fn ldjson_blocks(html: &str) -> Vec<&str> {
    let lower = html.to_ascii_lowercase();
    let mut out = vec![];
    let mut from = 0;
    while let Some(rel) = lower[from..].find("<script") {
        let start = from + rel;
        let Some(end_rel) = lower[start..].find('>') else { break };
        let tag_end = start + end_rel;
        let tag = &lower[start..=tag_end];
        from = tag_end + 1;
        if !tag.contains("application/ld+json") {
            continue;
        }
        let Some(close) = lower[from..].find("</script") else { break };
        let body = html[from..from + close].trim();
        from += close;
        if !body.is_empty() {
            out.push(body);
        }
    }
    out
}

fn collect_recipes(v: &Value, out: &mut Vec<Value>) {
    match v {
        Value::Array(items) => {
            for item in items {
                collect_recipes(item, out);
            }
        }
        Value::Object(o) => {
            if o.get("@type").is_some_and(|t| is_type(t, "recipe")) {
                out.push(Value::Object(o.clone()));
                return;
            }
            for (key, child) in o {
                if key != "@context" {
                    collect_recipes(child, out);
                }
            }
        }
        _ => {}
    }
}

fn is_type(v: &Value, want: &str) -> bool {
    match v {
        Value::String(s) => type_name(s) == want,
        Value::Array(items) => items.iter().any(|item| is_type(item, want)),
        _ => false,
    }
}

fn type_name(s: &str) -> String {
    s.rsplit(['/', '#']).next().unwrap_or(s).to_ascii_lowercase()
}

fn schema_to_native(recipe: &Value) -> Result<Value, String> {
    let o = recipe.as_object().ok_or("recipe: must be a JSON object")?;
    let name = required_string(o, "name")?;
    let id = slug(&name);
    if id.is_empty() {
        return Err("name: must contain a letter or number".into());
    }
    let serves = yield_string(o.get("recipeYield"));
    let ingredients = ingredient_values(o.get("recipeIngredient"))?;
    let texts = instruction_texts(o.get("recipeInstructions"));
    if texts.is_empty() {
        return Err("recipeInstructions: must have at least one step".into());
    }
    let slots: Vec<Value> = ingredients
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let n = i + 1;
            json!({
                "id": format!("ing-{n}"),
                "role": line,
                "concept": format!("c:ing-{n}"),
                "qty": "",
            })
        })
        .collect();
    let steps: Vec<Value> = texts
        .iter()
        .map(|text| {
            json!({
                "verb": verb_of(text),
                "text": text,
                "mins": 0,
                "attend": false,
                "uses": [],
                "cue": "",
            })
        })
        .collect();
    Ok(json!({
        "id": id,
        "title": name,
        "serves": serves,
        "slots": slots,
        "steps": steps,
    }))
}

fn required_string(o: &Map<String, Value>, key: &str) -> Result<String, String> {
    match o.get(key) {
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(s.trim().to_string()),
        Some(Value::String(_)) => Err(format!("{key}: must not be empty")),
        Some(_) => Err(format!("{key}: must be a string")),
        None => Err(format!("{key}: missing")),
    }
}

fn yield_string(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(scalar_text)
            .max_by_key(|s| s.len())
            .unwrap_or_default(),
        Some(Value::Object(o)) => {
            let value = o.get("value").and_then(scalar_text).unwrap_or_default();
            let unit = o.get("unitText").and_then(Value::as_str).unwrap_or("").trim();
            format!("{value} {unit}").trim().to_string()
        }
        Some(_) => String::new(),
    }
}

fn scalar_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn ingredient_values(v: Option<&Value>) -> Result<Vec<String>, String> {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(vec![]);
    };
    let mut out = vec![];
    each_ingredient(v, &mut out)?;
    Ok(out)
}

fn each_ingredient(v: &Value, out: &mut Vec<String>) -> Result<(), String> {
    match v {
        Value::Array(items) => {
            for item in items {
                each_ingredient(item, out)?;
            }
            Ok(())
        }
        Value::String(s) => {
            let line = s.trim();
            if !line.is_empty() {
                out.push(line.to_string());
            }
            Ok(())
        }
        Value::Object(o) => {
            let line = o
                .get("text")
                .and_then(Value::as_str)
                .or_else(|| o.get("name").and_then(Value::as_str))
                .map(str::trim)
                .filter(|s| !s.is_empty());
            match line {
                Some(s) => {
                    out.push(s.to_string());
                    Ok(())
                }
                None => Err("recipeIngredient: each entry must be text".into()),
            }
        }
        _ => Err("recipeIngredient: each entry must be text".into()),
    }
}

fn instruction_texts(v: Option<&Value>) -> Vec<String> {
    let mut out = vec![];
    if let Some(v) = v {
        each_instruction(v, &mut out);
    }
    out
}

fn each_instruction(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Array(items) => {
            for item in items {
                each_instruction(item, out);
            }
        }
        Value::String(s) => push_text(s, out),
        Value::Object(o) => {
            let section = o.get("@type").is_some_and(|t| is_type(t, "howtosection") || is_type(t, "itemlist"));
            if section {
                if let Some(items) = o.get("itemListElement").or_else(|| o.get("itemList")) {
                    each_instruction(items, out);
                }
                return;
            }
            if let Some(text) = o.get("text").and_then(Value::as_str).or_else(|| o.get("name").and_then(Value::as_str)) {
                push_text(text, out);
            } else if let Some(items) = o.get("itemListElement") {
                each_instruction(items, out);
            }
        }
        _ => {}
    }
}

fn push_text(s: &str, out: &mut Vec<String>) {
    let t = s.trim();
    if !t.is_empty() {
        out.push(t.to_string());
    }
}

/// A plain verb for the cook screen. The published step text stays whole.
fn verb_of(text: &str) -> String {
    let word = text.split_whitespace().next().unwrap_or("");
    let letters: String = word.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    if (2..=16).contains(&letters.len()) {
        letters.to_ascii_uppercase()
    } else {
        "COOK".into()
    }
}

fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut hyphen = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            hyphen = false;
        } else if !hyphen && !out.is_empty() {
            out.push('-');
            hyphen = true;
        }
        if out.len() >= 80 {
            break;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}
