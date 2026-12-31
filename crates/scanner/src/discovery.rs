//! Browse the standard DNS-SD scanner and printer services (RFC 6762 and RFC 6763).
//! Only a user selecting a device can start a connection to its scan service.

mod dns;
mod route;
#[cfg(test)]
mod tests;
mod transport;

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::time::{Duration, Instant};
use url::Url;

use dns::{A, AAAA, Data, PTR, Record, SRV, TXT};

/// The most live addresses kept for one host on one link, in each address family.
const MOST_PER_FAMILY: usize = 16;
/// The most addresses kept for one host on one link, those being withdrawn included: both families' quotas, which
/// never needs more room than withdrawn addresses can give back.
const MOST_ADDRESSES: usize = 2 * MOST_PER_FAMILY;
/// The most services, and the most hosts, remembered from one link and from all links. The count for one link keeps
/// a sender on one network from using up the room that scanners on another need; the count for all bounds memory.
const MOST_SERVICES: (usize, usize) = (256, 1024);
const MOST_HOSTS: (usize, usize) = (512, 2048);
const SERVICES: [&str; 4] = ["_uscan._tcp.local", "_uscans._tcp.local", "_ipp._tcp.local", "_ipps._tcp.local"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Device {
    pub id: String,
    pub name: String,
    pub model: String,
    pub printer: bool,
    /// Pass each address intact to `crate::Scanner::new` or `crate::Scanner::with_options`. A discovered
    /// route carries a local-only fragment restricting its permitted destinations.
    pub addresses: Vec<String>,
    /// The same addresses grouped by service, including the same destination restrictions.
    pub services: Vec<Vec<String>>,
    pub windows_id: Option<String>,
    #[cfg(target_os = "linux")]
    pub sane_id: Option<String>,
}

impl Device {
    /// A device with this id and name and nothing else known; set the other fields as they are learned.
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self { id: id.into(), name: name.into(), ..Self::default() }
    }

    pub fn can_scan(&self) -> bool {
        self.installed_id().is_some() || !self.addresses.is_empty()
    }

    pub fn installed_id(&self) -> Option<&str> {
        #[cfg(target_os = "linux")]
        if let Some(id) = self.sane_id.as_deref() {
            return Some(id);
        }
        self.windows_id.as_deref()
    }
}

#[derive(Default)]
struct Service {
    instance: String,
    kind: String,
    withdrawing: [bool; 3],
    received_txt: bool,
    /// A question for its TXT record went out in an exchange that ran its full window.
    txt_queried: bool,
    ptr_until: Option<Instant>,
    srv_until: Option<Instant>,
    txt_until: Option<Instant>,
    expired_host: Option<String>,
    target: Option<(String, u16)>,
    txt: Option<BTreeMap<String, String>>,
}

/// The labels of a name as the DNS reader writes it: a backslash goes before a dot or a backslash inside a label.
fn labels(host: &str) -> Vec<String> {
    let mut labels = Vec::new();
    let mut label = String::new();
    let mut chars = host.chars();
    while let Some(c) = chars.next() {
        match c {
            '.' => labels.push(std::mem::take(&mut label)),
            '\\' => label.extend(chars.next()),
            c => label.push(c),
        }
    }
    labels.push(label);
    labels
}

// A DNS target supplies numeric routes whatever its labels hold, short of control characters: DNS allows names, such
// as `scan_room.local` or a UTF-8 one, that cannot be used verbatim as a URL host. The limits are DNS's own, counted on
// the labels and not on the text that escapes them: 63 bytes a label, and 255 for the labels with their length bytes.
fn dns_target(host: &str) -> bool {
    let labels = labels(host);
    labels.len() > 1
        && labels.last().is_some_and(|last| last == "local")
        && labels.iter().map(|label| label.len() + 1).sum::<usize>() <= 255
        && labels.iter().all(|label| (1..=63).contains(&label.len()) && !label.chars().any(char::is_control))
}

