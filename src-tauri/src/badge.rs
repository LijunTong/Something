// 任务栏叠加角标：一张 32×32 透明底的「红圆 + 白色数字」，交给窗口的 overlay 图标。
//
// 不用图片解码库，也不额外引 crate：用代码里的 3×5 点阵字体画数字，按 src-over 混到圆里。
// 托盘图标不叠角标（16~32px 上数字会糊成一团，认不出应用），未读数走 tooltip 与菜单。

use tauri::image::Image;

/// 3×5 点阵：每行用 3 个 bit 表示（bit2=左，bit1=中，bit0=右）。
const GLYPHS: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111], // 0
    [0b010, 0b110, 0b010, 0b010, 0b111], // 1
    [0b111, 0b001, 0b111, 0b100, 0b111], // 2
    [0b111, 0b001, 0b111, 0b001, 0b111], // 3
    [0b101, 0b101, 0b111, 0b001, 0b001], // 4
    [0b111, 0b100, 0b111, 0b001, 0b111], // 5
    [0b111, 0b100, 0b111, 0b101, 0b111], // 6
    [0b111, 0b001, 0b001, 0b010, 0b010], // 7
    [0b111, 0b101, 0b111, 0b101, 0b111], // 8
    [0b111, 0b101, 0b111, 0b001, 0b111], // 9
];
const PLUS: [u8; 5] = [0b000, 0b010, 0b111, 0b010, 0b000];

/// 角标样式：Windows 通知红。
const BADGE: [u8; 4] = [0xE5, 0x48, 0x4D, 0xFF];
const INK: [u8; 4] = [0xFF, 0xFF, 0xFF, 0xFF];

fn blend(dst: &mut [u8], idx: usize, src: [u8; 4]) {
    let sa = src[3] as u32;
    if sa == 0 {
        return;
    }
    for c in 0..3 {
        let d = dst[idx + c] as u32;
        let s = src[c] as u32;
        dst[idx + c] = ((s * sa + d * (255 - sa)) / 255) as u8;
    }
    let da = dst[idx + 3] as u32;
    dst[idx + 3] = (sa + da * (255 - sa) / 255) as u8;
}

fn glyphs(count: u32) -> Vec<&'static [u8; 5]> {
    let mut out: Vec<&'static [u8; 5]> = Vec::new();
    let mut digits: Vec<u8> = Vec::new();
    let mut n = count.min(99) as u8;
    loop {
        digits.push(n % 10);
        n /= 10;
        if n == 0 {
            break;
        }
    }
    digits.reverse();
    for d in digits {
        out.push(&GLYPHS[d as usize]);
    }
    if count > 99 {
        out.push(&PLUS);
    }
    out
}

/// 任务栏叠加角标：单独画一张 32×32 透明底的「红圆 + 白色数字」。
///
/// 托盘图标只能整张覆盖，任务栏 overlay 则是叠在应用图标右下角的小图，
/// 所以这里不复制应用图标，直接给一个透明底的纯角标。
pub fn overlay(count: u32) -> Option<Image<'static>> {
    if count == 0 {
        return None;
    }
    let size: usize = 32;
    let mut buf = vec![0u8; size * size * 4];
    let glyph_list = glyphs(count);
    let longest = glyph_list.len();
    // 圆直径占满整张图（留 1px 边给抗锯齿），数字最大可用宽度是直径的 ~80%
    let diameter = size - 2;
    let mut scale = (diameter / 7).max(2);
    while scale > 1 && (longest * 4 - 1) * scale + 2 > diameter - 4 {
        scale -= 1;
    }
    let text_w = (longest * 4 - 1) * scale;
    let text_h = 5 * scale;
    let cx = size as f32 / 2.0;
    let cy = size as f32 / 2.0;
    let r = diameter as f32 / 2.0;
    let r2 = (r - 0.4) * (r - 0.4);
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            if dx * dx + dy * dy <= r2 {
                blend(&mut buf, (y * size + x) * 4, BADGE);
            }
        }
    }
    let tx = (size as i32 - text_w as i32) / 2;
    let ty = (size as i32 - text_h as i32) / 2;
    for (gi, glyph) in glyph_list.iter().enumerate() {
        for (row, bits) in glyph.iter().enumerate() {
            for col in 0..3 {
                if bits & (1 << (2 - col)) == 0 {
                    continue;
                }
                for sy in 0..scale {
                    for sx in 0..scale {
                        let px = tx + (gi * 4 + col) as i32 * scale as i32 + sx as i32;
                        let py = ty + row as i32 * scale as i32 + sy as i32;
                        if px < 0 || py < 0 || px >= size as i32 || py >= size as i32 {
                            continue;
                        }
                        blend(&mut buf, (py as usize * size + px as usize) * 4, INK);
                    }
                }
            }
        }
    }
    Some(Image::new_owned(buf, size as u32, size as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_is_transparent_corner_and_red_center() {
        assert!(overlay(0).is_none());
        let img = overlay(5).expect("overlay");
        assert_eq!((img.width(), img.height()), (32, 32));
        let px = img.rgba();
        // 左上角在圆外：叠在任务栏上不能出现一块方块底
        assert_eq!(px[3], 0, "corner should be transparent");
        // 圆心会被数字盖住，取圆内、数字上方的点验证红底
        let red = ((4 * 32) + 16) * 4;
        assert!(px[red] > 180 && px[red + 1] < 120 && px[red + 2] < 120, "circle should be red");
        let whites = px
            .chunks(4)
            .filter(|p| p[0] > 230 && p[1] > 230 && p[2] > 230 && p[3] > 200)
            .count();
        assert!(whites > 10, "digits should be drawn, got {whites}");
    }

}
