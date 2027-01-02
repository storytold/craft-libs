# Optional content (layers): interpretation contract

Two readers interpret the optional-content (layer) entries of a PDF file: `craft_pdf::optional_content` (`properties`, `all_properties`, `layers`, and the edits built on them), and the renderer's reading in the vendored interpreter (`vendor/hayro-interpret/src/ocg.rs` and its callers). This document says what each rule means, where the two readers agree and where they differ on purpose. Both are to be replaced by one shared implementation, which has to pass the same tests.

The tests are in `crates/pdf/tests/optional_content/`. They open a synthetic file, ask the properties reader whether the layer shows, draw the page and look at the pixels, and compare. They assert behaviour only. Clause numbers are those of ISO 32000-2; the text is not quoted.

How to read the tables: **Shared** means both readers give the same answer and a row in `same_meaning` or `same_limits` (`renderer.rs`) asserts it, so a change in one reader fails the suite. **Named difference** means the readers differ on purpose; the test named in the last column pins both sides. **Renderer only** means the rule decides what is drawn, and the properties reader does not read it. **Open** means the readers disagree in a way that looks like a defect, not a choice; it is listed, not pinned, and a test for it does not exist yet.

## Configuration rules (shared unless named)

| Rule | Meaning | Clause | Test |
|---|---|---|---|
| Catalog lookup | `/OCProperties` is read from the catalog, through a reference; a value that is not a dictionary (null, number, array) means there are no groups: the renderer draws everything and the properties reader names no layer | 8.11.4.2 | `a_file_without_a_listing_of_the_group_has_no_layer_and_shows_its_content`, rows "/OCProperties through a reference" |
| `/OCGs` membership | A group is a layer for the properties reader only if `/OCGs` lists it (a reference to a plain dictionary). The renderer reads the state of any group. Named difference: a group that `/OCGs` does not list is shown by the renderer unless `/OFF` names it (`/BaseState /OFF` does not reach it); the properties reader refuses it with `NotALayer`. A null, a reference to a reference, a membership dictionary or a stream in `/OCGs` is no layer | 8.11.4.2 | `a_group_missing_from_ocgs_is_hidden_by_the_renderer_and_not_a_layer_to_the_properties`, `a_listed_group_that_is_null_or_a_reference_is_not_a_layer_to_the_properties`, `a_base_state_of_off_does_not_reach_a_group_that_ocgs_does_not_list` |
| `/D` selection | Only the default configuration `/D` is read, through a reference. `/Configs` is never read. A `/D` that is null or not a dictionary means the default state | 8.11.4.3 | rows "/D through a reference", "/D that is not a dictionary", "alternate configurations are not the default" |
| `/BaseState` | `/OFF` turns every listed group off; `/ON`, `/Unchanged`, an unknown name, a string and a name in another case all act as `/ON`; a name behind a reference is read | 8.11.4.3 | rows on `/BaseState` |
| `/ON` and `/OFF` | `/ON` is applied, then `/OFF`, so `/OFF` wins whatever the order or the duplicates. Only a reference entry counts (a generation other than the group's names another object, a reference to a reference names no group). A list that is not an array is not read. Entries that are not references are skipped | 8.11.4.3 | rows on `/ON`, `/OFF`, "a reference to a reference in /ON", "a list entry with another generation" |
| References to references | Both readers follow at most 32 references from a value and then stop; the value at the end of a longer chain is not read. A cycle ends the chain | 7.3.10 | `the_properties_and_the_renderer_follow_the_same_number_of_references`, row "a reference cycle where a list belongs" |
| `/Intent` | Not read by either reader: a group with `/Intent /Design` shows and hides like any other | 8.11.2.1 | row "/Intent /View changes nothing", `a_locked_layer_is_read_by_the_properties_and_drawn_as_any_other` |
| `/Locked` | Read by the properties reader as `locked`; it does not change what shows. The renderer ignores it. Named difference (the renderer has no edit to protect) | 8.11.4.3 | `a_locked_layer_is_read_by_the_properties_and_drawn_as_any_other` |
| `/AS` with event and category | An application counts when `/Event` is `/View` (name, possibly behind a reference) and `/Category` holds `/View` directly (other entries, including non-names, are skipped); it lists its groups in `/OCGs` (an array, possibly behind a reference; a single reference or a reference to a reference in it is not read). The group then follows its `/Usage /View /ViewState`, over the lists. Entries of `/AS` that are not dictionaries are skipped; an `/AS` that is not an array is not read. A `/Usage` that is not a dictionary, or a state that is not `/ON` or `/OFF` (a string, a missing key), gives no state | 8.11.4.4 | rows "a category beside another is read", "an application's /OCGs ...", "a view state that is a string ...", "entries of /AS that are no dictionary ..." |
| View state applied only when the setting is on | The renderer applies the view state only when its `view_auto_state` setting is on (the default); the properties reader always applies it. Named difference while the setting is off | 8.11.4.4 | `the_view_state_is_applied_by_the_properties_and_by_the_renderer_only_when_its_setting_is_on` |
| Print and Export states | Read by the properties reader only (`print`, `export`). The renderer draws the screen view: a print or export state changes nothing it draws. Named difference | 8.11.4.4, 8.11.2.2 | `a_print_state_is_read_by_the_properties_and_not_by_the_renderer`, `an_export_state_is_read_by_the_properties_and_not_by_the_renderer` |

## Content rules (renderer only)

The properties reader reads and writes groups; it does not decide what a content stream shows. The renderer does, and the tests in `content.rs` pin it so the shared implementation keeps it.

| Rule | Meaning | Clause | Test |
|---|---|---|---|
| `/OC` on marked content | `/OC /Name BDC ... EMC` finds `Name` in the page's `/Resources /Properties` (an indirect object) and hides the content between BDC and EMC while the group is off. A sequence inside a hidden one stays hidden | 8.11.3.2 | `content_finds_its_group_through_the_page_properties`, `a_sequence_is_hidden_by_the_sequences_around_it` |
| `/OC` on forms and images | A form or an image whose `/OC` names a group that is off is not drawn; a form that shows can still hold a sequence that hides | 8.11.3.3 | `a_form_or_image_is_shown_or_hidden_by_its_own_group`, `a_form_and_what_is_inside_it_both_decide` |
| Annotations | The appearance stream's own `/OC` is honoured like a form's | 12.5.2, 8.11.3.3 | `an_annotation_appearance_is_hidden_by_its_own_group` |
| `/OCMD` with `/P` | `/OCGs` (one reference, or an array) with `/P` of `/AllOn`, `/AnyOn`, `/AnyOff` or `/AllOff`. A missing or unknown `/P` is `/AnyOn`. Empty or missing `/OCGs` shows | 8.11.2.2 | `a_membership_policy_follows_the_states_of_its_groups`, `a_membership_dictionary_that_is_missing_or_malformed_reads_as_far_as_it_can` |
| `/OCMD` with `/VE` | `/And`, `/Or` (one or more operands) and `/Not` (exactly one) over group references and nested expressions. A valid `/VE` wins over `/OCGs` and `/P`. A malformed one (unknown operator, wrong operand count, an operand that is no listed group, nesting past 32 arrays) is ignored, and `/OCGs` and `/P` decide. The limit is pinned at the boundary: 33 nested arrays are read and 34 are not | 8.11.2.2 | `a_visibility_expression_combines_its_groups_and_the_expressions_inside_it`, `a_malformed_visibility_expression_is_ignored_and_the_groups_and_policy_decide`, `a_visibility_expression_nested_past_the_limit_is_ignored`, `a_visibility_expression_is_read_by_the_renderer_and_its_dictionary_is_no_layer` |
| `/Type` missing on a membership dictionary | Read as a group, which is on unless a list names it | 8.11.2.2 | `a_membership_dictionary_without_its_type_is_read_as_a_group` |
| A membership dictionary is no layer | `properties` refuses it (`NotALayer`) even when `/OCGs` lists it | 8.11.2.2 | `a_membership_dictionary_is_not_a_layer`, `a_membership_dictionary_that_ocgs_lists_is_still_not_a_layer` |

## Limits

| Limit | Value | Test |
|---|---|---|
| View applications read | 256; the 257th is not | row "the 257th application is not" |
| Categories read per application | 16 | `same_limits` rows |
| Groups read across all View applications | 4,096, shared by the applications; an application for another event or category does not spend it | rows on the group budget |
| Applications of other events before a View one | they count as applications: the 256th position still reads | rows "the 256th application is read behind ...", "the 257th is not" |
| Reference chain | 32 hops | `the_properties_and_the_renderer_follow_the_same_number_of_references` |
| Expression nesting | 32 (33 arrays read, 34 not) | `a_visibility_expression_nested_past_the_limit_is_ignored` |
| Print and Export applications, properties reader only | 1,024 applications, 65,536 groups (categories count); the renderer reads no such application. Named difference | `the_print_state_is_read_further_into_the_applications_than_the_view_state` |
| Work of one call | `LayerError::TooMuchWork`, for a read or an edit; the two limits and what counts towards them are in the `optional_content` module documentation. Properties reader only | `tests/optional_content/work.rs` (`a_run_of_layers_shares_one_work_budget` and the tests around it) |

## Open: the readers disagree, and it looks like a defect

These are recorded as found, with no test that pins them, so the shared implementation decides them.

1. **An annotation's own `/OC` is not read.** The renderer draws an annotation whose dictionary has `/OC` naming a group that is off; only the appearance stream's `/OC` counts (12.5.2 lists `/OC` on the annotation).
2. **The tag of BDC is not checked.** `/Span /M BDC` with a property list naming an off group hides its content, as if the tag were `/OC` (14.6, 8.11.3.2).
3. **A direct membership dictionary in `/Resources /Properties` is not evaluated.** It has no object number, so the renderer treats the sequence as plain marked content and shows it. The same direct dictionary as an XObject's `/OC` is evaluated.
4. **A missing object is read differently by the two content paths.** A BDC property that names a missing object listed in `/OFF` hides the content (the state is looked up by object number); an XObject whose `/OC` names the same missing object is drawn.
5. **Expressions need `/D`.** When `/OCProperties` has no `/D`, the renderer knows no group, so every `/VE` over group operands is malformed and `/OCGs` and `/P` decide.

Unpinned extension: a BDC inline dictionary with `/OC` holding a reference (`/OC << /OC 5 0 R >> BDC`) is read by the renderer and has no clause.
