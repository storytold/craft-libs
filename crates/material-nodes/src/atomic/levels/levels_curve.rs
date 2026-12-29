use super::ChannelRange;
use crate::output_precision::store_pixel;
use craft_material_document::OutputFormat;

/// Resolved input and output ranges, midtone curves, and intermediate clamping for a Levels node.
#[derive(Clone)]
pub struct LevelsCurve {
    pub(super) ranges: [ChannelRange; 4],
    pub(super) channels: usize,
    pub(super) clamp: bool,
}

impl LevelsCurve {
    /// Splits the output endpoints from the input table when intermediate clamping is enabled, the output spans fit in
    /// `f32`, and adding each used channel's span to its lower endpoint stores the same level as its upper endpoint
    /// in both normalized formats, 8-bit and 16-bit.
    /// A device whose endpoints come from functions has to return the upper endpoint itself where the table holds 1.
    pub fn split_output(&self) -> Option<(Self, [f32; 4], [f32; 4])> {
        if !self.clamp || self.ranges.iter().any(|channel| channel.out_span.is_infinite()) {
            return None;
        }

        if self.ranges[..self.channels].iter().any(|channel| {
            let endpoints = [channel.out_low + channel.out_span, channel.out_high, 0.0, 0.0];
            [OutputFormat::U8, OutputFormat::U16].into_iter().any(|format| {
                let [reconstructed, upper, ..] = store_pixel(endpoints, format);
                reconstructed != upper
            })
        }) {
            return None;
        }

        let low = self.ranges.each_ref().map(|channel| channel.out_low);
        let high = self.ranges.each_ref().map(|channel| channel.out_high);
        let mut input = self.clone();
        for channel in &mut input.ranges {
            channel.out_low = 0.0;
            channel.out_high = 1.0;
            channel.out_span = 1.0;
        }
        Some((input, low, high))
    }

    /// Compare the table layout, clamping, and the active channels' settings bit for bit.
    pub fn same_table(&self, other: &Self) -> bool {
        self.clamp == other.clamp && self.channels == other.channels && (0..self.channels).all(|i| self.ranges[i].bits() == other.ranges[i].bits())
    }

    /// The size in bytes of the table's sample data.
    pub fn table_bytes(&self) -> u64 {
        (u64::from(u16::MAX) + 1) * self.channels as u64 * size_of::<f32>() as u64
    }

    /// Build one row for each of the 65,536 input levels, in order. Each row has one gray channel or four channels in RGBA order.
    pub fn table(&self) -> Vec<f32> {
        let value = |level| f32::from(level) / f32::from(u16::MAX);
        if self.channels == 1 {
            return (0..=u16::MAX).map(|level| self.ranges[0].map(value(level), self.clamp)).collect();
        }

        // Linked RGB controls often need only one power evaluation per input code
        let bits = self.ranges.each_ref().map(ChannelRange::bits);
        let source = std::array::from_fn::<_, 4, _>(|i| (0..i).find(|&j| bits[i] == bits[j]).unwrap_or(i));
        let mut table = Vec::with_capacity((usize::from(u16::MAX) + 1) * self.channels);
        for level in 0..=u16::MAX {
            let mut row = [0.0; 4];
            for (i, &channel) in source.iter().enumerate() {
                row[i] = if channel == i { self.ranges[i].map(value(level), self.clamp) } else { row[channel] };
            }
            table.extend_from_slice(&row);
        }
        table
    }
}

impl ChannelRange {
    fn bits(&self) -> [u32; 8] {
        let Self { in_low, in_high, in_span, scale, gamma, out_low, out_high, out_span } = *self;
        [in_low, in_high, in_span, scale, gamma, out_low, out_high, out_span].map(f32::to_bits)
    }
}

#[test]
fn linked_and_independent_channels_match_each_scalar_curve() {
    let ranges = [0.2, 0.4, 0.2, 0.7].map(|mid| ChannelRange::new(0.1, mid, 0.9, 0.2, 0.6));
    let curve = LevelsCurve { ranges, channels: 4, clamp: false };
    let table = curve.table();

    for (level, row) in table.as_chunks::<4>().0.iter().enumerate() {
        let value = level as f32 / f32::from(u16::MAX);
        for (&actual, range) in row.iter().zip(&curve.ranges) {
            assert_eq!(actual.to_bits(), range.map(value, curve.clamp).to_bits());
        }
    }
}
