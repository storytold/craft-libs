# craft-dcl

Parses DCL dialog definition text into definitions, tiles, attributes and `@include` paths,
each with its line and column. Extracted from the CADCraft change that adds `load_dialog`
(storytold/cadcraft#3565).

The parser reads one string. It does not open files, follow includes, draw tiles or run Lisp:
file lookup, access rules, dialog handles and rendering stay in the app.

Input is treated as hostile: the source size, each stored string, the token count and the group
depth are bounded (`MAX_INPUT_BYTES`, `MAX_STRING_BYTES`, `MAX_TOKENS`, `MAX_DEPTH`).

## Supported subset

The parser accepts a subset of DCL.

- **ASCII only.** Any byte of 128 or more is an error, in names, quoted labels and values,
  `@include` paths, and `//` and `/* */` comments. Convert text to ASCII before parsing.
- **Limited numbers.** An attribute value may be an optional `-`, digits, and an optional `.` with
  zero or more digits. Without a `.` it is a 32-bit integer; with one it is a finite `f64`.
  A leading `+` or `.`, an exponent, hexadecimal, and digit separators are errors.
- Quoted text decodes only `\\`, `\"`, `\n` and `\t`; any other escape is an error.

The details are in the crate documentation (`cargo doc -p craft-dcl`).
