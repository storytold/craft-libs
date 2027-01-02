//! Compare the private portion of a driver's DEVMODE before and after the Windows
//! PrintTicket provider handles it. The comparison never submits a job or prints the bytes.

#[cfg(windows)]
mod private_settings;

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
    println!("comparison={}", private_settings::compare(input.as_bytes(), &output)?);
    Ok(())
}

#[cfg(not(windows))]
pub(super) fn run(_: &str, _: bool) -> Result<(), &'static str> {
    Err("probe-settings requires a Windows printer driver")
}