// Only a name of ASCII letters, digits and inner hyphens goes into a URL as its host. A URL parser decodes and maps the
// host it is given, so any other name could come out as another host: never let a target's text change the authority.
fn url_host(host: &str) -> bool {
    host.split('.').all(|label| !label.starts_with('-') && !label.ends_with('-') && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

impl Service {
    // A temporary unavailable target and an expired SRV both leave the previous
    // host's withdrawal history in effect until a valid target returns.
    fn clear_target(&mut self) {
        if let Some((host, _)) = self.target.take() {
            self.expired_host = Some(host);
        }
    }

    fn uuid(&self) -> Option<String> {
        let id = self.txt.as_ref()?.get("uuid")?.trim().to_ascii_lowercase();
        let id = id.strip_prefix("urn:uuid:").unwrap_or(&id);
        (!id.is_empty()).then(|| id.to_owned())
    }
}

struct Address {
    received: Instant,
    expires: Instant,
    withdrawing: bool,
}

/// An IPv4 subnet of one interface, numbered as the browse numbers the link its replies arrive on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Subnet {
    link: u32,
    address: std::net::Ipv4Addr,
    prefix: u8,
}

impl Subnet {
    fn contains(&self, ip: std::net::Ipv4Addr) -> bool {
        let mask = u32::MAX.checked_shl(32 - u32::from(self.prefix.min(32))).unwrap_or(0);
        u32::from(self.address) & mask == u32::from(ip) & mask
    }

    /// Reads `<link> <address>/<prefix>`.
    #[cfg(test)]
    fn parse(text: &str) -> Option<Self> {
        let (link, net) = text.split_once(' ')?;
        let (address, prefix) = net.split_once('/')?;
        let prefix = prefix.parse().ok().filter(|p| *p <= 32)?;
        Some(Self { link: link.parse().ok()?, address: address.parse().ok()?, prefix })
    }
}

#[derive(Default)]
struct Catalog {
    services: BTreeMap<(u32, String), Service>,
    hosts: BTreeMap<(u32, String), BTreeMap<IpAddr, Address>>,
    settled: bool,
    /// The IPv4 subnets of each link, when the transport could read them.
    routes: Vec<Subnet>,
}

/// Discovered services may advertise private or link-local IPv4 or unique-local IPv6.
/// Link-local IPv6 needs a zone, which a URL here does not carry.
fn usable(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private() || v.is_link_local(),
        IpAddr::V6(v) => v.is_unique_local(),
    }
}

/// Preserve the receiving interface on every route, including numeric alternatives.
/// Hostnames with address records also restrict DNS to the advertised peer.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Destination {
    Address(u32, IpAddr),
    Link(u32),
}

impl Destination {
    pub(crate) fn read(url: &Url) -> Option<Self> {
        let value = url.fragment()?.strip_prefix("mdns-link=")?;
        let (link, exact) = value.split_once("&mdns-ip=").map_or((value, None), |(link, ip)| (link, Some(ip)));
        let link = link.parse().ok().filter(|&link| link != 0)?;
        let ip = match url.host()? {
            url::Host::Ipv4(ip) if exact.is_none() => IpAddr::V4(ip),
            url::Host::Ipv6(ip) if exact.is_none() => IpAddr::V6(ip),
            url::Host::Domain(name) if name.ends_with(".local") => {
                let Some(ip) = exact else { return Some(Self::Link(link)) };
                ip.parse().ok()?
            }
            _ => return None,
        };
        usable(&ip).then_some(Self::Address(link, ip))
    }

    pub(crate) fn filter(self) -> impl Fn(IpAddr) -> bool {
        let routes = if matches!(self, Self::Link(_)) { transport::subnets_by_link() } else { Vec::new() };
        move |ip| match self {
            Self::Address(_, checked) => ip == checked,
            Self::Link(link) => on_link(&routes, link, ip),
        }
    }

    pub(crate) fn verified(self, address: std::net::SocketAddr, deadline: Instant) -> bool {
        let Some(lookup) = route::LOOKUP else { return false };
        if Instant::now() >= deadline {
            return false;
        }
        // Interface enumeration and process cleanup are not interruptible. Neither
        // may hold the caller past the transfer's reserved final status window.
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        let task = std::thread::Builder::new().name("scanner-route".into()).spawn(move || {
            let valid = self.exclusively_routed(address, &transport::subnets_by_link(), |peer| lookup(peer, deadline));
            let _ = send.send(valid);
        });
        task.is_ok() && receive.recv_timeout(deadline.saturating_duration_since(Instant::now())) == Ok(true) && Instant::now() < deadline
    }

    fn exclusively_routed(self, address: std::net::SocketAddr, routes: &[Subnet], lookup: impl FnOnce(std::net::SocketAddr) -> Option<u32>) -> bool {
        let ip = address.ip();
        let link = match self {
            Self::Address(link, checked) if checked == ip => link,
            Self::Link(link) if ip.is_ipv4() => link,
            _ => return false,
        };
        // A connected subnet alone misses more-specific routes and policy routing.
        usable(&ip) && (ip.is_ipv6() || on_link(routes, link, ip)) && lookup(address) == Some(link)
    }
}

/// Whether a new entry heard on `link` fits in `known`: under the most for one link and the most for all (`most`).
fn room<V>(known: &BTreeMap<(u32, String), V>, link: u32, most: (usize, usize)) -> bool {
    known.len() < most.1 && known.keys().filter(|(heard, _)| *heard == link).count() < most.0
}

fn on_link(routes: &[Subnet], link: u32, ip: IpAddr) -> bool {
    let IpAddr::V4(address) = ip else { return false };
    usable(&ip) && unique_subnet(routes, link, address)
}

fn unique_subnet(routes: &[Subnet], link: u32, ip: std::net::Ipv4Addr) -> bool {
    let mut links = routes.iter().filter(|s| s.contains(ip)).map(|s| s.link);
    links.next() == Some(link) && links.all(|next| next == link)
}

fn kind(name: &str) -> Option<&'static str> {
    SERVICES.into_iter().find(|service| name.eq_ignore_ascii_case(service))
}

