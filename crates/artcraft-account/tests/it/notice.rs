use craft_artcraft_account::{CreditNotice, credit_notice};

#[test]
fn a_notice_compares_the_balance_with_the_price_of_a_picture() {
    let cases = [
        (Some(512), Some(5), CreditNotice::Enough),
        (Some(15), Some(5), CreditNotice::Enough),
        (Some(14), Some(5), CreditNotice::Low { pictures: 2 }),
        (Some(5), Some(5), CreditNotice::Low { pictures: 1 }),
        (Some(3), Some(5), CreditNotice::NotEnough { missing: 2 }),
        (Some(0), Some(0), CreditNotice::Enough),
        (None, Some(5), CreditNotice::Unknown),
        (Some(0), None, CreditNotice::Unknown),
    ];
    for (balance, price, expected) in cases {
        assert_eq!(credit_notice(balance, price), expected);
    }
}
