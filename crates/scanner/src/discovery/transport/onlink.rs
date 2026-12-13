//! Which received mDNS replies discovery may read: those sent to the mDNS group, whose scope is the
//! local link, and unicast replies from a source on the link they arrived on (RFC 6762, section 11).

use std::net::Ipv4Addr;

pub(super) const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);

pub(super) use crate::discovery::Subnet;

/// Whether a reply from `source`, sent to `destination` and received on `link`, comes from the local link. A unicast
/// reply's source must be on a subnet of the receiving interface, a link-local source included (RFC 6762 section
/// 11): an interface with no link-local address has no link-local subnet.
pub(super) fn accepted(source: Ipv4Addr, destination: Ipv4Addr, link: u32, subnets: &[Subnet]) -> bool {
    destination == GROUP || subnets.iter().any(|s| s.link == link && s.contains(source))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicast_replies_count_only_from_the_receiving_links_subnets() {
        let home = Subnet::parse("7 192.168.1.20/24").unwrap();
        let lab = Subnet::parse("9 10.0.0.5/8").unwrap();
        let direct = Subnet::parse("8 169.254.10.10/16").unwrap();
        let subnets = [home, lab, direct];
        let me = Ipv4Addr::new(192, 168, 1, 20);
        // On the subnet of the link it arrived on.
        assert!(accepted(Ipv4Addr::new(192, 168, 1, 77), me, 7, &subnets));
        // Routed from elsewhere, or on another interface's subnet.
        assert!(!accepted(Ipv4Addr::new(203, 0, 113, 9), me, 7, &subnets));
        assert!(!accepted(Ipv4Addr::new(10, 1, 2, 3), me, 7, &subnets));
        assert!(!accepted(Ipv4Addr::new(192, 168, 1, 77), me, 0, &subnets));
        // A link-local source counts only on an interface with a link-local address of its own.
        assert!(accepted(Ipv4Addr::new(169, 254, 3, 4), me, 8, &subnets));
        assert!(!accepted(Ipv4Addr::new(169, 254, 3, 4), me, 7, &subnets), "a link-local source passed on a link without one");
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
