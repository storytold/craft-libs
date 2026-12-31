//! Standalone browser diagnostics. There is no document or job sender here.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), &'static str> {
    Err("Open cutter-check.html through Trunk on localhost.")
}

#[cfg(target_arch = "wasm32")]
fn main() -> Result<(), wasm_bindgen::JsValue> {
    browser::start()
}

#[cfg(target_arch = "wasm32")]
mod browser {
    use craft_machine::{
        MachineError,
        transport::{
            AsyncTransport, WebUsbTransport, classic_models, probe_silhouette_ble, probe_silhouette_ble_by_service, probe_silhouette_classic,
        },
    };
    use wasm_bindgen::{JsCast, JsValue, closure::Closure};
    use web_sys::{HtmlButtonElement, HtmlSelectElement};

    #[derive(Clone, Copy)]
    enum Check {
        Usb,
        Ble,
        BleByService,
        Classic,
    }

    async fn check(mode: Check, model: String, result: &web_sys::Element) -> Result<String, MachineError> {
        let info = match mode {
            Check::Usb => {
                if let Some(mut device) = WebUsbTransport::request(&model).await? {
                    device.disconnect().await?;
                    return Ok(format!("USB interface claimed and released for {model}."));
                }
                None
            }
            Check::BleByService => probe_silhouette_ble_by_service().await?,
            Check::Ble => probe_silhouette_ble().await?,
            Check::Classic => probe_silhouette_classic(&model, |stage| result.set_text_content(Some(stage))).await?,
        };
        if let Some(info) = info {
            return Ok(format!("{} · {} · {:?}", info.model_id, info.firmware, info.status));
        }
        Ok("No cutter selected or access denied. Check browser permissions and try again.".into())
    }

    pub fn start() -> Result<(), JsValue> {
        let document = web_sys::window().and_then(|w| w.document()).ok_or("Missing document")?;
        let element = |id: &str| document.get_element_by_id(id).ok_or("Missing control");
        let models = element("model")?.dyn_into::<HtmlSelectElement>()?;
        let paired = element("classic-model")?.dyn_into::<HtmlSelectElement>()?;
        for (list, model) in WebUsbTransport::models().map(|m| (&models, m)).chain(classic_models().map(|m| (&paired, m))) {
            let option = document.create_element("option")?;
            option.set_attribute("value", &model.id)?;
            option.set_text_content(Some(&model.name));
            list.append_child(&option)?;
        }
        let filter = element("filter")?.dyn_into::<HtmlSelectElement>()?;
        filter.set_disabled(false);
        let result = element("result")?;
        let usb = element("usb")?.dyn_into::<HtmlButtonElement>()?;
        let ble = element("ble")?.dyn_into::<HtmlButtonElement>()?;
        let classic = element("classic")?.dyn_into::<HtmlButtonElement>()?;
        for (button, mode) in [(&usb, Check::Usb), (&ble, Check::Ble), (&classic, Check::Classic)] {
            let initiating = button.clone();
            let filter = filter.clone();
            let controls = (usb.clone(), ble.clone(), models.clone(), result.clone(), classic.clone(), paired.clone());
            let handler = Closure::<dyn Fn()>::new(move || {
                let (usb, ble, models, result, classic, paired) = controls.clone();
                let focus = initiating.clone();
                let filter = filter.clone();
                let mode = if matches!(mode, Check::Ble) && filter.value() == "service" { Check::BleByService } else { mode };
                filter.set_disabled(true);
                classic.set_disabled(true);
                paired.set_disabled(true);
                usb.set_disabled(true);
                ble.set_disabled(true);
                models.set_disabled(true);
                result.set_text_content(Some(if matches!(mode, Check::Classic) {
                    "Choose your paired cutter in the serial port list…"
                } else {
                    "Waiting for the cutter chooser or device…"
                }));
                wasm_bindgen_futures::spawn_local(async move {
                    let message = check(mode, if matches!(mode, Check::Classic) { paired.value() } else { models.value() }, &result)
                        .await
                        .unwrap_or_else(|e| e.to_string());
                    result.set_text_content(Some(&message));
                    usb.set_disabled(models.length() == 0);
                    ble.set_disabled(false);
                    models.set_disabled(false);
                    classic.set_disabled(paired.length() == 0);
                    paired.set_disabled(false);
                    filter.set_disabled(false);
                    let _ = focus.focus();
                });
            });
            button.add_event_listener_with_callback("click", handler.as_ref().unchecked_ref())?;
            handler.forget(); // Listeners for the lifetime of the page.
        }
        usb.set_disabled(models.length() == 0);
        ble.set_disabled(false);
        models.set_disabled(false);
        classic.set_disabled(paired.length() == 0);
        paired.set_disabled(false);
        result.set_text_content(Some("Choose a connection to start."));
        Ok(())
    }
}
