use craft_behavior::PixelSize;
use craft_texture::{Image, Limits, resample::ResizeFilter};
use craft_ui::{
    canvas::{PixelRect, RasterSource, ResizedRaster},
    primitives::Revision,
    testing::trial,
};
use egui::{Color32, ColorImage};
#[trial]
fn resized_detail_and_picking_use_the_same_pixels_after_a_fractional_change() {
    let image = Image::gray(4, 3, |x, y| (x + y * 4) as f32 / 11.0);
    let color = |p: [f32; 4]| Color32::from_gray((p[0] * 255.0).round() as u8);
    let make = |w, filter| ResizedRaster::new(&image, Revision::new(5), PixelSize::new(w, 8), filter, false, &Limits::default(), &color).unwrap();
    let view = make(13, ResizeFilter::AreaOrLinear);
    let again = make(13, ResizeFilter::AreaOrLinear);
    assert!(again.damage(view.revision()).unwrap().is_empty());
    assert!(make(12, ResizeFilter::AreaOrLinear).damage(view.revision()).is_none());
    assert!(make(13, ResizeFilter::Nearest).damage(view.revision()).is_none());
    let mut detail = ColorImage::filled([4, 2], Color32::BLACK);
    view.read(PixelRect::new(-1, 2, 7, 6), 2, &mut detail);
    assert_eq!(detail[(0, 0)], Color32::TRANSPARENT);
    assert_eq!(Some(detail[(2, 1)]), view.pixel(3, 4));
}
