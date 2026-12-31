use super::support::{pcapng, sample_frames};
use craft_pcap::{iso8601, summarize};

#[test]
fn a_timestamp_is_written_in_utc_with_nine_decimals() {
    for (ns, expected) in [
        (0, "1970-01-01T00:00:00.000000000Z"),
        (1, "1970-01-01T00:00:00.000000001Z"),
        (999_999_999, "1970-01-01T00:00:00.999999999Z"),
        (1_000_000_000, "1970-01-01T00:00:01.000000000Z"),
        (951_868_799_999_999_999, "2000-02-29T23:59:59.999999999Z"),
        (1_700_000_000_123_456_000, "2023-11-14T22:13:20.123456000Z"),
        (4_107_542_399_999_999_999, "2100-02-28T23:59:59.999999999Z"),
        (4_107_542_400_000_000_000, "2100-03-01T00:00:00.000000000Z"),
        // Both sides of the largest `i64`.
        (9_223_372_036_854_775_807, "2262-04-11T23:47:16.854775807Z"),
        (9_223_372_036_854_775_808, "2262-04-11T23:47:16.854775808Z"),
        (u64::MAX, "2554-07-21T23:34:33.709551615Z"),
    ] {
        assert_eq!(iso8601(ns), expected, "{ns}");
    }
}

#[test]
fn a_packet_outside_1970_to_2554_has_no_time() {
    let base = pcapng(&sample_frames()[..1]);
    // The packet is at 1,700,000,000 s; `if_tsoffset` moves it to the ends of the range and one second past them.
    for (offset_s, expected) in [
        (-1_700_000_001i64, None),
        (-1_700_000_000, Some("1970-01-01T00:00:00.000000000Z")),
        (16_746_744_073, Some("2554-07-21T23:34:33.000000000Z")),
        (16_746_744_074, None),
    ] {
        let mut data = base[..52].to_vec();
        data.extend(14u16.to_le_bytes());
        data.extend(8u16.to_le_bytes());
        data.extend(offset_s.to_le_bytes());
        data.extend(&base[52..]);
        data[32..36].copy_from_slice(&44u32.to_le_bytes());
        data[68..72].copy_from_slice(&44u32.to_le_bytes());
        let summary = summarize(&data, &|| false).unwrap();
        assert_eq!(summary.packets, 1, "{offset_s}");
        assert_eq!(summary.first_ts_ns.map(iso8601).as_deref(), expected, "{offset_s}");
    }
}
