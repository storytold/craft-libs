//! Which received mDNS replies discovery may read: those sent to the mDNS group, whose scope is the
//! local link, and unicast replies from a source on the link they arrived on (RFC 6762, section 11).

use std::net::Ipv4Addr;

pub(super) const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);

/// An IPv4 subnet of one receiving interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Subnet {
    pub(super) link: u32,
    pub(super) address: Ipv4Addr,
    pub(super) prefix: u8,
}

impl Subnet {
    fn contains(&self, ip: Ipv4Addr) -> bool {
        let mask = u32::MAX.checked_shl(32 - u32::from(self.prefix.min(32))).unwrap_or(0);
        u32::from(self.address) & mask == u32::from(ip) & mask
    }

    /// Reads `<link> <address>/<prefix>`.
    #[cfg(test)]
    pub(super) fn parse(text: &str) -> Option<Self> {
        let (link, net) = text.split_once(' ')?;
        let (address, prefix) = net.split_once('/')?;
        let prefix = prefix.parse().ok().filter(|p| *p <= 32)?;
        Some(Self { link: link.parse().ok()?, address: address.parse().ok()?, prefix })
    }
}

/// Whether a reply from `source`, sent to `destination` and received on `link`, comes from the local link.
pub(super) fn accepted(source: Ipv4Addr, destination: Ipv4Addr, link: u32, subnets: &[Subnet]) -> bool {
    destination == GROUP || source.is_link_local() || subnets.iter().any(|s| s.link == link && s.contains(source))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicast_replies_count_only_from_the_receiving_links_subnets() {
        let home = Subnet::parse("7 192.168.1.20/24").unwrap();
        let lab = Subnet::parse("9 10.0.0.5/8").unwrap();
        let subnets = [home, lab];
        let me = Ipv4Addr::new(192, 168, 1, 20);
        // On the subnet of the link it arrived on.
        assert!(accepted(Ipv4Addr::new(192, 168, 1, 77), me, 7, &subnets));
        // Routed from elsewhere, or on another interface's subnet.
        assert!(!accepted(Ipv4Addr::new(203, 0, 113, 9), me, 7, &subnets));
        assert!(!accepted(Ipv4Addr::new(10, 1, 2, 3), me, 7, &subnets));
        assert!(!accepted(Ipv4Addr::new(192, 168, 1, 77), me, 0, &subnets));
        // Link-local sources are on every link.
        assert!(accepted(Ipv4Addr::new(169, 254, 3, 4), me, 7, &subnets));
        // Replies to the group stay link-scoped whatever their source.
        assert!(accepted(Ipv4Addr::new(203, 0, 113, 9), GROUP, 7, &subnets));
        assert!(accepted(Ipv4Addr::new(203, 0, 113, 9), GROUP, 0, &[]));
    }

    #[test]
    fn subnets_of_any_length_are_read_and_bad_ones_refused() {
        let all = Subnet::parse("3 192.168.1.20/0").unwrap();
        assert!(all.contains(Ipv4Addr::new(8, 8, 8, 8)));
        let host = Subnet::parse("3 192.168.1.20/32").unwrap();
        assert!(host.contains(Ipv4Addr::new(192, 168, 1, 20)) && !host.contains(Ipv4Addr::new(192, 168, 1, 21)));
        for bad in ["3 192.168.1.20/33", "3 192.168.1.20", "x 192.168.1.20/24", "3 fe80::1/64", "3"] {
            assert_eq!(Subnet::parse(bad), None, "{bad}");
        }
    }
}
