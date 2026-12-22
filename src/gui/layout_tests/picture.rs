//! 檔案畫面裡的圖片：整張看得到、不放大；PDF 的一頁撐滿寬度。

use i_slint_backend_testing::ElementHandle;
use slint::{ComponentHandle as _, Image, Rgba8Pixel, SharedPixelBuffer};

use super::window;
use crate::gui::ui::{AppWindow, Inspector};

fn show(window: &AppWindow, width: u32, height: u32, page: bool) -> (f32, f32) {
    let inspector = window.global::<Inspector<'_>>();
    inspector.set_view_image(Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::new(width, height)));
    inspector.set_view_picture(true);
    inspector.set_view_page(page);
    window.set_page(2);
    let found = ElementHandle::find_by_element_id(window, "PictureView::picture").next().unwrap().size();
    (found.width, found.height)
}

#[test]
fn a_picture_fits_and_a_page_fills_the_width() {
    let window = window();
    assert_eq!(show(&window, 30, 20, false), (30.0, 20.0));
    let room = ElementHandle::find_by_element_type_name(&window, "PictureView").next().unwrap().size();
    for (width, height) in [(4000, 100), (100, 4000), (3000, 3000)] {
        let (wide, tall) = show(&window, width, height, false);
        assert!(wide <= room.width && tall <= room.height, "{width}×{height} is {wide}×{tall} in {room:?}");
        assert!(wide > 0.0 && tall > 0.0);
    }
    let (wide, tall) = show(&window, 1000, 4000, true);
    assert!(wide > room.width * 0.9 && tall > room.height, "a page is {wide}×{tall} in {room:?}");
}
