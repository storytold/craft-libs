# A number row can step from the value as it is

`Param::step_keeps_decimals()` lets the arrow and Page keys of a plain number row of a form dialog step from the value as it is. With a step of 100, Up takes 101 to 201 instead of 200, and 12.5 to 112.5. Page Up and Shift+Up take ten steps: 101 goes to 1101. It passes on the number field's own option, with its rounding and the row's bounds. It is off by default, so other rows keep their steps (photocraft#29457).

A synthetic native UI trial presses Arrow Up and Arrow Down in a row that opts in, and Arrow Up in one that does not. It does not press the Page keys or Shift.
