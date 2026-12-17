//! Compare the private portion of a driver's DEVMODE before and after the Windows
//! PrintTicket provider handles it. The comparison never submits a job or prints the bytes.

#[cfg(windows)]
pub(super) fn run(queue: &str, queue_default: bool) -> Result<(), &'static str> {
    use craft_print::{Job, rgb};
    use winprint::{printer::PrinterDevice, ticket::PrintTicket};

    let device = PrinterDevice::all()
        .map_err(|_| "could not enumerate printers")?
        .into_iter()
        .find(|dev| dev.name() == queue)
        .ok_or("choose an installed queue by its exact name")?;
    let input = if queue_default {
        rgb::default_settings(queue).map_err(|_| "could not read this queue's default settings")?
    } else {
        let mut job = Job { printer: Some(queue.into()), ..Job::default() };
        if !craft_print::driver_settings_dialog(&mut job, None).map_err(|_| "could not open or read this queue's Properties")? {
            println!("comparison=cancelled-or-unchanged");
            return Ok(());
        }
        let settings = job.driver_settings.filter(|settings| settings.printer() == queue).ok_or("no accepted settings for this queue")?;
        settings.dev_mode().clone()
    };
    let ticket =
        PrintTicket::from_dev_mode(&device, input.as_bytes()).map_err(|_| "the driver could not convert the selected settings to a PrintTicket")?;
    let output = ticket.to_dev_mode(&device).map_err(|_| "the driver could not convert its PrintTicket back to settings")?;
    println!("comparison={}", compare(input.as_bytes(), &output)?);
    Ok(())
}

#[cfg(not(windows))]
pub(super) fn run(_: &str, _: bool) -> Result<(), &'static str> {
    Err("probe-settings requires a Windows printer driver")
}

#[cfg(any(test, windows))]
fn compare(input: &[u8], output: &[u8]) -> Result<&'static str, &'static str> {
    let before = private_part(input).ok_or("invalid input DEVMODE")?;
    let after = private_part(output).ok_or("invalid returned DEVMODE")?;
    Ok(match (before, after) {
        ([], _) => "no-input-private-settings",
        (_, []) => "removed",
        _ if before == after => "unchanged",
        _ => "changed",
    })
}

#[cfg(any(test, windows))]
fn private_part(bytes: &[u8]) -> Option<&[u8]> {
    // DEVMODEW.dmSize and dmDriverExtra follow the device name and version fields.
    let [a, b, c, d] = *bytes.get(68..72)? else { return None };
    let public = usize::from(u16::from_le_bytes([a, b]));
    let extra = usize::from(u16::from_le_bytes([c, d]));
    // rgb::DevMode accepts public layouts of at least 76 bytes.
    if public < 76 {
        return None;
    }
    bytes.get(public..public.checked_add(extra)?)
}

#[cfg(test)]
mod tests {
    use super::compare;

    fn mode(public: u16, extra: &[u8]) -> Vec<u8> {
        let mut buf = vec![0; usize::from(public)];
        buf[68..70].copy_from_slice(&public.to_le_bytes());
        buf[70..72].copy_from_slice(&u16::try_from(extra.len()).unwrap().to_le_bytes());
        buf.extend_from_slice(extra);
        buf
    }

    #[test]
    fn compares_only_the_declared_private_bytes() {
        let before = mode(220, &[7, 8]);
        let mut after = mode(156, &[7, 8]);
        after[0] = 9;
        after.extend_from_slice(&[0xAA; 16]);
        assert_eq!(compare(&before, &after), Ok("unchanged"));
        assert_eq!(compare(&before, &mode(76, &[7, 8])), Ok("unchanged"));
        assert_eq!(compare(&before, &mode(220, &[8, 7])), Ok("changed"));
        assert_eq!(compare(&before, &mode(220, &[])), Ok("removed"));
        assert_eq!(compare(&mode(220, &[]), &before), Ok("no-input-private-settings"));
    }

    #[test]
    fn refuses_incomplete_headers_and_declared_lengths() {
        let valid = mode(220, &[42]);
        for bad in [&valid[..71], &valid[..219], &valid[..220], &mode(72, &[])[..]] {
            assert!(compare(bad, &valid).is_err());
            assert!(compare(&valid, bad).is_err());
        }
    }
}
