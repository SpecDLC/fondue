# FONDUE-SITE-15 (draft)

**Claim.** A step with no set time may carry an estimated range of minutes. The range counts toward the recipe's total, and every figure that includes it says it is an estimate. A cook can record how long a step, or the whole recipe, really took. The record is in the log, has one Undo and survives a reload.

**Interface.** The hosted page in a browser: the recipe card, the Make it yours sheet, the Cook step, `window.fondue` (`load_recipe`, `get_sheet`, `log_time`), the engine's `times` command and `events`, and a page reload.

**Forbids.**
- A total that leaves an estimated step out, or that shows an estimate as a set time.
- A timer offered for an estimated step.
- A recorded time that changes the estimate, or that cannot be taken back.
- A time of zero, above a day, or for a step the recipe does not have being recorded.

**Permits.** Nothing yet comparing recorded times with estimates. A recorded time staying with a step after the recipe is revised, when the step's words are unchanged.

**Done when.** On the hosted page, Uncle Mark's sausage balls read "about 38–45 min, part estimated", rolling shows 8–15 min, and a recorded 14 min is shown after a reload. The `timing` tests pass in CI.

**Not built.** Reviews, sharing recorded times between cooks, and revising an estimate from them.
