//! PNG helpers for screenshots: encode raw pixels, crop, and downscale before
//! sending to a vision model (smaller images = lower latency and cost).

pub struct Image {
    pub width: u32,
    pub height: u32,
    /// RGBA8
    pub data: Vec<u8>,
}

pub fn decode(png_bytes: &[u8]) -> Result<Image, String> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(png_bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA);
    let mut reader = dec.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; reader.output_buffer_size().ok_or("image too large")?];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    buf.truncate(info.buffer_size());
    let (w, h) = (info.width, info.height);
    let data = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::GrayscaleAlpha => buf.chunks(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Rgb => buf.chunks(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|g| [*g, *g, *g, 255]).collect(),
        png::ColorType::Indexed => return Err("indexed PNG not expanded".into()),
    };
    Ok(Image { width: w, height: h, data })
}

pub fn encode(img: &Image) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, img.width, img.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        let mut w = enc.write_header().map_err(|e| e.to_string())?;
        w.write_image_data(&img.data).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// Crop to a fractional vertical band, e.g. (0.66, 1.0) = bottom third.
pub fn crop_band(img: &Image, top: f64, bottom: f64) -> Image {
    let y0 = ((img.height as f64) * top.clamp(0.0, 1.0)) as u32;
    let y1 = (((img.height as f64) * bottom.clamp(0.0, 1.0)) as u32).max(y0 + 1).min(img.height);
    let stride = img.width as usize * 4;
    let data = img.data[y0 as usize * stride..y1 as usize * stride].to_vec();
    Image { width: img.width, height: y1 - y0, data }
}

/// Nearest-neighbour downscale so the longest side is at most `max`.
pub fn downscale(img: &Image, max: u32) -> Image {
    let longest = img.width.max(img.height);
    if longest <= max {
        return Image { width: img.width, height: img.height, data: img.data.clone() };
    }
    let scale = max as f64 / longest as f64;
    let w = ((img.width as f64 * scale) as u32).max(1);
    let h = ((img.height as f64 * scale) as u32).max(1);
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let sy = ((y as f64 / scale) as u32).min(img.height - 1);
        for x in 0..w {
            let sx = ((x as f64 / scale) as u32).min(img.width - 1);
            let i = ((sy * img.width + sx) * 4) as usize;
            data.extend_from_slice(&img.data[i..i + 4]);
        }
    }
    Image { width: w, height: h, data }
}

/// Cheap perceptual hash (8x8 average) to skip OCR when a region is unchanged.
pub fn ahash(img: &Image) -> u64 {
    let small = downscale_exact(img, 8, 8);
    let lum: Vec<u32> = small.data.chunks(4).map(|p| (p[0] as u32 * 3 + p[1] as u32 * 6 + p[2] as u32) / 10).collect();
    let avg = lum.iter().sum::<u32>() / lum.len().max(1) as u32;
    lum.iter().enumerate().fold(0u64, |h, (i, l)| if *l > avg { h | (1 << i) } else { h })
}

fn downscale_exact(img: &Image, w: u32, h: u32) -> Image {
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let sx = (x * img.width / w).min(img.width.saturating_sub(1));
            let sy = (y * img.height / h).min(img.height.saturating_sub(1));
            let i = ((sy * img.width + sx) * 4) as usize;
            data.extend_from_slice(img.data.get(i..i + 4).unwrap_or(&[0, 0, 0, 0]));
        }
    }
    Image { width: w, height: h, data }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_crop_scale_hash() {
        let mut data = vec![];
        for y in 0..40u32 {
            for x in 0..100u32 {
                let v = if y >= 20 { 255 } else { 0 };
                data.extend_from_slice(&[v, (x * 2) as u8, 0, 255]);
            }
        }
        let img = Image { width: 100, height: 40, data };
        let png = encode(&img).unwrap();
        let back = decode(&png).unwrap();
        assert_eq!((back.width, back.height), (100, 40));
        assert_eq!(back.data, img.data);
        let band = crop_band(&back, 0.5, 1.0);
        assert_eq!(band.height, 20);
        assert_eq!(band.data[0], 255);
        let small = downscale(&back, 50);
        assert_eq!((small.width, small.height), (50, 20));
        assert_ne!(ahash(&img), ahash(&crop_band(&img, 0.0, 0.5)));
        assert_eq!(ahash(&img), ahash(&back));
    }
}
