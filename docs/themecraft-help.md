# ThemeCraft help

ThemeCraft edits themes for the Craft apps. Shortcuts use Cmd on macOS and Ctrl on Windows and Linux.

## What a theme is

A theme is a set of colours, shapes and sizes. Every Craft app takes its look from it, so one change can restyle the whole suite.

- A theme has six **seeds**: `neutral`, `accent`, `good`, `warn`, `bad` and `info`. Each seed makes a scale of steps, `neutral-1` to `neutral-12`.
- A **role** is a place a colour is used, such as `surface.panel` or `accent.solid`. Each role takes its colour from a seed step.
- The theme also holds a **shape** (corner radius, edge style) and, as companions, an **icon pack** and an **app-icon set**.
- A theme can have a Light variant, a Dark variant or both.

Built-in themes cannot be changed. Save a copy of one to start your own.

## The window

| Part | Use |
|---|---|
| Menu bar | File, Edit, View, Theme, Window and Help |
| Basics | The seeds and their scales, the shape. A seed row with overridden roles says `4 overrides` (hover for the list); the reset button beside it clears them, so the seed drives them again |
| Roles | Every colour role, with its colour in each mode |
| Inspector | Details of what you selected |
| Issues | Colours that are hard to read |
| Changes | What you changed |
| Icons, App icons | The theme's icons |
| Library | The themes, icon packs and app-icon sets you saved |
| Preview | The theme applied to sample screens |

Window › each panel shows it. Window › Reset Panels restores the layout.

The bar over the preview picks the scene, the mode (Light, Dark or side by side), the contrast, the density and the scope. The bar at the bottom shows the theme's base, your changes and the issues. Click an item there to open its panel.

## Change a colour

1. Click a seed in Basics, or a role in Roles. The Inspector shows it. Editing a seed in Basics selects it too. The Seed inspector lists the roles it drives and, under `N overrides` and a broken-link icon, the roles you overrode that it would drive; a seed whose roles are all overridden changes nothing until they follow it again. The reset button beside the override count (in the seed row and in the Inspector) clears those overrides in one undo step.
2. Change the colour there. Every role that depends on it moves too.
3. Undo with Edit › Undo (`Cmd+Z`).

Next to each role is an icon:

- A link icon: the role follows its source (`neutral-6`). It moves when the seed moves.
- A broken-link icon: you overrode the role (`#3A3A3A`). It stays where you put it.

To make a role follow again, click its broken-link icon (tooltip `Follow neutral-6`). The revert arrow (↺) in the Inspector puts a mode back to its saved value.

**App.** The App control in the Preview bar and Theme › Scope set who your edit applies to: All apps (the theme), or one app. Choosing an app shows its scene and its own values in the Preview; the bar reads "WordCraft · 17 own roles", and the other roles come from the theme. An app's own values are kept apart. Theme › Remove App Values deletes them. The contrast control picks Standard or High Contrast values.

**Variants.** Theme › Variants makes the theme Light and Dark, Light Only or Dark Only.

## Find where a colour shows

- **Pick tool.** Press `I` or click the eyedropper in the context bar (Theme › Pick Tool). The pointer becomes an eyedropper and the bar says what to do. Click a part of the preview: the Inspector shows the roles that part uses, and the tool turns off. `Esc` turns it off without a pick. `Cmd`/`Ctrl`-click a part picks once without turning the tool on.
- **Used by.** A role or seed shows how many places in the current scene paint it. A role lists one row per part and state, `Tab › underline · selected  3`; click a row to outline only those places. Uses in states nothing is drawn in now are listed as `also on hover · pressed` and not outlined.
- **Preview Current Theme in ThemeCraft.** View › Preview Current Theme in ThemeCraft (the palette in the context bar) makes ThemeCraft's own windows and panels wear the theme you are editing; a built-in theme shows unchanged until you save a copy.
- **Show Uses.** Outlines are off until you ask: View › Show Uses (`Cmd+Shift+H`), the eye in the context bar or the Inspector, Show Uses in a role's context menu, or a Used by row outline the places of that one role (or of that row) and show the Inspector's Used by. It is off for a seed; pick one of its roles. The context bar names what the outlines mark: the colour, its code and the number of places. Its ×, Esc in the preview, or selecting anything else clears them.
- **Show.** In Issues, the eye button outlines the places of one pair.

## Contrast issues

Issues lists text and background pairs that are hard to read. Click a row to select it.

Fix Contrast… lists a suggested colour for each failing pair, with a check box. Choose the ones you want and apply them. All of them undo in one step. Copy Report copies the list.

## Compare

- **Side by Side.** View › Mode › Side by Side shows Light and Dark together.
- **Compare with Base.** Hold `Shift+\` to see the theme this one was copied from.
- **Before and After.** Hold `\` to see the theme as you last saved it.
- **Compare with Theme….** Shows another theme beside this one.
- **Changes.** The panel lists every difference. Choose Since last save or Since followed by the base theme's name; the second is disabled, with the reason, when the theme isn't based on another theme. A line above the list counts the changes (`4 changes since you last saved`, `12 differences from ArtCraft`). Revert undoes one row. Revert All reverts every change as one undo step, since saved or since base.
- **Knob and Wells.** Basics shows each choice as a small picture of the shape: Knob is the slider thumb (Round or Tab), Wells the foreground and background colour wells (Square or Round).
- **Highlight Changes.** View › Highlight Changes (`Cmd+Alt+H`) outlines the places your changes touch.

The Scene menu in the context bar picks what the preview shows: Components, States, the app layouts, Icons and App Icons.

## Save and share

| Do | Menu | Shortcut |
|---|---|---|
| Start a theme | File › New Theme… | `Cmd+N` |
| Open a file | File › Open… (`.crafttheme` or `.json`), or drop it on the window | `Cmd+O` |
| Save | File › Save | `Cmd+S` |
| Save under a new name | File › Save As… | `Cmd+Shift+S` |
| Save a copy and keep editing | File › Save a Copy… | `Cmd+Alt+S` |
| Go back to the saved version | File › Revert to Saved | |
| Put a theme file in the library | File › Add to Library | |
| Give the theme to someone | File › Export › Theme File… (writes a `.crafttheme` file) | `Cmd+E` |
| Name, variants, contrast | File › Theme Info… | `Cmd+I` |

ThemeCraft keeps a draft of unsaved changes and restores it the next time you open the app. If the file changed on disk since you opened it, Save asks whether to Reload, Overwrite or Save As.

To use a theme in the apps, open its More menu in Library, or choose Theme › Use in, and pick All Apps or one app. Built-in themes are listed at the end of Library and can be used the same way, which is how you go back to one. Using a theme in All Apps replaces each app's own pick of a theme; using it in one app changes only that app. Each row shows who uses the theme, and a thumbnail: a small window in the theme's colours, light mode at the start and dark mode at the end (a one-variant theme shows its own half). The apps' Appearance list uses the same thumbnail. The eye icon on a library theme shows it in the apps' Appearance menus or hides it there; a theme you use is shown, a new copy starts hidden, and a theme in use cannot be hidden or deleted.

## Icons and app icons

- **Icons.** Shows how much of the icon pack is replaced and the stroke width. Select an icon, then use Replace… or drop an SVG file on it. ↺ puts the icon back as saved.
- **App icons.** Shows each app's icon. Replace the source drawing, or a drawing for one small size.

Export the icon pack or the app-icon set with File › Export › Icon Set… and App-Icon Set….

Agents can make and edit themes through `themecraft-cli`; see themecraft-mcp.md.