fn instance(fullname: &str, service: &str) -> Option<String> {
    let size = fullname.len().checked_sub(service.len() + 1)?;
    let (first, tail) = fullname.split_at_checked(size)?;
    (tail.starts_with('.') && tail[1..].eq_ignore_ascii_case(service) && !first.is_empty()).then(|| {
        let mut name = String::new();
        let mut chars = first.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                if let Some(next) = chars.next() {
                    name.push(next);
                }
            } else {
                name.push(c);
            }
        }
        name
    })
}

impl Catalog {
    fn expire(&mut self, now: Instant) -> bool {
        let mut changed = false;
        self.services.retain(|_, service| {
            if service.ptr_until.is_some_and(|end| end <= now) {
                changed = true;
                service.ptr_until = None;
                service.withdrawing[0] = false;
                service.instance.clear();
            }
            if service.srv_until.is_some_and(|end| end <= now) {
                changed = true;
                service.srv_until = None;
                service.withdrawing[1] = false;
                service.clear_target();
            }
            if service.txt_until.is_some_and(|end| end <= now) {
                changed = true;
                service.txt_until = None;
                service.withdrawing[2] = false;
                service.txt = None;
            }
            service.ptr_until.is_some() || service.target.is_some() || service.txt.is_some()
        });
        // An empty entry marks a previously addressed live service. Its hostname alone
        // must not bring a withdrawn endpoint back.
        let live: BTreeSet<_> = self
            .services
            .iter()
            .filter_map(|((link, _), svc)| {
                let host = svc.target.as_ref().map(|(host, _)| host).or(svc.expired_host.as_ref())?;
                Some((*link, host.as_str()))
            })
            .collect();
        self.hosts.retain(|(link, host), addresses| {
            let before = addresses.len();
            addresses.retain(|_, entry| entry.expires > now);
            changed |= before != addresses.len();
            !addresses.is_empty() || live.contains(&(*link, host.as_str()))
        });
        changed
    }

    fn update(&mut self, link: u32, record: Record, now: Instant) -> bool {
        let owner = record.name.to_ascii_lowercase();
        let expired = record.ttl == 0;
        let until = now + Duration::from_secs(u64::from(record.ttl.max(1)));
        match record.data {
            Data::Pointer(full) => {
                let Some(ty) = kind(&owner) else { return false };
                let Some(display) = instance(&full, ty) else { return false };
                let key = (link, full.to_ascii_lowercase());
                if expired {
                    if let Some(service) = self.services.get_mut(&key)
                        && let Some(end) = service.ptr_until
                    {
                        service.ptr_until = Some(end.min(until));
                        service.withdrawing[0] = true;
                    }
                    return false;
                }
                if self.services.contains_key(&key) || room(&self.services, link, MOST_SERVICES) {
                    let service = self.services.entry(key).or_default();
                    service.withdrawing[0] = false;
                    service.ptr_until = Some(until);
                    let changed = service.instance != display || service.kind != ty;
                    service.instance = display;
                    service.kind = ty.into();
                    return changed;
                }
                return false;
            }
            Data::Address(ip) => {
                if !owner.ends_with(".local") {
                    return false;
                }
                let key = (link, owner);
                // A goodbye withdraws only an address already known; for an unknown host it must not take a slot.
                if (expired || !room(&self.hosts, link, MOST_HOSTS)) && !self.hosts.contains_key(&key) {
                    return false;
                }
                let ips = self.hosts.entry(key).or_default();
                let grace = now + Duration::from_secs(1);
                if !expired && record.cache_flush {
                    for (other, entry) in ips.iter_mut() {
                        if other.is_ipv4() == ip.is_ipv4() && now.duration_since(entry.received) >= Duration::from_secs(1) {
                            entry.expires = entry.expires.min(grace);
                            entry.withdrawing = true;
                        }
                    }
                }
                if expired {
                    if let Some(entry) = ips.get_mut(&ip) {
                        entry.expires = entry.expires.min(grace);
                        entry.withdrawing = true;
                    }
                } else if ips.get(&ip).is_some_and(|a| !a.withdrawing)
                    || ips.iter().filter(|(other, a)| !a.withdrawing && other.is_ipv4() == ip.is_ipv4()).count() < MOST_PER_FAMILY
                {
                    // Each family has its own quota of live addresses, so a host's IPv6 addresses cannot keep out its
                    // first IPv4 one. Refreshing a live address leaves the count as it is; reviving a withdrawn one
                    // adds to it. Past the total, the address withdrawn longest makes room, and with none to make room
                    // a new address is not kept.
                    if ips.len() >= MOST_ADDRESSES && !ips.contains_key(&ip) {
                        match ips.iter().filter(|(_, a)| a.withdrawing).min_by_key(|(_, a)| a.expires).map(|(ip, _)| *ip) {
                            Some(old) => {
                                ips.remove(&old);
                            }
                            None => return false,
                        }
                    }
                    return ips.insert(ip, Address { received: now, expires: until, withdrawing: false }).is_none();
                }
                return false;
            }
            other => {
                if !SERVICES.iter().any(|ty| instance(&owner, ty).is_some()) {
                    return false;
                }
                let key = (link, owner);
                if (expired || !room(&self.services, link, MOST_SERVICES)) && !self.services.contains_key(&key) {
                    return false;
                }
                let service = self.services.entry(key).or_default();
                match other {
                    Data::Service { host, port } => {
                        let host = host.to_ascii_lowercase();
                        if expired && !service.target.as_ref().is_some_and(|(h, p)| *h == host && *p == port) {
                            return false;
                        }
                        let previous = service.target.clone();
                        service.withdrawing[1] = expired;
                        if expired {
                            service.srv_until = service.srv_until.map(|end| end.min(until));
                        } else {
                            service.srv_until = Some(until);
                            if port > 0 && dns_target(&host) {
                                service.expired_host = None;
                                service.target = Some((host, port));
                            } else {
                                service.clear_target();
                            }
                        }
                        return previous != service.target;
                    }
                    Data::Text(txt) => {
                        if expired && service.txt.as_ref() != Some(&txt) {
                            return false;
                        }
                        service.withdrawing[2] = expired;
                        if expired {
                            service.txt_until = service.txt_until.map(|end| end.min(until));
                        } else {
                            service.txt_until = Some(until);
                            service.received_txt = true;
                            let changed = service.txt.as_ref() != Some(&txt);
                            service.txt = Some(txt);
                            return changed;
                        }
                    }
                    _ => return false,
                }
            }
        }
        false
    }

