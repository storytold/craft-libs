//! The profile prompt's automation fields follow its question, and its Assign profile list and convert box follow the
//! chosen action.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::Mixed;
use craft_color_ui::ui::{ProfileAction, ProfileAnswer, ProfileMismatchDialog, ProfileMode, ProfileQuestion};
use craft_ui::contract::Role;
use craft_ui::dialog::{DialogHost, DialogId, DialogResult};
use craft_ui::testing::{Fixture, Room, Target, trial};
use egui::{Context, Key, Modifiers};
use serde_json::{Value, json};

/// Two choices of a Missing Profile prompt, and the convert box, as they read.
const ASSIGN_WORKING: &str = "Assign working space";
const ASSIGN_PROFILE: &str = "Assign profile:";
const CONVERT: &str = "Convert to the working space after assigning";

/// The fields of the open dialog `id`, as `ui.inspect` lists them.
fn fields(host: &DialogHost, id: DialogId) -> Value {
    host.open_dialogs().into_iter().find(|dialog| dialog.id == id).and_then(|dialog| dialog.fields).unwrap_or(Value::Null)
}

/// A Missing Profile prompt for an RGB scan.
fn missing() -> ProfileMismatchDialog {
    ProfileMismatchDialog::new("scan.tif", ProfileMode::Rgb, ProfileQuestion::missing("sRGB IEC61966-2.1"))
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// `dialog` open on a host that a fixture runs each pass.
fn shown(dialog: ProfileMismatchDialog) -> (Fixture, Rc<RefCell<DialogHost>>) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(dialog);
    let running = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| running.borrow_mut().run(ui));
    fixture.in_room(Room::Dialog).settle();
    (fixture, host)
}

/// Clicks the radio that reads `choice`.
fn choose(fixture: &mut Fixture, choice: &str) {
    let tree = fixture.tree();
    let radio = fixture.by_role(Role::RADIO_BUTTON).into_iter().find(|radio| tree.name_of(radio.node) == Some(choice));
    let radio = radio.unwrap_or_else(|| panic!("the {choice} radio"));
    fixture.click(&radio).settle();
}

/// The closed field of the Assign profile list.
fn list(fixture: &Fixture) -> Target {
    *fixture.by_role(Role::COMBO_BOX).first().expect("the Assign profile list")
}

/// Opens the Assign profile list: its rows, and the room it leaves before the first row.
fn open_list(fixture: &mut Fixture) -> (Vec<Target>, f32) {
    let field = list(fixture);
    fixture.click(&field).settle();
    let rows = fixture.by_role(Role::LIST_BOX_OPTION);
    let room = fixture.by_role(Role::LIST_BOX).first().expect("the open list").rect;
    let lead = rows.first().expect("a first row").rect.top() - room.top();
    (rows, lead)
}

/// Clicks OK and takes the answer.
fn ok(fixture: &mut Fixture, host: &Rc<RefCell<DialogHost>>) -> Option<ProfileAnswer> {
    let button = fixture.by_label("OK").expect("the OK button");
    fixture.click(&button).settle();
    host.borrow_mut().take::<ProfileMismatchDialog>().and_then(DialogResult::ok)
}
/// The Assign profile list is offered with a profile list only; `profile` refuses a name not listed; OK answers the
/// name for Assign profile and none for another action.
#[trial]
fn assign_profile_answers_the_profile_chosen_in_its_list() {
    let ctx = Context::default();
    let mut host = DialogHost::new();
    let names = || vec!["Dot Gain 20%".to_owned(), "Gray Gamma 2.2".to_owned()];
    let missing = || ProfileMismatchDialog::new("scan.tif", ProfileMode::Gray, ProfileQuestion::missing("Gray Gamma 2.2"));

    let id = host.open(missing());
    assert!(host.set_json_field(&ctx, id, "profile", json!("Dot Gain 20%")).is_err_and(|e| e.contains("unknown field")), "no list, no field");
    assert!(host.set_json_field(&ctx, id, "action", json!("assignProfile")).is_err(), "no list, no Assign profile");
    assert!(host.cancel_by_id(&ctx, id));
    host.take::<ProfileMismatchDialog>();

    let id = host.open(missing().profiles(names()));
    assert_eq!(fields(&host, id), json!({"action": "leaveAsIs", "profile": "Dot Gain 20%"}));
    assert!(host.set_json_field(&ctx, id, "profile", json!("Nope")).is_err_and(|e| e.contains("can't take")));
    assert_eq!(host.set_json_field(&ctx, id, "profile", json!("Gray Gamma 2.2")), Ok(()));
    assert!(host.confirm_by_id(&ctx, id));
    let answer = host.take::<ProfileMismatchDialog>().and_then(DialogResult::ok);
    assert_eq!(answer.map(|answer| (answer.action, answer.profile)), Some((ProfileAction::LeaveAsIs, None)));

    let id = host.open(missing().profiles(names()));
    assert_eq!(host.set_json_field(&ctx, id, "action", json!("assignProfile")), Ok(()));
    assert_eq!(host.set_json_field(&ctx, id, "profile", json!("Gray Gamma 2.2")), Ok(()));
    assert!(host.confirm_by_id(&ctx, id));
    let answer = host.take::<ProfileMismatchDialog>().and_then(DialogResult::ok);
    assert_eq!(answer.map(|answer| (answer.action, answer.profile)), Some((ProfileAction::AssignProfile, Some("Gray Gamma 2.2".to_owned()))));

    let mismatch =
        ProfileMismatchDialog::new("poster.psd", ProfileMode::Rgb, ProfileQuestion::mismatch("Adobe RGB (1998)", "sRGB")).profiles(names());
    let id = host.open(mismatch);
    assert_eq!(fields(&host, id), json!({"action": "useEmbedded"}), "a mismatch has no profile list");
}

