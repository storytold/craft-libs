//! `#[derive(CommandSet)]`'s per-variant `id`: a command that answers to an id its variant name does not make, as an
//! engine's `pianoRoll.addNote` (production LoopCraft #109), is that id everywhere the set's commands are named.

use craft_ui::contract::CommandSet;
use craft_ui::runtime::commands::CommandRef;
use craft_ui::testing::trial;

#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "idTrial", story)]
enum Grid {
    #[command(id = "idTrial.addNote", label = "Add note at cursor", default = "Insert")]
    AddNote,
    #[command(label = "Select note at cursor")]
    SelectNote,
}

/// The given id is the command's in its definition, its reference and the lookup from a reference; a variant without
/// one keeps the id its name makes.
#[trial]
fn a_variants_own_id_names_its_command_everywhere() {
    assert_eq!(Grid::AddNote.id(), "idTrial.addNote");
    assert_eq!(CommandRef::from(Grid::AddNote).id, "idTrial.addNote");
    assert_eq!(Grid::from_ref(&CommandRef::new("idTrial.addNote")), Some(Grid::AddNote));
    assert_eq!(Grid::from_ref(&CommandRef::new("idTrial.add_note")), None, "the name's id is not the command's");
    let defs = Grid::defs().expect("the set's definitions");
    let ids: Vec<&str> = defs.iter().map(|def| def.command.id.as_str()).collect();
    assert!(ids.contains(&"idTrial.addNote"), "{ids:?}");
    assert!(ids.contains(&Grid::SelectNote.id()) && Grid::SelectNote.id() != "idTrial.addNote", "{ids:?}");
}
