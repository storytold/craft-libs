//! Which file a memory address belongs to, from the text of Linux's `/proc/self/maps`, read byte by byte.

/// The bytes kept of a file's name, which is longer only when the file is deleted.
const MAX_NAME: usize = 255;

/// Looks for the line of one address: `start-end permissions offset device inode path`, the first two and the offset in
/// hexadecimal.
pub(crate) struct Search {
    wanted: u64,
    /// The field the next byte is in: 0 the start, 1 the end, 2 the permissions, 3 the offset, 4 the device, 5 the inode
    /// and 6 the path.
    field: u8,
    start: u64,
    end: u64,
    offset: u64,
    name: [u8; MAX_NAME],
    name_len: usize,
}

impl Search {
    pub(crate) const fn new(wanted: u64) -> Self {
        Self { wanted, field: 0, start: 0, end: 0, offset: 0, name: [0; MAX_NAME], name_len: 0 }
    }

    /// Takes the next byte of the file. True at the end of the line that has the address: [`Search::name`] and
    /// [`Search::place`] are that line's.
    pub(crate) fn take(&mut self, byte: u8) -> bool {
        match (self.field, byte) {
            (_, b'\n') => {
                if (self.start..self.end).contains(&self.wanted) {
                    return true;
                }
                *self = Self::new(self.wanted);
            }
            (0, b'-') | (1..=5, b' ') => self.field += 1,
            (0, _) => self.start = with_digit(self.start, byte),
            (1, _) => self.end = with_digit(self.end, byte),
            (3, _) => self.offset = with_digit(self.offset, byte),
            (2 | 4 | 5, _) => {}
            // The path: spaces in front of it, then the folders, of which only the last part stays.
            (_, b'/') => self.name_len = 0,
            (_, b' ') if self.name_len == 0 => {}
            _ => {
                if let Some(place) = self.name.get_mut(self.name_len) {
                    *place = byte;
                    self.name_len += 1;
                }
            }
        }
        false
    }

    /// The file's name without its folders; empty for memory that is no file's.
    pub(crate) fn name(&self) -> &[u8] {
        self.name.get(..self.name_len).unwrap_or_default()
    }

    /// The address's place in the file.
    pub(crate) fn place(&self) -> u64 {
        self.wanted.wrapping_sub(self.start).wrapping_add(self.offset)
    }
}

fn with_digit(number: u64, digit: u8) -> u64 {
    let digit = char::from(digit).to_digit(16).unwrap_or(0);
    number.wrapping_mul(16).wrapping_add(u64::from(digit))
}

#[cfg(test)]
mod tests {
    use super::Search;

    const MAPS: &[u8] = b"\
55d0c0000000-55d0c0010000 r--p 00000000 08:02 173521                     /usr/bin/vector craft
55d0c0010000-55d0c0020000 r-xp 0000f000 08:02 173521                     /usr/bin/vector craft
7f0000000000-7f0000001000 rw-p 00000000 00:00 0
7f0000002000-7f0000003000 r-xp 00001000 08:02 90                         /usr/lib/libdriver.so.1 (deleted)
7ffc00000000-7ffc00001000 r-xp 00000000 00:00 0                          [vdso]
";

    fn find(address: u64) -> Option<(String, u64)> {
        let mut search = Search::new(address);
        MAPS.iter().any(|byte| search.take(*byte)).then(|| (String::from_utf8_lossy(search.name()).into_owned(), search.place()))
    }

    #[test]
    fn an_address_gives_the_file_that_holds_it_and_the_place_in_it() {
        assert_eq!(find(0x55d0_c001_0123), Some(("vector craft".into(), 0xf123)));
        assert_eq!(find(0x7f00_0000_2000), Some(("libdriver.so.1 (deleted)".into(), 0x1000)), "a range's first byte");
        assert_eq!(find(0x7f00_0000_0010), Some((String::new(), 0x10)), "memory of no file has no name");
        assert_eq!(find(0x7f00_0000_3000), None, "a range's end is outside it");
        assert_eq!(find(0), None);
    }
}