/// A mismatch takes its three actions and, only when rememberable, `remember`; a missing profile has no `discard`;
/// OK answers the action and the box as set.
// craft-color-ui has no craft-automation dev-dependency (color/Cargo.toml is dialogs-w6's), so the trial drives the
// by-id host calls `dialog_method` makes for `ui.dialog.set` and `ui.dialog.confirm`.
#[trial]
fn profile_prompt_fields_set_and_confirm() {
    let ctx = Context::default();
    let mut host = DialogHost::new();

    let id = host.open(ProfileMismatchDialog::new("poster.psd", ProfileMode::Rgb, ProfileQuestion::mismatch("Adobe RGB (1998)", "sRGB")));
    assert_eq!(fields(&host, id), json!({"action": "useEmbedded"}), "no `remember` without rememberable");
    assert!(host.set_json_field(&ctx, id, "remember", json!(true)).is_err_and(|e| e.contains("unknown field")));
    for action in ["useEmbedded", "convertToWorking", "discard"] {
        assert_eq!(host.set_json_field(&ctx, id, "action", json!(action)), Ok(()), "a mismatch takes {action}");
    }
    assert!(host.set_json_field(&ctx, id, "action", json!("leaveAsIs")).is_err_and(|e| e.contains("can't take")));
    assert!(host.cancel_by_id(&ctx, id));
    host.take::<ProfileMismatchDialog>();

    let dialog = ProfileMismatchDialog::new("poster.psd", ProfileMode::Rgb, ProfileQuestion::mismatch("Adobe RGB (1998)", "sRGB")).rememberable(true);
    let id = host.open(dialog);
    assert_eq!(fields(&host, id), json!({"action": "useEmbedded", "remember": false}));
    assert_eq!(host.set_json_field(&ctx, id, "action", json!("convertToWorking")), Ok(()));
    assert!(host.set_json_field(&ctx, id, "remember", json!("yes")).is_err_and(|e| e.contains("can't take")));
    assert_eq!(host.set_json_field(&ctx, id, "remember", json!(true)), Ok(()));
    assert!(host.confirm_by_id(&ctx, id));
    let answer = host.take::<ProfileMismatchDialog>().and_then(DialogResult::ok);
    assert_eq!(answer.map(|ProfileAnswer { action, remember, .. }| (action, remember)), Some((ProfileAction::ConvertToWorking, true)));

    let missing = ProfileMismatchDialog::new("scan.tif", ProfileMode::Gray, ProfileQuestion::missing("Gray Gamma 2.2")).rememberable(true);
    let id = host.open(missing);
    assert_eq!(fields(&host, id), json!({"action": "leaveAsIs"}), "a missing profile never remembers");
    assert!(host.set_json_field(&ctx, id, "action", json!("discard")).is_err_and(|e| e.contains("can't take")));
    assert_eq!(host.set_json_field(&ctx, id, "action", json!("assignWorking")), Ok(()));
    assert!(host.confirm_by_id(&ctx, id));
    let answer = host.take::<ProfileMismatchDialog>().and_then(DialogResult::ok);
    assert_eq!(answer.map(|answer| (answer.action, answer.remember)), Some((ProfileAction::AssignWorking, false)));
}

