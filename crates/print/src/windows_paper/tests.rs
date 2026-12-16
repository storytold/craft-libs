//! Synthetic PrintCapabilities and media options exercise the shared paper geometry.

use craft_ui::testing::trial;

use super::{WindowsPaper, margins_from_imageable_mm, reported_margins, ticket_landscape};
use crate::ticket::{imageable_metrics, verify_ticket};

fn paper(width: u32, height: u32, margins: Option<[f64; 4]>) -> WindowsPaper {
    WindowsPaper { key: String::new(), name: String::new(), width, height, margins }
}

#[trial]
fn the_driver_rectangle_keeps_four_asymmetric_margins() {
    let xml = r#"<f:PrintCapabilities xmlns:f="http://schemas.microsoft.com/windows/2003/08/printing/printschemaframework"
                        xmlns:k="http://schemas.microsoft.com/windows/2003/08/printing/printschemakeywords">
      <f:Property name="k:PageImageableSize">
        <f:Property name="k:ImageableSizeWidth"><f:Value> 210000 </f:Value></f:Property>
        <f:Property name="k:ImageableSizeHeight"><f:Value>297000</f:Value></f:Property>
        <f:Property name="k:ImageableArea">
          <f:Property name="k:OriginWidth"><f:Value>3400</f:Value></f:Property>
          <f:Property name="k:OriginHeight"><f:Value>3000</f:Value></f:Property>
          <f:Property name="k:ExtentWidth"><f:Value>200400</f:Value></f:Property>
          <f:Property name="k:ExtentHeight"><f:Value>289000</f:Value></f:Property>
        </f:Property>
      </f:Property>
    </f:PrintCapabilities>"#;
    let metrics = imageable_metrics(xml).unwrap();
    assert_eq!(reported_margins((210_000, 297_000), metrics.size, metrics.origin, metrics.extent), Some([3.4, 5.0, 6.2, 3.0]));
    assert!(reported_margins((297_000, 420_000), metrics.size, metrics.origin, metrics.extent).is_none());
}

#[trial]
fn an_empty_or_out_of_bounds_rectangle_gives_no_margins() {
    let size = (210_000, 297_000);
    assert_eq!(margins_from_imageable_mm(size, (0, 0), size), Some([0.0; 4]));
    assert!(margins_from_imageable_mm(size, (5_000, 0), size).is_none());
    assert!(margins_from_imageable_mm(size, (0, 0), (0, 4_000)).is_none());
}

#[trial]
fn options_with_the_same_size_share_the_widest_margin_on_each_edge() {
    let borderless = paper(210_000, 297_000, Some([0.0; 4]));
    let plain = paper(210_100, 297_000, Some([5.0, 4.0, 5.0, 3.0]));
    let wider_top = paper(210_000, 297_000, Some([3.0, 4.0, 3.0, 6.0]));
    let catalog = [borderless.clone(), plain, wider_top];
    assert_eq!(borderless.conservative_margins(&catalog), [5.0, 4.0, 5.0, 6.0]);
}

#[trial]
fn unknown_margins_cannot_make_a_size_look_borderless() {
    let borderless = paper(210_000, 297_000, Some([0.0; 4]));
    let unknown = paper(210_000, 297_000, None);
    let another_size = paper(297_000, 420_000, Some([3.2, 3.2, 3.2, 10.0]));
    let catalog = [borderless.clone(), unknown, another_size];
    let margins = borderless.conservative_margins(&catalog);
    assert!(margins.iter().all(|edge| *edge > 0.0));
    assert_eq!(margins[3], 10.0);
}

#[trial]
fn rotated_options_cannot_overstate_either_edge_of_the_catalog_papers() {
    let portrait = paper(210_000, 297_000, Some([1.0, 2.0, 3.0, 4.0]));
    let landscape = paper(297_000, 210_000, Some([5.0, 6.0, 7.0, 8.0]));
    let catalog = [portrait.clone(), landscape];
    assert_eq!(portrait.conservative_margins(&catalog), [8.0, 7.0, 8.0, 7.0]);
    assert_eq!(reported_margins((210_000, 297_000), (297_000, 210_000), (5_000, 8_000), (285_000, 196_000)), Some([8.0, 7.0, 8.0, 7.0]));
}

#[trial]
fn exact_form_margins_need_confirmed_output_axes_and_preserve_rounding() {
    let letter = (215900, 279400);
    let measured = (215800, 279500);
    let origin = (1000, 2000);
    let extent = (210000, 270000);
    assert_eq!(super::exact_margins(letter, measured, origin, extent), Some([1.0, 7.5, 4.8, 2.0]));
    assert_eq!(super::exact_margins((letter.1, letter.0), measured, origin, extent), None);
    assert_eq!(super::exact_margins(letter, measured, (0, 0), measured), Some([0.0; 4]));
}

#[trial]
fn a_wide_sheet_on_label_stock_listed_wide_asks_for_portrait() {
    // 50 x 30 mm label stock as a label printer's driver lists it, wider than tall.
    let label = Some((50_000, 30_000));
    let (wide, tall) = ((141.73, 85.04), (85.04, 141.73));
    assert!(!ticket_landscape(wide, true, label), "a 50 x 30 mm page prints on it as listed");
    assert!(ticket_landscape(tall, false, label), "a 30 x 50 mm page is turned onto it");
    // Paper listed portrait, as nearly all are: the sheet's shape decides, as before.
    let letter = Some((215_900, 279_400));
    assert!(ticket_landscape((792.0, 612.0), true, letter));
    assert!(!ticket_landscape((612.0, 792.0), false, letter));
    // A side the driver doesn't report, no paper, or a square one: the sheet's shape decides.
    for listed in [None, Some((50_000, 0)), Some((0, 30_000)), Some((50_000, 49_900))] {
        assert!(ticket_landscape(wide, true, listed));
        assert!(!ticket_landscape(tall, false, listed));
    }
    // A square sheet on paper listed a little wide is not turned.
    let square = (113.39, 113.39);
    assert!(!ticket_landscape(square, false, Some((40_300, 40_000))));
}

/// The orientation asked for is the one a label driver keeps: a driver that holds a wide label
/// Portrait answers with this ticket, which passes the job's check only when Portrait was asked.
#[trial]
fn the_label_drivers_ticket_keeps_the_orientation_asked_for() {
    let validated = r#"<psf:PrintTicket xmlns:psf="http://schemas.microsoft.com/windows/2003/08/printing/printschemaframework" xmlns:psk="http://schemas.microsoft.com/windows/2003/08/printing/printschemakeywords" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:xsd="http://www.w3.org/2001/XMLSchema" version="1"><psf:Feature name="psk:PageMediaSize"><psf:Option name="psk:CustomMediaSize"><psf:ScoredProperty name="psk:MediaSizeWidth"><psf:Value xsi:type="xsd:integer">50000</psf:Value></psf:ScoredProperty><psf:ScoredProperty name="psk:MediaSizeHeight"><psf:Value xsi:type="xsd:integer">30000</psf:Value></psf:ScoredProperty></psf:Option></psf:Feature><psf:Feature name="psk:PageOrientation"><psf:Option name="psk:Portrait"/></psf:Feature></psf:PrintTicket>"#;
    let label = (50_000, 30_000);
    let asked = ticket_landscape((141.73, 85.04), true, Some(label));
    assert_eq!(verify_ticket(validated, Some(label), asked), Ok(label));
    assert!(verify_ticket(validated, Some(label), true).is_err(), "Landscape asked, Portrait kept: refused");
}
