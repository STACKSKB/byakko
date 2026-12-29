//! Static lighting artwork. Each physical key samples the centre of its cap.
//! A PNG contains no key bindings, device paths, selector or reserved slots.
use super::{adapter::key_id, picture_adapter::picture_positions};
use byakko_core::editor::picture::Colors;
use png::{ColorType, Decoder, Encoder, Transformations};

pub const MAX_BYTES: usize = 20 * 1024 * 1024;
const WIDTH: f32 = 18.5;
const HEIGHT: f32 = 6.5;

pub fn decode(bytes: &[u8]) -> Result<Colors, String> {
    if bytes.len() > MAX_BYTES {
        return Err("Choose a PNG up to 20 MiB".into());
    }
    let mut decoder = Decoder::new(bytes);
    decoder.set_transformations(Transformations::normalize_to_color8());
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("Cannot read PNG. {e}"))?;
    let info = reader.info();
    if info.animation_control.is_some() {
        return Err("Choose a static PNG".into());
    }
    if u64::from(info.width) * u64::from(info.height) > 16_777_216 {
        return Err("Resize the PNG to at most 16 megapixels".into());
    }
    let mut data = vec![0; reader.output_buffer_size()];
    let image = reader
        .next_frame(&mut data)
        .map_err(|e| format!("Incomplete PNG. {e}"))?;
    let channels = image.color_type.samples();
    let mut colors = Colors::new();
    for (slot, key) in picture_positions() {
        let x = ((key.x + key.width / 2.) / WIDTH * image.width as f32) as usize;
        let y = ((key.y + 0.5) / HEIGHT * image.height as f32) as usize;
        let offset = y * image.line_size + x * channels;
        let (rgb, alpha) = match data[offset..offset + channels] {
            [l] => ([l; 3], 255),
            [l, a] => ([l; 3], a),
            [r, g, b] => ([r, g, b], 255),
            [r, g, b, a] => ([r, g, b], a),
            _ => return Err("Unsupported PNG color format".into()),
        };
        colors.insert(
            key_id(slot),
            rgb.map(|c| ((u16::from(c) * u16::from(alpha) + 127) / 255) as u8),
        );
    }
    Ok(colors)
}

pub fn encode(colors: &Colors) -> Result<Vec<u8>, String> {
    const SCALE: f32 = 20.;
    let width = (WIDTH * SCALE) as usize;
    let height = (HEIGHT * SCALE) as usize;
    let mut image = vec![0; width * height * 3];
    for (slot, key) in picture_positions() {
        let rgb = colors.get(&key_id(slot)).ok_or("Missing per-key color")?;
        let left = (key.x * SCALE) as usize;
        let right = ((key.x + key.width) * SCALE) as usize;
        let top = (key.y * SCALE) as usize;
        for y in top + 1..top + SCALE as usize - 1 {
            for x in left + 1..right - 1 {
                let pos = (y * width + x) * 3;
                image[pos..pos + 3].copy_from_slice(rgb);
            }
        }
    }
    let mut bytes = Vec::new();
    let mut encoder = Encoder::new(&mut bytes, width as u32, height as u32);
    encoder.set_color(ColorType::Rgb);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&image).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_survives_a_png_round_trip() {
        let mut colors: Colors = picture_positions()
            .map(|(slot, _)| (key_id(slot), [slot as u8, 255, 128]))
            .collect();
        assert_eq!(colors.len(), 87);
        assert_eq!(decode(&encode(&colors).unwrap()).unwrap(), colors);
        colors.pop_first();
        assert!(encode(&colors).is_err());
        assert!(decode(b"not a png").is_err());
    }

    #[test]
    fn alpha_is_composited_over_unlit_keys() {
        let mut bytes = Vec::new();
        let mut encoder = Encoder::new(&mut bytes, 1, 1);
        encoder.set_color(ColorType::Rgba);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[255, 0, 42, 128]).unwrap();
        writer.finish().unwrap();
        assert!(
            decode(&bytes)
                .unwrap()
                .values()
                .all(|rgb| *rgb == [128, 0, 21])
        );
    }
}
