//! Read-only model and readiness checks for the built-in Silhouette BLE profiles.
use super::AsyncTransport;
use crate::{Capabilities, DeviceRegistry, DeviceStatus, ESC_STATUS, MachineError, MakeConnection, Support, parse_status};
use craft_plotter::gpgl::silhouette::{VERSION_QUERY, parse_version};
use std::collections::BTreeSet;

fn profiles(registry: &DeviceRegistry) -> impl Iterator<Item = &Capabilities> {
    registry.machines().iter().filter(|m| {
        m.support == Support::Supported
            && m.protocol.is_silhouette()
            && m.bluetooth == Some(true)
            && m.make_connections.contains(&MakeConnection::BluetoothLe)
            && m.firmware.is_some()
    })
}

fn names(profile: &Capabilities) -> impl Iterator<Item = String> {
    let name = profile.name.strip_prefix("Silhouette ").unwrap_or(&profile.name);
    let title = name
        .split_ascii_whitespace()
        .map(|word| {
            let mut title = word.to_ascii_lowercase();
            if let Some(first) = title.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            title
        })
        .collect::<Vec<_>>()
        .join(" ");
    [Some(name.into()), Some(name.to_ascii_uppercase()), Some(title), profile.firmware.clone()].into_iter().flatten()
}

pub(super) fn by_advertised_name<'a>(registry: &'a DeviceRegistry, name: &str) -> Option<&'a Capabilities> {
    // Advertisements can append a unit identifier. Strip it only for discovery,
    // never when validating the model returned by the firmware query.
    let model = match name.rsplit_once('-') {
        Some((model, id)) if !id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit()) => model,
        _ => name,
    };
    exact_model(registry, model)
}

fn exact_model<'a>(registry: &'a DeviceRegistry, name: &str) -> Option<&'a Capabilities> {
    let mut candidates = profiles(registry).filter(|m| names(m).any(|alias| alias.eq_ignore_ascii_case(name)));
    let matched = candidates.next()?;
    candidates.next().is_none().then_some(matched)
}

pub(super) fn chooser_names(registry: &DeviceRegistry) -> BTreeSet<String> {
    profiles(registry).flat_map(names).filter(|name| by_advertised_name(registry, name).is_some()).collect()
}

/// Confirmed identity and readiness, not authorization to send a job.
#[derive(Debug, PartialEq, Eq)]
pub struct SilhouetteBleProbe {
    pub model_id: String,
    pub firmware: String,
    pub status: DeviceStatus,
}

fn firmware_model<'a>(registry: &'a DeviceRegistry, firmware: &str) -> Option<&'a Capabilities> {
    // Require a complete model and dotted version, not a substring or a clipped name.
    let (name, version) = firmware.rsplit_once(char::is_whitespace)?;
    let version = version.strip_prefix(['V', 'v'])?;
    let decimal = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let (major, rest) = version.split_once('.')?;
    if !decimal(major) || !rest.split('.').all(decimal) {
        return None;
    }
    let model = exact_model(registry, name.trim_end())?;
    let shared_match = registry.by_firmware(model.firmware.as_deref()?)?;
    (shared_match.id == model.id).then_some(model)
}

