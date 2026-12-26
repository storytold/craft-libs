//! What to tell a person about their credits before they spend any.

/// A balance that pays for fewer pictures than this is low.
pub const LOW_BELOW_PICTURES: u64 = 3;

/// How a balance compares with the price of one picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreditNotice {
    /// Nothing to say.
    Enough,
    /// The balance pays for this many pictures, fewer than [`LOW_BELOW_PICTURES`].
    Low { pictures: u64 },
    /// The balance is this many credits short of one picture.
    NotEnough { missing: u64 },
    /// The balance or the price could not be read.
    Unknown,
}

/// Compares a balance with the price of one picture, both in credits. Pass `None` for a number
/// that could not be read; it is never treated as 0.
pub fn credit_notice(balance: Option<u64>, price: Option<u64>) -> CreditNotice {
    let (Some(balance), Some(price)) = (balance, price) else {
        return CreditNotice::Unknown;
    };
    match balance.checked_div(price) {
        // The picture is free.
        None => CreditNotice::Enough,
        Some(0) => CreditNotice::NotEnough { missing: price - balance },
        Some(pictures) if pictures < LOW_BELOW_PICTURES => CreditNotice::Low { pictures },
        Some(_) => CreditNotice::Enough,
    }
}
