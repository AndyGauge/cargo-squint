+++
title = "cargo squint"
sort_by = "date"
+++
`cargo squint` checks every file with a fast syntax pass and asks rust-analyzer only where a rule needs types. A `.squint` file in any folder decides which rules apply there, how loud they are, and which of your own to add: deprecate your APIs, require an argument's variant, an attribute's value. Recipes below, each one tested; the user guide and research alongside.
