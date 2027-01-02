# Docked pane measure width

A docked pane measures its body in the slot its host gives it: its extent along its edge, never more than the room left for it. Before, the measuring run took the whole room the pane was shown from, so content that wraps to the pane's width (a wrapping row, a paragraph, a field of several lines) measured fewer lines than the pane showed, and a scrolling body stopped that far before its end.

Two UI trials dock a pane of cards whose button rows and text fields wrap, turn the wheel until the body stops and check that the last card's buttons are in view, at the start and the end edge.
