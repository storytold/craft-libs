//! Synthetic PrintCapabilities and media options exercise the shared paper geometry.

use craft_ui::testing::trial;

use super::{WindowsPaper, margins_from_imageable_mm, reported_margins};
use crate::ticket::imageable_metrics;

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