    fn withdrawals_pending(&self) -> bool {
        self.services.values().any(|s| s.withdrawing.contains(&true)) || self.hosts.values().flat_map(|ips| ips.values()).any(|a| a.withdrawing)
    }

    /// The links each known address was seen on: one seen on two links (overlapping private networks) names neither.
    fn ip_links(&self) -> BTreeMap<IpAddr, BTreeSet<u32>> {
        let mut ip_links = BTreeMap::<IpAddr, BTreeSet<u32>>::new();
        for ((link, _), ips) in &self.hosts {
            for ip in ips.keys() {
                ip_links.entry(*ip).or_default().insert(*link);
            }
        }
        ip_links
    }

    /// The addresses of `host` on `link` that `devices` offers: usable, seen on that link alone, and routed through it.
    fn offered_ips<'a>(&'a self, ip_links: &'a BTreeMap<IpAddr, BTreeSet<u32>>, link: u32, host: &str) -> impl Iterator<Item = &'a IpAddr> {
        self.hosts
            .get(&(link, host.to_owned()))
            .into_iter()
            .flat_map(|ips| ips.keys())
            .filter(move |ip| ip_links[*ip].len() == 1 && usable(ip) && self.routed_by(link, ip))
    }

    /// Withhold known ambiguous IPv4 routes during discovery. The connector checks
    /// the actual OS route on both address families before opening a socket.
    fn routed_by(&self, link: u32, ip: &IpAddr) -> bool {
        // Even when there is another usable address, the hostname could resolve to loopback.
        if ip.to_canonical().is_loopback() {
            return false;
        }
        let IpAddr::V4(ip) = ip else { return true };
        if self.routes.is_empty() {
            return true;
        }
        unique_subnet(&self.routes, link, *ip)
    }

    fn missing(&self) -> Questions {
        let ip_links = self.ip_links();
        let mut needed = Questions::new();
        for ((link, name), svc) in &self.services {
            if svc.instance.is_empty() {
                continue;
            }
            if let Some((host, _)) = &svc.target {
                // An advertised IPv6 address may have no usable route at connection time.
                // Keep asking for IPv4 until an eligible IPv4 address arrives.
                let offered = || self.offered_ips(&ip_links, *link, host);
                if !offered().any(IpAddr::is_ipv6) {
                    needed.entry((host.clone(), AAAA)).or_default().insert(*link);
                }
                if !offered().any(IpAddr::is_ipv4) {
                    needed.entry((host.clone(), A)).or_default().insert(*link);
                }
            } else {
                needed.entry((name.clone(), SRV)).or_default().insert(*link);
            }
            if svc.txt.is_none() {
                needed.entry((name.clone(), TXT)).or_default().insert(*link);
            }
        }
        needed
    }