/// `convert` takes no input until Assign profile is the action, and then a boolean only. OK answers the tick for Assign
/// profile. Another action unticks the box, and the tick is not back with Assign profile.
#[trial]
fn the_convert_box_answers_only_with_assign_profile() {
    let ctx = Context::default();
    let mut host = DialogHost::new();
    let asking = || missing().profiles(names(&["Display P3", "Wide Gamut"])).convertible(true);

    let id = host.open(asking());
    assert_eq!(fields(&host, id)["convert"], json!(false));
    assert!(host.set_json_field(&ctx, id, "convert", json!(true)).is_err_and(|e| e.contains("takes no input")), "disabled under Leave as is");
    assert_eq!(host.set_json_field(&ctx, id, "action", json!("assignProfile")), Ok(()));
    assert!(host.set_json_field(&ctx, id, "convert", json!("yes")).is_err_and(|e| e.contains("can't take")));
    assert_eq!(host.set_json_field(&ctx, id, "convert", json!(true)), Ok(()));
    assert!(host.confirm_by_id(&ctx, id));
    let answer = host.take::<ProfileMismatchDialog>().and_then(DialogResult::ok);
    assert_eq!(answer.map(|answer| (answer.action, answer.convert)), Some((ProfileAction::AssignProfile, true)));

    let id = host.open(asking());
    assert_eq!(host.set_json_field(&ctx, id, "action", json!("assignProfile")), Ok(()));
    assert_eq!(host.set_json_field(&ctx, id, "convert", json!(true)), Ok(()));
    assert_eq!(host.set_json_field(&ctx, id, "action", json!("assignWorking")), Ok(()));
    assert_eq!(fields(&host, id)["convert"], json!(false), "another action unticks the box");
    assert_eq!(host.set_json_field(&ctx, id, "action", json!("assignProfile")), Ok(()));
    assert_eq!(fields(&host, id)["convert"], json!(false), "and the tick is not back with Assign profile");
    assert!(host.confirm_by_id(&ctx, id));
    let answer = host.take::<ProfileMismatchDialog>().and_then(DialogResult::ok);
    assert_eq!(answer.map(|answer| (answer.action, answer.convert)), Some((ProfileAction::AssignProfile, false)));
}

/// A refused list of fields leaves the convert box as it was: unticked after a list that chose Assign profile and ticked
/// it, ticked after a list that chose another action.
#[trial]
fn a_refused_list_of_fields_leaves_the_convert_box_as_it_was() {
    let ctx = Context::default();
    let mut host = DialogHost::new();
    let id = host.open(missing().profiles(names(&["Display P3", "Wide Gamut"])).convertible(true));
    let refused = |host: &mut DialogHost, list: &[(&str, Value)]| {
        let list: Vec<(String, Value)> = list.iter().map(|(field, value)| ((*field).to_owned(), value.clone())).collect();
        host.set_json_fields(&ctx, id, &list).is_err()
    };
    let unlisted = ("profile", json!("Not listed"));

    let before = fields(&host, id);
    assert!(refused(&mut host, &[("action", json!("assignProfile")), ("convert", json!(true)), unlisted.clone()]));
    assert_eq!(fields(&host, id), before, "the list's tick is gone with its choice");

    assert_eq!(host.set_json_field(&ctx, id, "action", json!("assignProfile")), Ok(()));
    assert_eq!(host.set_json_field(&ctx, id, "convert", json!(true)), Ok(()));
    let before = fields(&host, id);
    assert!(refused(&mut host, &[("action", json!("leaveAsIs")), unlisted]));
    assert_eq!(fields(&host, id), before, "the tick the list took away is back");
}