pub(super) async fn probe(transport: &mut impl AsyncTransport, model: &Capabilities) -> Result<SilhouetteBleProbe, MachineError> {
    transport.write(VERSION_QUERY).await?;
    let reply = transport.read().await?;
    if reply.len() > 64 {
        return Err(MachineError::Protocol("firmware reply is too long".into()));
    }
    let firmware = parse_version(&reply);
    let Some(actual) = firmware_model(DeviceRegistry::builtin(), &firmware) else {
        return Err(MachineError::Protocol(format!(
            "unrecognized firmware reply ({} bytes). Check that you chose the cutter and close other cutter sessions.",
            reply.len()
        )));
    };
    if actual.id != model.id {
        return Err(MachineError::Protocol(format!("the cutter identifies as {}. You selected {}.", actual.name, model.name)));
    }
    transport.write(ESC_STATUS.as_bytes()).await?;
    let reply = transport.read().await?;
    let mut payload = reply.iter().copied().filter(|b| *b != crate::ETX && !b.is_ascii_whitespace());
    if reply.len() > 64 || !matches!(payload.next(), Some(b'0'..=b'2')) || payload.next().is_some() {
        return Err(MachineError::Protocol("invalid cutter readiness reply".into()));
    }
    let status = parse_status(&reply);
    if matches!(status, DeviceStatus::Unknown(_)) {
        return Err(MachineError::Protocol("unknown cutter readiness reply".into()));
    }
    Ok(SilhouetteBleProbe { model_id: model.id.clone(), firmware, status })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MockTransport;
    use std::{
        future::Future,
        task::{Context, Poll, Waker},
    };

    fn run(name: &str, replies: &[&[u8]]) -> (Result<SilhouetteBleProbe, MachineError>, Vec<u8>) {
        let model = by_advertised_name(DeviceRegistry::builtin(), name).unwrap();
        let mut transport = MockTransport::with_replies(replies);
        let result = {
            let mut future = std::pin::pin!(probe(&mut transport, model));
            future.as_mut().poll(&mut Context::from_waker(Waker::noop()))
        };
        let Poll::Ready(result) = result else {
            panic!("mock transport returned Pending");
        };
        (result, transport.written)
    }

    #[test]
    fn chooser_names_are_eligible_and_unique() {
        let registry = DeviceRegistry::builtin();
        let chosen_names = chooser_names(registry);
        for (name, id) in [
            ("Portrait 3", "portrait-3"),
            ("PORTRAIT4", "portrait-4"),
            ("CAMEO3", "cameo-3"),
            ("Cameo 4", "cameo-4"),
            ("CAMEO 4 PLUS", "cameo-4-plus"),
            ("CAMEO 4 PRO", "cameo-4-pro"),
            ("CAMEO 5", "cameo-5"),
            ("Cameo 5 Plus", "cameo-5-plus"),
            ("CAMEO 5 ALPHA", "cameo-5-alpha"),
            ("Cameo 5 Alpha Plus", "cameo-5-alpha-plus"),
        ] {
            assert!(chosen_names.contains(name), "{name}");
            assert_eq!(by_advertised_name(registry, name).unwrap().id, id);
        }
        for excluded in ["CAMEO 4 extra", "CAMEO 4-", "CAMEO 4-123-456", "CAMEO 4-unknown", "CAMEO PRO MARK2", "CAMEO 6", "PORTRAIT2", "CURIO", ""] {
            assert!(by_advertised_name(registry, excluded).is_none(), "{excluded}");
        }
        let ambiguous = registry
            .with_overrides(
                r#"
[[machine]]
id = "test-duplicate-name"
name = "Silhouette CAMEO 4"
protocol = "silhouette-cameo4"
firmware = "CAMEO 4"
bluetooth = true
make_connections = ["bluetooth-le"]
"#,
            )
            .unwrap();
        assert!(by_advertised_name(&ambiguous, "CAMEO 4").is_none());
        assert!(!chooser_names(&ambiguous).contains("CAMEO 4"));
    }

    #[test]
    fn only_recognized_mismatches_suggest_a_different_model() {
        let (other, writes) = run("CAMEO 4", &[b"CAMEO 4 PLUS V1.20\x03"]);
        let name = DeviceRegistry::builtin().by_id("cameo-4-plus").unwrap().name.as_str();
        assert!(other.unwrap_err().to_string().contains(name));
        assert_eq!(writes, VERSION_QUERY);
        let (invalid, writes) = run("CAMEO 4", &[b"CAMEO 4 PLUS V1.\x03"]);
        assert!(!invalid.unwrap_err().to_string().contains(name));
        assert_eq!(writes, VERSION_QUERY);
    }

    #[test]
    fn probe_confirms_firmware_before_readiness_and_never_sends_motion() {
        let queries = [VERSION_QUERY, ESC_STATUS.as_bytes()].concat();
        for (advert, firmware, expected) in [
            ("CAMEO 4-1A2B3C4", b"CAMEO 4 V1.20\x03".as_slice(), "cameo-4"),
            ("Cameo 4", b"CAMEO 4 V1.20\x03".as_slice(), "cameo-4"),
            ("CAMEO 4 PLUS", b"CAMEO 4 PLUS V1.20\x03".as_slice(), "cameo-4-plus"),
            ("PORTRAIT3", b"PORTRAIT3 V1.20\x03".as_slice(), "portrait-3"),
            ("CAMEO 5 ALPHA PLUS", b"CAMEO 5 ALPHA PLUS V1.20\x03".as_slice(), "cameo-5-alpha-plus"),
        ] {
            let (report, written) = run(advert, &[firmware, b" 0\x03"]);
            let report = report.unwrap();
            assert_eq!(report.model_id, expected);
            assert_eq!(report.status, DeviceStatus::Ready);
            assert_eq!(written, queries);
        }
        for firmware in [b"CAMEO 4 PLUS V1.20".as_slice(), b"CAMEO 4-1A2B3C4 V1.20", b"CAMEO 4 V1.", b"CAMEO 4", b"UNLISTED CAMEO 4 V1.20"] {
            let (report, written) = run("CAMEO 4", &[firmware, b"0\x03"]);
            assert!(report.is_err());
            assert_eq!(written, VERSION_QUERY);
        }
        for status in [b"".as_slice(), b"\x03", b"9\x03", b"00\x03", b"0junk\x03"] {
            let (report, written) = run("CAMEO 4", &[b"CAMEO 4 V1.20", status]);
            assert!(report.is_err());
            assert_eq!(written, queries);
        }
    }
}