    fn devices(&self) -> Vec<Device> {
        #[derive(Default)]
        struct Endpoints {
            scan: Vec<Vec<String>>,
            print_hint: Vec<Vec<String>>,
            has_scanner: bool,
        }
        let ip_links = self.ip_links();
        let mut host_links = BTreeMap::<String, BTreeSet<u32>>::new();
        for (link, host) in self.hosts.keys() {
            host_links.entry(host.clone()).or_default().insert(*link);
        }
        for ((link, _), service) in &self.services {
            if let Some((host, _)) = &service.target {
                host_links.entry(host.clone()).or_default().insert(*link);
            }
        }
        let mut groups = BTreeMap::<String, (Device, Endpoints)>::new();
        let mut identities = BTreeMap::<(u32, String, &str), BTreeSet<String>>::new();
        for ((link, _), service) in &self.services {
            if let Some((host, _)) = &service.target
                && let Some(uuid) = service.uuid()
            {
                identities.entry((*link, service.instance.to_ascii_lowercase(), host)).or_default().insert(uuid);
            }
        }
        // The scanner services by link, name, host and UUID. A name is shared across service types by distinct devices, so
        // a scanner claims a printer's device only on the same host, and not when their UUIDs name different devices;
        // one known by its name (PTR) before its host (SRV) claims it until its host is known, so the printer's guessed
        // scan path does not stand in for it meanwhile.
        let scanners: BTreeSet<(u32, String, Option<String>, Option<String>)> = self
            .services
            .iter()
            .filter(|(_, s)| !s.instance.is_empty() && !matches!(s.kind.as_str(), "_ipp._tcp.local" | "_ipps._tcp.local"))
            .map(|((link, _), s)| (*link, s.instance.to_ascii_lowercase(), s.target.as_ref().map(|(host, _)| host.to_ascii_lowercase()), s.uuid()))
            .collect();
        for ((link, _), service) in &self.services {
            let Some((host, port)) = &service.target else { continue };
            if service.instance.is_empty() {
                continue;
            }
            let txt = |key: &str| service.txt.as_ref().and_then(|t| t.get(key)).map(String::as_str).unwrap_or("");
            let name = service.instance.to_ascii_lowercase();
            let ids = identities.get(&(*link, name.clone(), host));
            let uuid = service.uuid().or_else(|| ids.filter(|s| s.len() == 1)?.first().cloned());
            // Advertised UUIDs disambiguate services only within the same link and target host.
            let id = uuid.map_or_else(|| format!("mdns:{link}:{}:{name}@{host}", name.len()), |id| format!("uuid:{link}:{}:{host}:{id}", host.len()));
            let printer = matches!(service.kind.as_str(), "_ipp._tcp.local" | "_ipps._tcp.local");
            let mut addresses = Vec::new();
            // Without a TXT record the usual path is taken only once a TXT question went unanswered for a whole
            // window, so a service never asked stays pending rather than offered with a guessed path.
            if (!printer && (service.txt.is_some() || (self.settled && service.txt_queried && !service.received_txt)))
                || (printer && self.settled && txt("scan").eq_ignore_ascii_case("T"))
            {
                let secure = service.kind == "_uscans._tcp.local";
                let Ok(base) = Url::parse(if secure { "https://localhost/" } else { "http://localhost/" }) else { continue };
                let resource = if printer || txt("rs").trim_matches('/').is_empty() { "eSCL" } else { txt("rs").trim_matches('/') };
                let port = if printer { 80 } else { *port };
                let mut names = Vec::new();
                let local_ips = self.hosts.get(&(*link, host.clone()));
                let hostname_usable = url_host(host)
                    && host_links.get(host).is_some_and(|links| links.len() == 1)
                    && local_ips.is_none_or(|ips| !ips.is_empty() && ips.keys().all(|ip| ip_links[ip].len() == 1 && self.routed_by(*link, ip)));
                let mut hostnames = Vec::new();
                if hostname_usable && local_ips.is_none() {
                    hostnames.push((host.clone(), Some(format!("mdns-link={link}"))));
                }
                for ip in self.offered_ips(&ip_links, *link, host) {
                    // A certificate can name only the host. Keep a restricted HTTPS route
                    // for each screened address, even if DNS currently returns only the last one,
                    // and even if the host also has addresses that are not offered (link-local IPv6,
                    // say). Only a loopback address withholds the hostname: DNS could return it.
                    let pinned_tls =
                        secure && url_host(host) && local_ips.is_some_and(|ips| !ips.keys().any(|other| other.to_canonical().is_loopback()));
                    if pinned_tls || (hostname_usable && hostnames.is_empty()) {
                        hostnames.push((host.clone(), Some(format!("mdns-link={link}&mdns-ip={ip}"))));
                    }
                    let name = match ip {
                        IpAddr::V4(v) => v.to_string(),
                        IpAddr::V6(v) => format!("[{v}]"),
                    };
                    names.push((name, Some(format!("mdns-link={link}"))));
                }
                if secure {
                    names.splice(..0, hostnames);
                } else {
                    names.extend(hostnames);
                }
                for (name, restriction) in names {
                    let mut url = base.clone();
                    if url.set_host(Some(&name)).is_ok() && url.set_port(Some(port)).is_ok() {
                        url.set_path(resource);
                        url.set_fragment(restriction.as_deref());
                        // Only an address the scanner client takes is offered: a long host name and path can fit DNS
                        // yet not the client's address limits, while a shorter numeric address still may.
                        let address = url.to_string();
                        if crate::Scanner::parse_address(&address).is_ok() {
                            addresses.push(address);
                        }
                    }
                }
            }
            let model = txt("ty").trim().to_owned();
            let (device, endpoints) = groups.entry(id.clone()).or_insert_with(|| {
                (
                    Device {
                        id,
                        name: service.instance.clone(),
                        model: String::new(),
                        printer: false,
                        addresses: Vec::new(),
                        services: Vec::new(),
                        windows_id: None,
                        #[cfg(target_os = "linux")]
                        sane_id: None,
                    },
                    Endpoints::default(),
                )
            });
            if device.model.is_empty() {
                device.model = model;
            }
            device.printer |= printer;
            if printer {
                let (host, own) = (host.to_ascii_lowercase(), service.uuid());
                endpoints.has_scanner |= scanners.iter().any(|(on, scanner, at, id)| {
                    on == link && *scanner == name && at.as_ref().is_none_or(|at| *at == host) && (id.is_none() || own.is_none() || *id == own)
                });
                endpoints.print_hint.push(addresses);
            } else {
                endpoints.has_scanner = true;
                endpoints.scan.push(addresses);
            }
        }
        groups
            .into_values()
            .map(|(mut device, endpoints)| {
                device.services = if endpoints.has_scanner { endpoints.scan } else { endpoints.print_hint };
                device.services.retain(|s| !s.is_empty());
                device.services.sort_by_key(|s| s[0].starts_with("https:"));
                device.addresses = device.services.iter().flatten().cloned().collect();
                device.addresses.sort_by_key(|url| url.starts_with("https:"));
                let mut seen = BTreeSet::new();
                device.addresses.retain(|address| seen.insert(address.clone()));
                device
            })
            .collect()
    }
}

