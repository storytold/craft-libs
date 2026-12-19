# Number-field popup edit targets

Changing a number field's edit target closes its open slider before an old child gesture can write into the new binding, including when both targets hold the same number. The popup's saved rollback and adopted-gesture state are discarded with that opening.

Regression gestures cover held and releasing presses, both slider Escape policies, equal and different values, preservation of the old binding, and fresh edits on the new target. Same-target gestures keep their existing behavior.
