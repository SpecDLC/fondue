# FONDUE-SITE-14 (draft)

**Claim.** When the built-in recipes change, a returning visitor keeps what they added: imported and saved recipes, settings, ratings, recorded times, the cook in progress, the grocery list and their edits with Undo. These are replayed on top of the new built-in data. The saved log from before is kept in the browser.

**Interface.** The hosted page in a browser: `window.fondue` (`load_recipe`, `get_sheet`, `get_grocery_list`), `localStorage`, a page reload, and the engine's `rebase` command.

**Forbids.**
- An imported recipe that is missing or altered after the built-in recipes change.
- A saved version of a built-in recipe lost because that recipe was revised.
- A visitor's recipe replacing, or replaced by, a new built-in recipe that takes the same id. Both are kept, and the visitor's is marked "(yours)".

**Permits.** A revision id changing when the recipe it builds on changed. A built-in ingredient definition winning over a visitor's definition with the same id. An entry that no longer fits the new data being left out.

**Done when.** A page that holds an imported recipe is reloaded against a changed seed and lists the recipe unchanged. The `seed_version` tests pass in CI.
