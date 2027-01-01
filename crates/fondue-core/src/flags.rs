//! The one registry of Fondue's feature flags.
//!
//! A flag is on for a household when three things hold: it is compiled into this
//! build (a Cargo feature), it is switched on (its default, unless the household
//! log says otherwise), and every flag it depends on is on. The household's
//! switches are events in its log (`feature_enabled`, `feature_disabled`), so
//! they sync and replay like everything else. See docs/design/feature-flags.md.

use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;

/// The product that owns a flag (docs/products, on the docs/product-scopes branch).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Product {
    Recipes,
    Cooking,
    ShoppingList,
    TripScan,
    ProductCatalog,
    Prices,
    MealPlanning,
    Pantry,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct FlagInfo {
    pub id: &'static str,
    /// What a person sees next to the switch.
    pub label: &'static str,
    pub owner: Product,
    /// On unless the household says otherwise.
    pub default_on: bool,
    #[serde(skip)]
    pub needs: &'static [FeatureFlag],
    /// The Cargo feature that compiles it in has the same name as the id.
    #[serde(skip)]
    pub compiled: bool,
}

macro_rules! flags {
    ($($variant:ident = $id:literal, $label:literal, $owner:ident, $default:literal, [$($need:ident),*];)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
        pub enum FeatureFlag {
            $($variant),*
        }

        impl FeatureFlag {
            /// Every flag, each after the flags it depends on.
            pub const ALL: &'static [FeatureFlag] = &[$(FeatureFlag::$variant),*];

            pub fn info(self) -> FlagInfo {
                match self {
                    $(FeatureFlag::$variant => FlagInfo {
                        id: $id,
                        label: $label,
                        owner: Product::$owner,
                        default_on: $default,
                        needs: &[$(FeatureFlag::$need),*],
                        compiled: cfg!(feature = $id),
                    }),*
                }
            }
        }
    };
}

flags! {
    Recipes = "recipes", "Recipes", Recipes, true, [];
    Cook = "cook", "Cook mode", Cooking, true, [Recipes];
    ShoppingList = "shopping_list", "Grocery list", ShoppingList, true, [];
    Trip = "trip", "Trip at the store", TripScan, true, [ShoppingList];
    Scanner = "scanner", "Barcode scanning", TripScan, true, [Trip];
    PriceEntry = "price_entry", "Prices while shopping", Prices, true, [Trip];
    History = "history", "Trip history", TripScan, true, [Trip];
    Receipts = "receipts", "Receipt corrections", Prices, true, [History];
    CatchUp = "catch_up", "Catch up on unknown products", ProductCatalog, true, [Scanner];
    ProductLookup = "product_lookup", "Look up unknown barcodes (Open Food Facts)", ProductCatalog, true, [Scanner];
    MealPlanning = "meal_planning", "Meal plan", MealPlanning, false, [Recipes, ShoppingList];
    Pantry = "pantry", "Pantry", Pantry, false, [ShoppingList];
    Prices = "prices", "Price comparison", Prices, false, [History];
}

impl FeatureFlag {
    pub fn parse(id: &str) -> Option<FeatureFlag> {
        Self::ALL.iter().copied().find(|f| f.info().id == id)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct FlagState {
    #[serde(flatten)]
    pub info: FlagInfo,
    pub compiled_in: bool,
    /// The household's own switch, or the default.
    pub switched_on: bool,
    /// What the page should go by.
    pub on: bool,
    pub needs_ids: Vec<&'static str>,
    /// A flag it depends on that is off, when that is why it is off.
    pub blocked_by: Option<&'static str>,
}

/// The household's switches, from its events in order. A flag this build does not
/// know (a newer phone set it) is passed over.
#[derive(Default, Clone)]
pub struct Switches(BTreeMap<FeatureFlag, bool>);

impl Switches {
    pub fn apply(&mut self, body: &Value) {
        let on = match body.get("type").and_then(Value::as_str) {
            Some("feature_enabled") => true,
            Some("feature_disabled") => false,
            _ => return,
        };
        if let Some(flag) = body.get("flag").and_then(Value::as_str).and_then(FeatureFlag::parse) {
            self.0.insert(flag, on);
        }
    }

    pub fn resolve(&self) -> Vec<FlagState> {
        let mut on: BTreeMap<FeatureFlag, bool> = BTreeMap::new();
        FeatureFlag::ALL
            .iter()
            .map(|&flag| {
                let info = flag.info();
                let switched_on = self.0.get(&flag).copied().unwrap_or(info.default_on);
                let blocked_by = info.needs.iter().find(|n| !on.get(*n).copied().unwrap_or(false)).map(|n| n.info().id);
                let is_on = info.compiled && switched_on && blocked_by.is_none();
                on.insert(flag, is_on);
                FlagState { compiled_in: info.compiled, switched_on, on: is_on, needs_ids: info.needs.iter().map(|n| n.info().id).collect(), blocked_by, info }
            })
            .collect()
    }
}
