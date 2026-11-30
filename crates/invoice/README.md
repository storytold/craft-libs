# craft-invoice

`craft-invoice` is a pure, application-independent data model and exact arithmetic
for a deliberately limited invoice draft. It has no PDF, XML, file, network, or UI
code and does not validate invoice standards.

The current calculator accepts EUR drafts with German parties, positive quantities,
non-negative unit prices and standard-rated VAT above zero through 100 percent.
Decimal input is a string with at most twelve integral and six fractional digits.
It rounds each line net half-up to cents, groups rounded line nets by VAT rate, then
rounds VAT once per rate group. Unsupported or invalid drafts produce field-level
issues without totals. A successful calculation says `standards_validation` is
`not_performed`.

Credits, exemptions, reverse charge, adjustments, additional currencies, full legal
party details and standards export remain outside this contract. Callers that decode
untrusted input must bound its size and nesting before allocating the model; the
calculator caps line count before allocating derived totals.

```rust
use craft_invoice::{Decimal, Draft, Line, Party, calculate};

# fn main() -> Result<(), Box<dyn std::error::Error>> {
let draft = Draft {
    number: "INV-1".into(),
    issue_date: "2026-11-30".into(),
    currency: "EUR".into(),
    seller: Party { name: "Seller".into(), country_code: "DE".into() },
    buyer: Party { name: "Buyer".into(), country_code: "DE".into() },
    lines: vec![Line {
        description: "Service".into(),
        quantity: "2".parse::<Decimal>()?,
        unit_price: "12.3456".parse::<Decimal>()?,
        vat_rate: "19".parse::<Decimal>()?,
    }],
};
let report = calculate(&draft);
assert_eq!(report.totals.as_ref().map(|totals| totals.net_amount.as_str()), Some("24.69"));
# Ok(())
# }
```

The public types and tested arithmetic are suitable for multiple Craft applications;
format writers, validation packages, UI policy and CLI/MCP integration stay in each
application.