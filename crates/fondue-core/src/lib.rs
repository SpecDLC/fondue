//! fondue-core: an event-sourced recipe graph.
//!
//! - `model`   — one node type (concept, item, preparation, gathering), slots, canons, contracts
//! - `state`   — the event log and the projection folded from it
//! - `resolve` — profile-aware resolution, contract checks, deltas, folding, lockfile, portal, diff
//! - `grocery` — the shopping list projected from the recipes on a cook's list
//! - `rebase`  — a visitor's saved log moved onto a newer seed
//! - `household` — the events from all of a household's phones, merged
//! - `flags`   — the feature-flag registry
//! - `scan`    — barcode scans, a second log, and what they match on the grocery list
//! - `api`     — JSON command surface used by the WASM shell and tests

pub mod api;
pub mod flags;
pub mod grocery;
pub mod household;
pub mod model;
mod rebase;
pub mod resolve;
pub mod scan;
pub mod shopping;
mod schema;
pub mod state;

/// The demo seed: butter to mac and cheese to a Sunday dinner.
pub const SEED: &str = include_str!("../../../seed/events.json");

pub fn seed_events() -> Vec<state::Event> {
    serde_json::from_str(SEED).expect("seed/events.json must parse")
}