/// Combine the print spooler's queue names with physical devices that advertise printing or scanning.
pub fn with_printers(devices: Vec<Device>, printers: &[String]) -> Vec<Device> {
    with_installed(devices, printers, &[])
}

fn comparable(name: &str) -> String {
    let name = name.trim().to_lowercase();
    name.strip_suffix(" series").unwrap_or(&name).to_owned()
}

/// Only a locally configured eSCL endpoint can identify an advertised route.
/// A UUID in a multicast reply does not establish ownership of an installed scanner.
pub fn with_installed(devices: Vec<Device>, printers: &[String], scanners: &[(String, String)]) -> Vec<Device> {
    merge_installed(devices, printers, scanners, |d, id| {
        d.id = format!("wia:{id}");
        d.windows_id = Some(id.into());
    })
}

#[cfg(target_os = "linux")]
pub fn with_sane(devices: Vec<Device>, printers: &[String], scanners: &[(String, String)]) -> Vec<Device> {
    merge_installed(devices, printers, scanners, |d, id| {
        d.id = format!("sane:{id}");
        d.sane_id = Some(id.into());
    })
}

fn merge_installed(mut devices: Vec<Device>, printers: &[String], scanners: &[(String, String)], assign: impl Fn(&mut Device, &str)) -> Vec<Device> {
    let endpoints: Vec<_> = scanners
        .iter()
        .map(|(id, _)| {
            let mut url = Url::parse(id.strip_prefix("escl:")?).ok()?;
            if url.path() == "/" {
                url.set_path("/eSCL");
            }
            Some(url)
        })
        .collect();
    let matches_endpoint = |url: &Url, address: &str| {
        // Compare the configured service, retaining the restriction on the selected route.
        let service = address.split_once('#').map_or(address, |(service, _)| service);
        service.trim_end_matches('/') == url.as_str().trim_end_matches('/')
    };
    let candidates: Vec<Vec<_>> = endpoints
        .iter()
        .map(|endpoint| {
            devices
                .iter()
                .enumerate()
                .filter(|(_, d)| endpoint.as_ref().is_some_and(|url| d.addresses.iter().any(|s| matches_endpoint(url, s))))
                .map(|(i, _)| i)
                .collect()
        })
        .collect();
    let mut owners = vec![BTreeSet::new(); devices.len()];
    for ((id, _), matches) in scanners.iter().zip(&candidates) {
        for &index in matches {
            owners[index].insert(id);
        }
    }
    let mut assigned = BTreeSet::new();
    for (((id, name), matches), endpoint) in scanners.iter().zip(&candidates).zip(&endpoints) {
        if !assigned.insert(id) {
            continue;
        }
        if let [index] = matches.as_slice()
            && owners[*index].len() == 1
            && let Some(url) = endpoint
        {
            // The configured endpoint does not vouch for other advertised aliases or services.
            let device = &mut devices[*index];
            device.addresses.retain(|s| matches_endpoint(url, s));
            for service in &mut device.services {
                service.retain(|s| matches_endpoint(url, s));
            }
            device.services.retain(|s| !s.is_empty());
            assign(device, id);
        } else {
            let mut d = Device {
                id: String::new(),
                name: name.clone(),
                model: String::new(),
                printer: false,
                addresses: Vec::new(),
                services: Vec::new(),
                windows_id: None,
                #[cfg(target_os = "linux")]
                sane_id: None,
            };
            assign(&mut d, id);
            devices.push(d);
        }
    }
    add_queues(devices, printers.iter().map(|name| (name.as_str(), "")))
}

