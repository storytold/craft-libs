# craft-dcl

Parses DCL dialog definition text into definitions, tiles, attributes and `@include` paths,
each with its line and column. Extracted from the CADCraft change that adds `load_dialog`
(storytold/cadcraft#3565).

The parser reads one string. It does not open files, follow includes, draw tiles or run Lisp:
file lookup, access rules, dialog handles and rendering stay in the app.

Input is treated as hostile: the source size, each stored string, the token count and the group
depth are bounded (`MAX_INPUT_BYTES`, `MAX_STRING_BYTES`, `MAX_TOKENS`, `MAX_DEPTH`).