/// The convert box stands under the list, disabled and unticked until Assign profile is the choice. Tab goes from the
/// list to the box, and Space ticks it. Another choice disables and unticks it, and the tick is not back with Assign
/// profile.
#[trial]
fn the_convert_box_waits_for_assign_profile_and_is_unticked_while_disabled() {
    let (mut fixture, _) = shown(missing().profiles(names(&["Display P3", "Wide Gamut"])).convertible(true));
    let state = |fixture: &Fixture| {
        let tree = fixture.tree();
        let node = fixture.by_label(CONVERT).expect("the convert box").node;
        (tree.is_disabled_key(node), tree.toggled_of(node))
    };
    assert_eq!(state(&fixture), (true, Some(Mixed::Same(false))), "under Leave as is");

    choose(&mut fixture, ASSIGN_PROFILE);
    assert_eq!(state(&fixture), (false, Some(Mixed::Same(false))), "Assign profile enables it");
    let (field, convert) = (list(&fixture), fixture.by_label(CONVERT).expect("the convert box"));
    assert!(convert.rect.top() >= field.rect.bottom(), "the box stands under the list");
    for _ in 0..8 {
        if fixture.tree().focused_key() == field.node {
            break;
        }
        fixture.key(Key::Tab, Modifiers::NONE).settle();
    }
    assert_eq!(fixture.tree().focused_key(), field.node, "Tab reaches the list");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(fixture.tree().focused_key(), convert.node, "and goes from the list to the box");
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(state(&fixture), (false, Some(Mixed::Same(true))), "Space ticks it");

    choose(&mut fixture, ASSIGN_WORKING);
    assert_eq!(state(&fixture), (true, Some(Mixed::Same(false))), "another choice disables and unticks it");
    choose(&mut fixture, ASSIGN_PROFILE);
    assert_eq!(state(&fixture), (false, Some(Mixed::Same(false))), "and the tick is not back with Assign profile");
}

/// The list waits for Assign profile unless the app asks for it under every choice. Then a name picked under Leave as
/// is is the one Assign profile answers.
#[trial]
fn the_profile_list_waits_for_assign_profile_unless_the_app_asks_for_it_under_every_choice() {
    let asking = || missing().profiles(names(&["Display P3", "Wide Gamut"]));
    let disabled = |fixture: &Fixture| fixture.tree().is_disabled_key(list(fixture).node);

    let (mut fixture, _) = shown(asking());
    assert!(disabled(&fixture), "as before, the list is disabled under Leave as is");
    choose(&mut fixture, ASSIGN_PROFILE);
    assert!(!disabled(&fixture), "and enabled under Assign profile");

    let (mut fixture, host) = shown(asking().list_always_enabled(true));
    assert!(!disabled(&fixture), "the list is enabled under Leave as is");
    let (rows, _) = open_list(&mut fixture);
    fixture.click(&rows[1]).settle();
    choose(&mut fixture, ASSIGN_PROFILE);
    let answer = ok(&mut fixture, &host);
    assert_eq!(answer.map(|answer| (answer.action, answer.profile)), Some((ProfileAction::AssignProfile, Some("Wide Gamut".to_owned()))));
}

/// The groups' names stand in the list in order, with a rule between two groups and none before the first group that
/// has names. A name picked after the rule is the one answered.
#[trial]
fn profile_groups_stand_apart_by_a_rule_and_answer_the_name_picked() {
    let all = names(&["sRGB IEC61966-2.1", "Display P3", "Flatbed Scanner", "Studio Monitor"]);
    let (mut plain, _) = shown(missing().profiles(all.clone()).action(ProfileAction::AssignProfile));
    let (_, plain_lead) = open_list(&mut plain);

    let groups = [vec![], all[..2].to_vec(), all[2..].to_vec()];
    let (mut fixture, host) = shown(missing().profile_groups(groups).action(ProfileAction::AssignProfile));
    let (rows, lead) = open_list(&mut fixture);
    let listed: Vec<String> = rows.iter().filter_map(|row| fixture.tree().name_of(row.node).map(str::to_owned)).collect();
    assert_eq!(listed, all, "every name is a row, in the groups' order");
    let steps: Vec<f32> = rows.windows(2).map(|pair| pair[1].rect.top() - pair[0].rect.top()).collect();
    assert!(steps[1] > steps[0] + 0.5 && steps[1] > steps[2] + 0.5, "a rule stands between the two groups: {steps:?}");
    assert!((lead - plain_lead).abs() < 0.5, "and none before the first, after a group without names: {lead} against {plain_lead}");

    fixture.click(&rows[2]).settle();
    let answer = ok(&mut fixture, &host);
    assert_eq!(answer.and_then(|answer| answer.profile), Some("Flatbed Scanner".to_owned()), "the first name after the rule");
}