/// Keep the spooler name as the key. Its optional description may identify a physical device.
pub fn add_queues<'a>(mut devices: Vec<Device>, queues: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<Device> {
    let device_count = devices.len();
    let mut seen_queues = BTreeSet::new();
    let queues: Vec<_> = queues.into_iter().filter(|(name, _)| !name.trim().is_empty() && seen_queues.insert(*name)).collect();
    let mut label_counts = BTreeMap::new();
    for (_, description) in &queues {
        *label_counts.entry(comparable(description)).or_insert(0usize) += 1;
    }
    for (name, description) in queues {
        let key = comparable(name);
        let label = comparable(description);
        let matches_alias = |d: &Device, alias: &str| !alias.is_empty() && (comparable(&d.name) == alias || comparable(&d.model) == alias);
        let unique_description = label_counts[&label] == 1;
        let mut candidates =
            devices[..device_count].iter_mut().filter(|d| matches_alias(d, &key) || (unique_description && matches_alias(d, &label)));
        if let Some(candidate) = candidates.next()
            && candidates.next().is_none()
        {
            candidate.printer = true;
            continue;
        }
        devices.push(Device {
            id: format!("queue:{name}"),
            name: name.to_owned(),
            model: description.to_owned(),
            printer: true,
            addresses: Vec::new(),
            services: Vec::new(),
            windows_id: None,
            #[cfg(target_os = "linux")]
            sane_id: None,
        });
    }
    devices.sort_by_cached_key(|d| (!d.can_scan(), d.name.to_lowercase()));
    devices
}

/// Discovery requires both a checked reply and an enforceable outgoing interface.
const UNCHECKED: &str = "Scanner discovery is unavailable because this system cannot enforce the scanner’s network interface.";

/// Whether a browse may run: only where replies can be checked as on-link (`checks_on_link`), which RFC 6762 §11
/// asks of unicast replies. Elsewhere it is refused as unsupported, not run on trust in private source addresses.
fn on_link_checked(checks_on_link: bool) -> Result<(), crate::ScanError> {
    if checks_on_link { Ok(()) } else { Err(crate::ScanError::new(crate::ErrorKind::Unsupported, UNCHECKED)) }
}

/// Publish resolved devices as replies arrive, including details sent in separate datagrams.
/// Without a checked and enforceable route this returns [`crate::ErrorKind::Unsupported`]. Installed scanners and direct
/// eSCL addresses remain available without multicast discovery.
pub fn browse(cancelled: impl Fn() -> bool, changed: impl FnMut(Vec<Device>)) -> Result<(), crate::ScanError> {
    on_link_checked(transport::CHECKS_ON_LINK)?;
    if cancelled() {
        return Ok(());
    }
    let links = transport::subnets_by_link();
    // A route backend is not enough: every discovered connection is also bound to its interface, which an older
    // kernel, or one that keeps the option for privileged processes, refuses. Such a system cannot connect to anything
    // it finds, so it does not browse.
    on_link_checked(links.iter().find(|s| !s.address.is_loopback()).is_none_or(|s| crate::client::holds_link(s.link)))?;
    browse_with(links, &cancelled, changed, |packets, stopped, routes, receive| transport::exchange(packets, &stopped, routes, receive))
        .map_err(crate::ScanError::from)
}

/// The most follow-up questions one browse round sends.
const ROUND_QUESTIONS: usize = 64;

/// For each question, the links needing it or the links that actually sent it.
type Questions = BTreeMap<(String, u16), BTreeSet<u32>>;

fn next_round(mut needed: Questions, asked: &Questions, eligible: &BTreeSet<u32>, room: usize) -> Vec<(String, u16)> {
    needed.retain(|_, links| {
        links.retain(|link| eligible.contains(link));
        !links.is_empty()
    });
    if needed.len() <= room {
        return needed.into_keys().collect();
    }
    let (fresh, again): (Vec<_>, Vec<_>) =
        needed.into_iter().partition(|(question, links)| asked.get(question).is_none_or(|sent| !links.is_subset(sent)));
    fresh.into_iter().chain(again).take(room).map(|(q, _)| q).collect()
}

