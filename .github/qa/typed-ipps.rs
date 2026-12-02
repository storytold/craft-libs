use craft_print::ipp::{IppBackend, NetworkLimits};
use craft_print::{Document, DocumentFormat, ErrorKind, Job, Registry, SubmitRequest, UserConfirmed};
use std::time::Duration;

const PDF: &[u8] = b"%PDF-1.7\n%%EOF\n";

fn main() {
    let endpoints: Vec<String> = std::env::args().skip(1).collect();
    let [plain, secure, offline, wrong_identity, auth_required, redirect] = endpoints.as_slice() else {
        panic!("expected six isolated fixture endpoint URIs");
    };

    let registry = Registry::new();
    let ipp = IppBackend::new().with_limits(NetworkLimits { timeout: Duration::from_secs(3), ..Default::default() });
    let register = |uri: &str, name: &str| format!("ipp:{}", ipp.add_named(uri, name).unwrap());
    let plain_id = register(plain, "Plain fixture");
    let secure_id = register(secure, "Secure fixture");
    let offline_id = register(offline, "Offline fixture");
    let wrong_id = register(wrong_identity, "Wrong certificate identity");
    let auth_id = register(auth_required, "Authentication required");
    let redirect_id = register(redirect, "Redirect refusal");
    assert!(ipp.add("ipps://user:password@127.0.0.1/ipp/print").is_err());
    registry.register(Box::new(ipp)).unwrap();

    let choices = registry.list_printers().unwrap();
    assert!(choices.errors.is_empty());
    assert_eq!(choices.items.len(), 6);
    assert!(choices.items.iter().all(|printer| !printer.default));
    assert!(choices.items.iter().any(|printer| printer.id == offline_id && printer.name == "Offline fixture"));

    let job = |destination: Option<&str>| Job { printer: destination.map(str::to_owned), title: "Loopback proof".into(), ..Job::default() };
    let confirmed = UserConfirmed::interactive();
    let denied = registry.submit_job(SubmitRequest::new(Document::pdf(PDF), job(Some(&secure_id)))).unwrap_err();
    assert_eq!(denied.kind(), ErrorKind::ConsentRequired);
    assert!(registry.submit_job(SubmitRequest::new(Document::pdf(PDF), job(None)).with_consent(confirmed)).is_err());

    assert!(registry.printer_details(&offline_id).is_err());
    assert!(registry.printer_details(&wrong_id).is_err());
    let auth = registry.printer_details(&auth_id).unwrap_err();
    assert_eq!(auth.kind(), ErrorKind::Rejected);
    assert!(auth.to_string().contains("authentication"));
    assert!(registry.printer_details(&redirect_id).is_err());

    for id in [&plain_id, &secure_id] {
        let details = registry.printer_details(id).unwrap();
        assert_eq!(details.id, *id);
        assert!(details.formats.contains(&DocumentFormat::Pdf));
        let result =
            registry.submit_job_with_details(SubmitRequest::new(Document::pdf(PDF), job(Some(id))).with_consent(confirmed), Some(details)).unwrap();
        assert!(result.job.is_some());
        assert_eq!(result.backend, "ipp");
    }
    assert!(registry.list_printers().unwrap().items.iter().any(|printer| printer.id == offline_id));
    println!("Typed IPP and IPPS destinations accepted one consented PDF each");
    println!("Consent, offline listing, no default, certificate identity, auth refusal and redirect refusal verified");
}
