//! Cutting settings on Summa cutters: the bytes of the command interpreter's `MENU` and `SET`
//! commands, and the parser of the `MENU` reply.
//!
//! From Summa's [Cutters Programmer's Guide](https://support.summa.eu/helpdesk/attachments/43536422444),
//! section 3. Nothing here has been tried on a cutter.
//!
//! A caller writes [`ENTER`] and waits for `READY`, writes commands, and writes [`LEAVE`] before it
//! sends any data to cut: until then the cutter reads everything as interpreter commands.
//!
//! ```
//! use craft_plotter::summa_menu;
//!
//! let query = summa_menu::menu_item("VELOCITY")?; // `MENU VELOCITY.`
//! let change = summa_menu::set("VELOCITY", "600")?; // `SET VELOCITY=600.`
//! let menu = summa_menu::parse_menu(b">\r\n VELOCITY : enumtext{50,100,600} = 600\r\n>");
//! assert!(menu.item("VELOCITY").is_some_and(|item| item.value == "600"));
//! # Ok::<(), summa_menu::CommandError>(())
//! ```
//!
//! The guide documents no reply to `SET`, and says an unsupported velocity is ignored: read the
//! item back with [`menu_item`] to learn what the cutter holds.
//!
//! The guide's sample menu lists `CONFIGUSER : numeric{1..8}`. That `SET CONFIGUSER=n.` switches
//! between eight stored user configurations is inferred from that line; the guide does not say so.

/// Enters the command interpreter: `ESC ; @ :`, with no terminator. The cutter answers `READY`.
///
/// The guide's samples use this order. Its prose lists the three characters after `ESC` in
/// reverse.
pub const ENTER: &[u8] = b"\x1b;@:";

/// Asks for every setting.
pub const MENU: &[u8] = b"MENU.";

/// Leaves the command interpreter.
pub const LEAVE: &[u8] = b"END.";

/// Most bytes of a reply that [`parse_menu`] reads. This is the crate's own bound; the guide's
/// sample of the whole menu is well under it.
pub const MAX_MENU_REPLY_LEN: usize = 16 * 1024;

/// Why a command was not built.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CommandError {
    /// The item name is empty, or holds a period, a space, `=`, a control or a non-ASCII
    /// character.
    #[error("{0:?} is not a setting name")]
    Name(String),
    /// The value is empty, or holds a period, a control or a non-ASCII character.
    #[error("{0:?} is not a setting value")]
    Value(String),
}

/// Whether `text` stays inside one command: a period, CR or LF would end it, and `ESC` starts an
/// escape sequence.
fn is_one_field(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii() && !c.is_ascii_control() && c != '.')
}

fn check_name(name: &str) -> Result<(), CommandError> {
    // The guide also writes `SET name value`, so a space in a name would move the split.
    if !is_one_field(name) || name.contains([' ', '=']) {
        return Err(CommandError::Name(name.to_owned()));
    }
    Ok(())
}

/// `MENU <name>.`: asks for one setting.
pub fn menu_item(name: &str) -> Result<Vec<u8>, CommandError> {
    check_name(name)?;
    Ok(format!("MENU {name}.").into_bytes())
}

/// `SET <name>=<value>.`: changes one setting. The value is not checked against the item's
/// [`Kind`].
pub fn set(name: &str, value: &str) -> Result<Vec<u8>, CommandError> {
    check_name(name)?;
    if !is_one_field(value) {
        return Err(CommandError::Value(value.to_owned()));
    }
    Ok(format!("SET {name}={value}.").into_bytes())
}

/// What a setting accepts, as the cutter describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Kind {
    /// `numeric{min..max}`.
    Numeric { min: i64, max: i64 },
    /// `enumtext{A,B,…}`: the choices, in the cutter's order.
    Choice(Vec<String>),
    /// Any other type text, as received.
    Other(String),
}

/// One `name : type = value` line.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Item {
    pub name: String,
    pub kind: Kind,
    /// The current value, as received.
    pub value: String,
}

/// The settings a `MENU` reply reports.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Menu {
    /// The number of settings the `ITEMS-` line announces. The reply to [`menu_item`] has none.
    pub count: Option<usize>,
    pub items: Vec<Item>,
}

impl Menu {
    /// The setting called `name`.
    pub fn item(&self, name: &str) -> Option<&Item> {
        self.items.iter().find(|item| item.name == name)
    }