/// `routes` are the links' IPv4 subnets, which decide whether an address is routed through the link it was heard on.
/// Each exchange gives them again as it found them, before its replies: a link that came up between rounds is then
/// known when its records arrive.
fn browse_with(
    routes: Vec<Subnet>,
    cancelled: &impl Fn() -> bool,
    mut changed: impl FnMut(Vec<Device>),
    mut exchange: impl FnMut(
        &[Vec<u8>],
        &dyn Fn() -> bool,
        &mut dyn FnMut(Vec<Subnet>, BTreeSet<u32>),
        &mut dyn FnMut(u32, &[u8]),
    ) -> Result<transport::Sent, String>,
) -> Result<(), String> {
    let stopped = std::cell::Cell::new(false);
    let cancelled = || {
        stopped.set(stopped.get() || cancelled());
        stopped.get()
    };
    let mut covered = BTreeSet::new();
    let mut eligible = BTreeSet::new();
    let mut catalog = Catalog { routes, ..Catalog::default() };
    let mut last = Vec::new();
    let mut questions = SERVICES.into_iter().map(|s| (s.to_owned(), PTR)).collect::<Vec<_>>();
    let mut asked = Questions::new();
    let mut result = Ok(());
    for _ in 0..4 {
        if cancelled() {
            break;
        }
        if questions.is_empty() {
            if !catalog.withdrawals_pending() {
                break;
            }
            questions = SERVICES.into_iter().map(|s| (s.to_owned(), PTR)).collect();
        }
        // Only successfully encoded questions have a position in the transport result.
        let mut posted = Vec::new();
        let mut packets = Vec::new();
        for question in &questions {
            if let Some(packet) = dns::question(&question.0, question.1) {
                posted.push(question);
                packets.push(packet);
            }
        }
        let snapshot = std::cell::RefCell::new(None);
        let exchanged = exchange(
            &packets,
            &cancelled,
            &mut |subnets, links| {
                eligible = links;
                *snapshot.borrow_mut() = Some(subnets);
            },
            &mut |link, packet| {
                if cancelled() {
                    return;
                }
                let now = Instant::now();
                // The exchange's own subnets, given before its replies, decide them; endpoints are judged again with them
                // even if no record changes.
                let mut dirty = catalog.expire(now);
                if let Some(subnets) = snapshot.borrow_mut().take() {
                    dirty |= catalog.routes != subnets;
                    catalog.routes = subnets;
                }
                if let Some(records) = dns::records(packet) {
                    for record in records {
                        dirty |= catalog.update(link, record, now);
                    }
                }
                if !dirty {
                    return;
                }
                let current = catalog.devices();
                if current != last {
                    last = current.clone();
                    changed(current);
                }
            },
        );
        if cancelled() {
            return Ok(());
        }
        // Subnets an exchange gave without any reply after them still decide its endpoints: a change is published.
        let mut routes_changed = false;
        if let Some(subnets) = snapshot.into_inner() {
            routes_changed = catalog.routes != subnets;
            catalog.routes = subnets;
        }
        let sent = match exchanged {
            Ok(sent) => sent,
            Err(error) => {
                result = Err(error);
                break;
            }
        };
        // A transient send failure leaves every question outstanding, including follow-ups.
        // Retry the same batch within the four rounds. Listener and receive errors are terminal.
        if sent.is_empty() {
            result = Err("No multicast query could be sent.".into());
            // The exchange's subnets decide the endpoints all the same, and records can lapse meanwhile: the list they
            // leave is published before the retry, not only once something else changes it.
            if catalog.expire(Instant::now()) | routes_changed {
                let current = catalog.devices();
                if current != last && !cancelled() {
                    last = current.clone();
                    changed(current);
                }
            }
            continue;
        }
        result = Ok(());
        let mut queried = Vec::new();
        for (&(link, place), &whole_window) in &sent {
            let Some(&(name, kind)) = posted.get(place) else { continue };
            if *kind == PTR {
                covered.insert((link, name.clone()));
            } else {
                asked.entry((name.clone(), *kind)).or_default().insert(link);
                if *kind == TXT && whole_window {
                    queried.push((link, name.clone()));
                }
            }
        }
        let ask_services = eligible.iter().any(|link| SERVICES.iter().any(|name| !covered.contains(&(*link, (*name).to_owned()))));
        catalog.txt_queried(&queried);
        // Records can lapse while no packet arrives: expire them before deciding what is still missing.
        if catalog.expire(Instant::now()) | routes_changed {
            let current = catalog.devices();
            if current != last && !cancelled() {
                last = current.clone();
                changed(current);
            }
        }
        let services = if ask_services { SERVICES.len() } else { 0 };
        questions = next_round(catalog.missing(), &asked, &eligible, ROUND_QUESTIONS - services);
        if ask_services {
            questions.splice(0..0, SERVICES.into_iter().map(|s| (s.to_owned(), PTR)));
        }
    }
    if !cancelled() {
        catalog.finish_browse(Instant::now(), result.is_ok());
        let current = catalog.devices();
        if current != last {
            changed(current);
        }
    }
    result
}

impl Catalog {
    /// The services named in `asked` had their TXT question sent, on the link given with each, in an exchange that
    /// ran its full window. A service on another link was not asked by it.
    fn txt_queried(&mut self, asked: &[(u32, String)]) {
        for ((link, name), service) in &mut self.services {
            if asked.iter().any(|(on, asked)| on == link && asked == name) {
                service.txt_queried = true;
            }
        }
    }

    fn finish_browse(&mut self, now: Instant, settled: bool) {
        if settled {
            // The bounded browse ended. Do not select a record still being withdrawn.
            for ips in self.hosts.values_mut() {
                ips.retain(|_, address| !address.withdrawing);
            }
            for svc in self.services.values_mut() {
                for (pending, expiry) in svc.withdrawing.into_iter().zip([&mut svc.ptr_until, &mut svc.srv_until, &mut svc.txt_until]) {
                    if pending {
                        *expiry = Some(now);
                    }
                }
            }
        }
        self.expire(now);
        self.settled = settled;
    }
}
