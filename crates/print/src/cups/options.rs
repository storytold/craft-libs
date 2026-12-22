//! Driver option discovery, adapted from lordwotton29’s PdfCraft #4703.
use crate::{
    Error, HANDLED_OPTIONS, MAX_CHOICES, MAX_OPTIONS, PrinterOption, apply_queue_defaults, is_ppd_keyword, name_label, parse_lpoptions, parse_ppd,
    ppd_label,
};

pub(crate) fn driver_options(ppd: Option<&str>, listing: &str) -> Vec<PrinterOption> {
    let mut options = ppd.map(parse_ppd).unwrap_or_default();
    if options.is_empty() {
        return listing.lines().filter_map(listed_option).take(MAX_OPTIONS).collect();
    }
    apply_queue_defaults(&mut options, &parse_lpoptions(listing));
    options
}

/// [`driver_options`] with the outcome of the listing. A PPD alone answers; without one the listing has to.
pub(crate) fn read_options(ppd: Option<&str>, listing: Result<String, Error>) -> Result<Vec<PrinterOption>, Error> {
    match (ppd, listing) {
        (_, Ok(listing)) => Ok(driver_options(ppd, &listing)),
        (Some(ppd), Err(_)) => Ok(driver_options(Some(ppd), "")),
        (None, Err(error)) => Err(error),
    }
}

fn listed_option(line: &str) -> Option<PrinterOption> {
    // CUPS prints the translated label before the colon. The label itself may contain colons.
    let (head, choices) = line.rsplit_once(':')?;
    let (key, label) = name_label(head);
    if !is_ppd_keyword(key) || HANDLED_OPTIONS.iter().any(|known| key.eq_ignore_ascii_case(known)) {
        return None;
    }
    let mut option = PrinterOption { key: key.into(), label: ppd_label(label), group: String::new(), choices: Vec::new(), default: String::new() };
    let mut marked = false;
    for token in choices.split_whitespace() {
        let star = token.starts_with('*');
        marked |= star;
        let (choice, label) = name_label(token.strip_prefix('*').unwrap_or(token));
        let prefix = choice.split('.').next().unwrap_or(choice);
        if !is_ppd_keyword(choice) || prefix.eq_ignore_ascii_case("Custom") {
            continue;
        }
        let existing = option.choices.iter().find(|(k, _)| k.eq_ignore_ascii_case(choice));
        if let Some((key, _)) = existing {
            if star {
                option.default.clone_from(key);
            }
        } else if option.choices.len() < MAX_CHOICES {
            option.choices.push((choice.into(), ppd_label(label)));
            if star {
                option.default = choice.into();
            }
        }
    }
    let (first, _) = option.choices.first()?;
    // A starred custom-value template cannot be entered here. Leave the driver's choice intact.
    if !marked {
        option.default.clone_from(first);
    }
    Some(option)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    #[trial]
    fn a_failed_listing_is_an_error_only_without_a_ppd() {
        let error = || Error::Spool("lpoptions failed".into());
        let failed = || Err(error());
        assert_eq!(read_options(None, failed()), Err(error()), "nothing was read");
        assert_eq!(read_options(None, Ok(String::new())), Ok(Vec::new()), "a queue without options");
        let ppd = "*OpenUI *InputSlot/Tray: PickOne\n*DefaultInputSlot: Upper\n*InputSlot Upper/Upper: \"\"\n*CloseUI: *InputSlot\n";
        assert_eq!(read_options(Some(ppd), failed()).map(|options| options.len()), Ok(1), "the PPD has them");
    }

    #[trial]
    fn client_listing_keeps_instance_media_and_tray_without_a_readable_ppd() {
        let list = "MediaType/Supporto: Tipo: Plain *Glossy\nInputSlot/Tray: Auto *Tray2\nPageSize/Paper: *A4 Letter\nDelivery/Delivery: Off *Custom.STRING\n";
        let options = driver_options(None, list);
        assert_eq!(
            options.iter().map(|o| (o.key.as_str(), o.default.as_str())).collect::<Vec<_>>(),
            [("MediaType", "Glossy"), ("InputSlot", "Tray2"), ("Delivery", "")]
        );
        assert_eq!(options[0].label, "Supporto: Tipo");
        assert_eq!(options[2].choices.len(), 1);
    }
}