    /// Whether at least as many settings arrived as the reply announced. `false` without a count.
    pub fn is_complete(&self) -> bool {
        self.count.is_some_and(|count| self.items.len() >= count)
    }
}

/// Parses the reply to [`MENU`] or [`menu_item`], or as much of it as has arrived.
///
/// Only lines closed by CR or LF are read, so a value cut off in transit is not reported. `READY`,
/// prompts and lines that are not settings are skipped. Pass one reply at a time: [`Menu::item`]
/// gives the first line of a name.
pub fn parse_menu(reply: &[u8]) -> Menu {
    let reply = reply.get(..MAX_MENU_REPLY_LEN).unwrap_or(reply);
    let mut menu = Menu::default();
    for line in reply.split_inclusive(|b| matches!(b, b'\r' | b'\n')) {
        let Some(line) = line.strip_suffix(b"\r").or_else(|| line.strip_suffix(b"\n")) else { continue };
        let Ok(line) = std::str::from_utf8(line) else { continue };
        // The `>` prompt can stand in front of the line it prompted.
        let line = line.trim().trim_start_matches('>').trim_start();
        if let Some(count) = line.strip_suffix("ITEMS-") {
            menu.count = count.trim().parse().ok();
        } else if let Some(item) = parse_item(line) {
            menu.items.push(item);
        }
    }
    menu
}

fn parse_item(line: &str) -> Option<Item> {
    let (name, rest) = line.split_once(':')?;
    let (kind, value) = rest.rsplit_once('=')?;
    let (name, kind, value) = (name.trim(), kind.trim(), value.trim());
    if name.is_empty() || name.contains(char::is_whitespace) {
        return None;
    }
    Some(Item { name: name.to_owned(), kind: parse_kind(kind), value: value.to_owned() })
}

fn parse_kind(text: &str) -> Kind {
    let body = |tag: &str| text.strip_prefix(tag)?.strip_prefix('{')?.strip_suffix('}');
    if let Some((min, max)) = body("numeric").and_then(|range| range.split_once(".."))
        && let (Ok(min), Ok(max)) = (min.trim().parse(), max.trim().parse())
    {
        return Kind::Numeric { min, max };
    }
    match body("enumtext") {
        Some(choices) => Kind::Choice(choices.split(',').map(|choice| choice.trim().to_owned()).collect()),
        None => Kind::Other(text.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_single_commands_and_reads_the_guides_sample_reply() {
        assert_eq!(menu_item("RTS/DTR").unwrap(), b"MENU RTS/DTR.");
        assert_eq!(set("VELOCITY", "600").unwrap(), b"SET VELOCITY=600.");
        for bad in ["", "600.END", "600\r", "600\nEND", "\x1b;@:"] {
            assert!(set("VELOCITY", bad).is_err() && set(bad, "600").is_err() && menu_item(bad).is_err(), "{bad:?}");
        }
        assert!(menu_item("VELOCITY 600").is_err());

        // Lines of the sample replies on pages 23 and 24 of the guide.
        let reply = b"READY.\r\n\r\n>54 ITEMS-\r\n KNIFE_PRESSURE : numeric{0..600} = 50\r\n\
            RTS/DTR : enumtext{TOGGLE,HIGH} = TOGGLE\r\n\
            DOWN_ACCELERATION_ : enumtext{1,2,3,5,10,20,25,30,35,40,AUTO} = AUTO\r\n     >";
        let menu = parse_menu(reply);
        assert_eq!((menu.count, menu.items.len(), menu.is_complete()), (Some(54), 3, false));
        assert!(matches!(menu.item("KNIFE_PRESSURE"), Some(Item { kind: Kind::Numeric { min: 0, max: 600 }, value, .. }) if value == "50"));
        assert!(matches!(menu.item("RTS/DTR"), Some(Item { kind: Kind::Choice(c), .. }) if c == &["TOGGLE", "HIGH"]));
        assert!(menu.item("DOWN_ACCELERATION_").is_some());

        // The guide's reply for one item, then a line of this test's own that is still on its way.
        let one = parse_menu(
            b"READY\r\n\r\n>\r\n    VELOCITY : enumtext{50,100,200,300,400,500,600,700,800,900,1000} = 600\r\n  OVERCUT : numeric{0..10} = 1",
        );
        assert_eq!(one.items.len(), 1);
        assert!(one.item("VELOCITY").is_some_and(|item| item.value == "600"));
    }
}
