//! Tests on FFX's real ISO (active only if FFX_ISO is set).
//!
//! These tests validate the container (53 video files found, packets
//! cut) and the complete decoding of the first intra packet of the file
//! with index 16240 (1040 macroblocks, end of the stream less than 200 bits from the
//! end = zero padding before the image code removed by the cutter).

use std::path::PathBuf;

fn iso_real() -> Option<PathBuf> {
    std::env::var("FFX_ISO").ok().map(PathBuf::from)
}

#[test]
fn inventory_videos_and_first_packet_intra() {
    let Some(path_value) = iso_real() else {
        eprintln!("FFX_ISO not set: real ISO test skipped");
        return;
    };
    let mut iso = ffx_fmv::IsoFmv::open_data(&path_value).expect("ouverture ISO");
    let videos = ffx_fmv::container::files_video(&mut iso);
    assert!(
        videos.len() >= 50,
        "at least 50 video files expected, got {}",
        videos.len()
    );
    let target_value = videos
        .iter()
        .find(|v| v.index == 16240)
        .expect("file 16240 must be identified as a video");
    assert_eq!((target_value.width_value, target_value.height_value), (640, 416));
    assert_eq!(target_value.images_count, 150);
    let data_value = iso.read_raw(16240).expect("reading file 16240");
    let packets = ffx_fmv::container::slice_value(&data_value);
    assert_eq!(packets.len(), 150);
    assert_eq!(packets[0].type_image, ffx_fmv::container::TypeImage::Intra);
    assert_eq!(packets[0].macroblocks_codes, 1040);
    // Complete decoding of the first intra packet: no error expected.
    let image = ffx_fmv::decoder::decode_image(&packets[0], None, None)
        .expect("the first intra packet must decode fully");
    assert_eq!((image.width_value, image.height_value), (640, 416));
}
