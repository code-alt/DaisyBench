//! PNG files.

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use sim_devices::Frame;

/// A display's pixel in the picture of it, so that people and programs that
/// look at pictures can read small text.
const SCALE: usize = 6;

/// Writes a picture with four bytes per pixel: red, green, blue and opacity.
pub fn save_png(path: &Path, width: usize, height: usize, rgba: &[u8]) -> Result<(), String> {
    write(path, width, height, png::ColorType::Rgba, rgba)
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Writes what a display shows, enlarged.
pub fn save_display(path: &Path, frame: &Frame) -> Result<(), String> {
    let (width, height) = (SCALE * frame.width, SCALE * frame.height);
    let mut pixels = Vec::with_capacity(width * height);
    for y in 0..height {
        for x in 0..width {
            pixels.push(if frame.get(x / SCALE, y / SCALE) {
                255
            } else {
                0
            });
        }
    }
    write(path, width, height, png::ColorType::Grayscale, &pixels)
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

fn write(
    path: &Path,
    width: usize,
    height: usize,
    color: png::ColorType,
    data: &[u8],
) -> Result<(), png::EncodingError> {
    let file = BufWriter::new(File::create(path)?);
    let mut encoder = png::Encoder::new(file, width as u32, height as u32);
    encoder.set_color(color);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(data)?;
    writer.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_display_becomes_a_picture() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("screen.png");
        let frame = Frame {
            width: 2,
            height: 1,
            contrast: 255,
            pixels: vec![true, false],
        };
        save_display(&path, &frame).unwrap();
        let file = std::io::BufReader::new(File::open(&path).unwrap());
        let mut reader = png::Decoder::new(file).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!((info.width, info.height), (12, 6));
        assert_eq!((pixels[0], pixels[5], pixels[6]), (255, 255, 0));
        assert!(save_png(&folder.path().join("no/folder.png"), 1, 1, &[0; 4]).is_err());
    }
}
