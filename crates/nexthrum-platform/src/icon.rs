//! Programmatically drawn tray/status-bar icon.
//!
//! Keeping the artwork in code avoids shipping a binary asset in the platform
//! crate and lets macOS render it as a template image (monochrome mask) while
//! Windows gets a colored bell with an unread badge.

pub(crate) const ICON_SIZE: u32 = 32;

/// RGBA pixels for the base icon. `template` produces a black mask suitable
/// for `tray_icon::Icon` template rendering on macOS.
pub(crate) fn base_icon_rgba(template: bool) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((ICON_SIZE * ICON_SIZE * 4) as usize);
    let color = if template {
        [0u8, 0, 0]
    } else {
        [0u8, 113, 227]
    };
    let samples = 4u32;
    for y in 0..ICON_SIZE {
        for x in 0..ICON_SIZE {
            let mut hits = 0u32;
            for sy in 0..samples {
                for sx in 0..samples {
                    let px = x as f32 + (sx as f32 + 0.5) / samples as f32;
                    let py = y as f32 + (sy as f32 + 0.5) / samples as f32;
                    if bell_contains(px, py) {
                        hits += 1;
                    }
                }
            }
            let alpha = ((hits * 255) / (samples * samples)) as u8;
            pixels.extend_from_slice(&[color[0], color[1], color[2], alpha]);
        }
    }
    pixels
}

/// Rasterized bell shape in a 32x32 logical grid.
fn bell_contains(x: f32, y: f32) -> bool {
    let cx = 16.0;
    // Top loop / knob.
    if (x - cx).powi(2) + (y - 5.0).powi(2) <= 2.2f32.powi(2) {
        return true;
    }
    // Dome.
    if (4.5..=16.0).contains(&y) {
        let dx = (x - cx) / 8.4;
        let dy = (y - 13.0) / 9.0;
        if dx * dx + dy * dy <= 1.0 {
            return true;
        }
    }
    // Flared body.
    if (13.0..=22.5).contains(&y) {
        let t = (y - 13.0) / 9.5;
        let half_width = 6.8 + t * 3.4;
        if (x - cx).abs() <= half_width {
            return true;
        }
    }
    // Rim.
    if (21.5..=24.0).contains(&y) && (4.8..=27.2).contains(&x) {
        return true;
    }
    // Clapper.
    if (x - cx).powi(2) + (y - 27.2).powi(2) <= 2.3f32.powi(2) {
        return true;
    }
    false
}

/// Paint the unread dot in the top-right corner of an RGBA buffer.
pub(crate) fn draw_badge_rgba(pixels: &mut [u8], width: u32, height: u32) {
    if pixels.len() < (width * height * 4) as usize || width == 0 || height == 0 {
        return;
    }
    let radius = (width as i32 / 6).max(3);
    let center_x = width as i32 - radius - 2;
    let center_y = radius + 2;
    let border = 1;
    for y in (center_y - radius - border)..=(center_y + radius + border) {
        for x in (center_x - radius - border)..=(center_x + radius + border) {
            if x < 0 || y < 0 || x >= width as i32 || y >= height as i32 {
                continue;
            }
            let distance = ((x - center_x).pow(2) + (y - center_y).pow(2)) as f64;
            let inner = ((radius as f64) - 0.5).powi(2);
            let outer = ((radius + border) as f64 + 0.5).powi(2);
            let offset = ((y as u32 * width + x as u32) * 4) as usize;
            if distance <= inner {
                pixels[offset..offset + 4].copy_from_slice(&[239, 68, 68, 255]);
            } else if distance <= outer {
                pixels[offset..offset + 4].copy_from_slice(&[255, 255, 255, 220]);
            }
        }
    }
}

/// RGBA pixels for the icon shown in the tray. The badge is only painted on
/// non-template (Windows) icons; macOS conveys the count through the status
/// item title instead.
pub(crate) fn tray_icon_rgba(template: bool, unread: bool) -> Vec<u8> {
    let mut pixels = base_icon_rgba(template);
    if unread && !template {
        draw_badge_rgba(&mut pixels, ICON_SIZE, ICON_SIZE);
    }
    pixels
}

pub(crate) fn tray_icon(template: bool, unread: bool) -> Result<tray_icon::Icon, String> {
    tray_icon::Icon::from_rgba(tray_icon_rgba(template, unread), ICON_SIZE, ICON_SIZE)
        .map_err(|error| format!("could not create tray icon: {error}"))
}

#[cfg(test)]
mod tests {
    use super::{base_icon_rgba, draw_badge_rgba, tray_icon_rgba, ICON_SIZE};

    fn pixel(pixels: &[u8], x: u32, y: u32) -> [u8; 4] {
        let offset = ((y * ICON_SIZE + x) * 4) as usize;
        [
            pixels[offset],
            pixels[offset + 1],
            pixels[offset + 2],
            pixels[offset + 3],
        ]
    }

    #[test]
    fn base_icon_has_a_visible_center_and_transparent_corners() {
        let pixels = base_icon_rgba(false);
        assert_eq!(pixels.len(), (ICON_SIZE * ICON_SIZE * 4) as usize);
        assert_eq!(pixel(&pixels, 0, 0)[3], 0);
        assert_eq!(pixel(&pixels, 31, 31)[3], 0);
        assert!(pixel(&pixels, 16, 16)[3] > 200);
        assert!(pixel(&pixels, 16, 18)[3] > 100);
    }

    #[test]
    fn template_icon_is_monochrome() {
        let pixels = base_icon_rgba(true);
        for offset in (0..pixels.len()).step_by(4) {
            assert_eq!(pixels[offset], 0);
            assert_eq!(pixels[offset + 1], 0);
            assert_eq!(pixels[offset + 2], 0);
        }
    }

    #[test]
    fn badge_paints_top_right_only_and_uses_red() {
        let mut pixels = vec![0u8; (ICON_SIZE * ICON_SIZE * 4) as usize];
        draw_badge_rgba(&mut pixels, ICON_SIZE, ICON_SIZE);
        let corner = pixel(&pixels, 27, 5);
        assert!(corner[3] > 0);
        assert!(corner[0] > corner[1], "expected a reddish badge pixel");
        assert_eq!(pixel(&pixels, 4, 28)[3], 0);

        let without = tray_icon_rgba(false, false);
        let with = tray_icon_rgba(false, true);
        assert_ne!(pixel(&without, 27, 5)[..], pixel(&with, 27, 5)[..]);
        assert_eq!(pixel(&without, 4, 28)[..], pixel(&with, 4, 28)[..]);
    }

    #[test]
    fn template_icon_ignores_unread_badge() {
        assert_eq!(
            tray_icon_rgba(true, false),
            tray_icon_rgba(true, true),
            "template icons rely on the title for unread state"
        );
    }
}
