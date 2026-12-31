# FONDUE-SITE-13 (draft)

**Claim.** A cook can put the open recipe on a grocery list at a chosen number of batches or servings, and add more recipes to the same list. The list is what those recipes need as the cook would make them now: picks, pantry and variations are applied, a building block is listed by its ingredients, and the same ingredient is added up within one kind of measure. Amounts that cannot be added are shown side by side, never converted into each other. The list is grouped by ingredient, and an ingredient sold by the package says how many to buy and how much is used. What is on the list is in the log and has one Undo; ticks stay in the browser, survive a reload, and clear when the amount they were made against changes. The list can be copied as plain text and printed on its own. List is for planning and reads the ticks; only Trip changes them (amended 2026-12-31, approved by Patrick). Ticks in the browser are the public page's way only; a build with a household list keeps its own.

**Interface.** The hosted page in a browser: the Recipes, List and Trip screens, their controls, print media, the clipboard, `window.fondue` (`get_grocery_list`, `set_grocery_list`), the engine's `grocery` command and `events`, and a page reload.

**Forbids.**
- Volume added to weight, or either added to a count.
- An ingredient a variation dropped still on the list, or a variation's added step that goes unmentioned on the list.
- A ticked line that stays ticked after its amount changed, or a tick lost on reload.
- A change to what is on the list that appends no event, offers no Undo, or a refused change that appends one.
- A pantry habit about melting cheese putting pre-shredded or processed cheese into Uncle Mark's sausage balls.
- A tick control anywhere but Trip.
- Page controls on the printed list.

**Permits.** Store sections once the data carries them. An amount written as parts ("¾ cup + 2 Tbsp"), or marked "≈" when it is not a kitchen measure. A browser that refuses the clipboard being shown the text to copy by hand.

**Done when.** On the hosted page, Uncle Mark's sausage balls at one batch list 1 lb hot pork sausage, 1¾ cups Bisquick, and two 8 oz blocks of cheddar with half of the sharp block used; 96 sausage balls doubles every amount. The `grocery` tests pass in CI.
