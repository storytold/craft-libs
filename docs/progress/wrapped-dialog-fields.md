# Wrapped dialog fields

Content-sized forms retain their height and scrolling extent from the width their children actually receive. A natural minimum width remains an intrinsic size hint; it no longer makes the retained column sweep wider than its bounded room. A narrower final column also causes a replacement measurement.

Side actions reserve their measured width before a body measurement is retained. The real scroll viewport follows the allocated inner body, keeping fields and footer actions in separate bands.

Original synthetic native UI trials cover plain and tabbed forms, conditional paired fields, actual focus actions and complete accessible bounds after a resize. Additional trials exercise long side and bottom action layouts, wheel input, scrollbar dragging, focus at both ends, footer separation and narrow-to-wide reflow without excess scrolling in short forms.
