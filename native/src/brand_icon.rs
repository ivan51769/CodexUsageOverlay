//! 液态玻璃品牌 Logo 与多分辨率图标纯 Rust 渲染器。
//!
//! 本模块无 Win32 依赖，既供运行期在主胶囊、下载中心和设置弹窗顶栏实时绘制高清晰度
//! 矢量抗锯齿 Logo，也由 `build.rs` 复用以生成多尺寸 `.ico`（16~256px）并内嵌到 EXE 资源中。

/// 在 32bpp 预乘或直通 BGRA 缓冲区中渲染液态玻璃品牌图标。
/// 返回长度为 `size * size` 的 BGRA (`0xAARRGGBB`) 像素数组（直通 alpha，便于编码 ICO 或混合）。
pub fn render_logo_bgra(size: u32) -> Vec<u32> {
    let s = size.max(1) as usize;
    let mut pixels = vec![0u32; s * s];
    // 16~128px 采用 4x4 超采样保证小尺寸刀刻锐利，256px 采用 2x2 兼顾构建速度
    let samples: usize = if size <= 128 { 4 } else { 2 };
    let inv_samples = 1.0 / (samples * samples) as f32;
    let inv_size = 1.0 / s as f32;
    let px = 2.0 * inv_size; // 1 物理像素对应的归一化宽度

    for y in 0..s {
        for x in 0..s {
            let mut ar = 0.0f32;
            let mut ag = 0.0f32;
            let mut ab = 0.0f32;
            let mut aa = 0.0f32;

            for sy in 0..samples {
                for sx in 0..samples {
                    let u = ((x as f32 + (sx as f32 + 0.5) / samples as f32) * inv_size) * 2.0 - 1.0;
                    let v = ((y as f32 + (sy as f32 + 0.5) / samples as f32) * inv_size) * 2.0 - 1.0;
                    let (r, g, b, a) = sample_logo(u, v, size, px);
                    ar += r * a;
                    ag += g * a;
                    ab += b * a;
                    aa += a;
                }
            }

            aa *= inv_samples;
            if aa > 0.004 {
                let r = (ar * inv_samples / aa).clamp(0.0, 1.0);
                let g = (ag * inv_samples / aa).clamp(0.0, 1.0);
                let b = (ab * inv_samples / aa).clamp(0.0, 1.0);
                let a = aa.clamp(0.0, 1.0);
                pixels[y * s + x] = ((a * 255.0).round() as u32) << 24
                    | ((r * 255.0).round() as u32) << 16
                    | ((g * 255.0).round() as u32) << 8
                    | ((b * 255.0).round() as u32);
            }
        }
    }
    pixels
}

/// 在归一化坐标 `u, v in [-1, 1]` 处按目标尺寸动态锐化采样蓝宝石液态玻璃图标。
fn sample_logo(u: f32, v: f32, size: u32, px: f32) -> (f32, f32, f32, f32) {
    // 1. 紧凑圆角方盾（小尺寸略微撑满画布，减少四周无用留白）
    let half = if size <= 24 { 0.92f32 } else { 0.89f32 };
    let radius = if size <= 24 { 0.24f32 } else { 0.27f32 };
    let edge_aa = (0.55 * px).clamp(0.003, 0.045);
    let sd = sd_rounded_box(u, v, half, half, radius);
    if sd > edge_aa {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let body_alpha = smoothstep(edge_aa, -edge_aa, sd);

    // 2. 深海蓝宝石玻璃基底渐变（深邃高对比，浅/深双底均稳重立得住）
    let diag = ((u * 0.35 + v * 0.65) + 0.85).clamp(0.0, 1.7) / 1.7;
    let (mut r, mut g, mut b) = if diag < 0.48 {
        let t = diag / 0.48;
        lerp3((0.16, 0.36, 0.66), (0.08, 0.19, 0.40), t)
    } else {
        let t = (diag - 0.48) / 0.52;
        lerp3((0.08, 0.19, 0.40), (0.04, 0.09, 0.22), t)
    };

    // 克制内层蓝宝石极光微辉（右中青蓝 + 左上冷光）
    let glow_cool = (-((u + 0.32).powi(2) + (v + 0.42).powi(2)) * 2.6).exp();
    let glow_cyan = (-((u - 0.38).powi(2) + (v - 0.28).powi(2)) * 3.0).exp();
    r = (r + glow_cool * 0.08 + glow_cyan * 0.04).clamp(0.0, 1.0);
    g = (g + glow_cool * 0.16 + glow_cyan * 0.14).clamp(0.0, 1.0);
    b = (b + glow_cool * 0.22 + glow_cyan * 0.20).clamp(0.0, 1.0);

    // 3. 顶部曲面弯月玻璃釉光（仅占上部 38%，不发白雾）
    let edge_dist = (-sd).max(0.0);
    if v < 0.05 {
        let crescent_d = ((u + 0.08) * 0.85).powi(2) + ((v + 0.62) * 1.75).powi(2);
        let crescent = smoothstep(0.42, 0.05, crescent_d) * smoothstep(0.05, -0.55, v);
        let (nr, ng, nb) = lerp3((r, g, b), (0.94, 0.98, 1.0), crescent * 0.32);
        r = nr;
        g = ng;
        b = nb;
    }

    // 4. 刀刻 1px 镜面棱镜边（按真实像素宽度锁定，杜绝边缘发糊）
    let rim_w = (1.15 * px).max(0.042);
    let outer_rim = smoothstep(rim_w, 0.0, edge_dist);
    let light_dir = (-u * 0.55 - v * 0.83).clamp(-1.0, 1.0);
    if outer_rim > 0.001 {
        if light_dir > 0.0 {
            let hi = outer_rim * (0.35 + 0.60 * light_dir);
            let (nr, ng, nb) = lerp3((r, g, b), (0.96, 0.99, 1.0), hi.clamp(0.0, 0.92));
            r = nr;
            g = ng;
            b = nb;
        } else {
            let lo = outer_rim * (0.20 + 0.45 * (-light_dir));
            let (nr, ng, nb) = lerp3((r, g, b), (0.38, 0.76, 0.98), lo.clamp(0.0, 0.68));
            r = nr;
            g = ng;
            b = nb;
        }
    }

    // 5. 刀刻锐边核心符号：C 型高对比能量环 + 冰白中心星芒 + 亮琥珀能量核
    let sym_aa = (0.55 * px).clamp(0.004, 0.036);
    let ring_radius = 0.46f32;
    let ring_half_w = if size <= 24 { 0.125f32 } else if size <= 32 { 0.112f32 } else { 0.102f32 };
    let dist = (u * u + v * v).sqrt();
    let angle = v.atan2(u);
    let in_gap = angle > 0.32 && angle < 1.32;
    let ring_sd = if !in_gap {
        (dist - ring_radius).abs() - ring_half_w
    } else {
        let cap1 = ((u - ring_radius * 0.32f32.cos()).powi(2)
            + (v - ring_radius * 0.32f32.sin()).powi(2))
        .sqrt()
            - ring_half_w;
        let cap2 = ((u - ring_radius * 1.32f32.cos()).powi(2)
            + (v - ring_radius * 1.32f32.sin()).powi(2))
        .sqrt()
            - ring_half_w;
        cap1.min(cap2)
    };
    let ring_alpha = smoothstep(sym_aa, -sym_aa, ring_sd);

    // 仅大尺寸加极克制底影，16-24px 不加投影防止发脏
    if size > 24 {
        let su = u - 0.02;
        let sv = v - 0.035;
        let s_dist = (su * su + sv * sv).sqrt();
        let s_angle = sv.atan2(su);
        let s_gap = s_angle > 0.32 && s_angle < 1.32;
        let s_sd = if !s_gap {
            (s_dist - ring_radius).abs() - ring_half_w
        } else {
            let c1 = ((su - ring_radius * 0.32f32.cos()).powi(2)
                + (sv - ring_radius * 0.32f32.sin()).powi(2))
            .sqrt()
                - ring_half_w;
            let c2 = ((su - ring_radius * 1.32f32.cos()).powi(2)
                + (sv - ring_radius * 1.32f32.sin()).powi(2))
            .sqrt()
                - ring_half_w;
            c1.min(c2)
        };
        let sh = smoothstep(0.06, -0.01, s_sd) * 0.28;
        r *= 1.0 - sh;
        g *= 1.0 - sh;
        b *= 1.0 - sh * 0.8;
    }

    if ring_alpha > 0.001 {
        let grad = ((-v + 0.55) * 0.6).clamp(0.0, 1.0);
        let col = lerp3((0.84, 0.94, 1.0), (1.0, 1.0, 1.0), grad);
        let (nr, ng, nb) = lerp3((r, g, b), col, ring_alpha);
        r = nr;
        g = ng;
        b = nb;
    }

    // 中心锐利冰白星芒
    let star_r = if size <= 24 { 0.24f32 } else { 0.22f32 };
    let star_sd = (u.abs().powf(0.65) + v.abs().powf(0.65)).powf(1.0 / 0.65) - star_r;
    let star_alpha = smoothstep(sym_aa, -sym_aa, star_sd);
    if star_alpha > 0.001 {
        let (nr, ng, nb) = lerp3((r, g, b), (1.0, 1.0, 1.0), star_alpha);
        r = nr;
        g = ng;
        b = nb;
    }

    // 右下角缺口处一枚高对比亮琥珀橘光点（呼应品牌活力，16px 也一眼可见）
    let dot_x = ring_radius * 0.82f32.cos();
    let dot_y = ring_radius * 0.82f32.sin();
    let dot_r = if size <= 24 { 0.118f32 } else { 0.105f32 };
    let dot_sd = ((u - dot_x).powi(2) + (v - dot_y).powi(2)).sqrt() - dot_r;
    let dot_alpha = smoothstep(sym_aa, -sym_aa, dot_sd);
    if dot_alpha > 0.001 {
        let (nr, ng, nb) = lerp3((r, g, b), (0.98, 0.55, 0.16), dot_alpha);
        r = nr;
        g = ng;
        b = nb;
    }

    (r, g, b, body_alpha)
}

fn sd_rounded_box(px: f32, py: f32, bx: f32, by: f32, r: f32) -> f32 {
    let qx = px.abs() - (bx - r);
    let qy = py.abs() - (by - r);
    let out = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    out + inside - r
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp3(a: (f32, f32, f32), b: (f32, f32, f32), t: f32) -> (f32, f32, f32) {
    let t = t.clamp(0.0, 1.0);
    (
        a.0 + (b.0 - a.0) * t,
        a.1 + (b.1 - a.1) * t,
        a.2 + (b.2 - a.2) * t,
    )
}

/// 将多分辨率（16/24/32/48/64/128/256px）液态玻璃图标编码为标准 Windows `.ico` 字节流。
/// 所有尺寸均采用标准 32bpp DIB（含 AND 掩码），兼容所有 Windows 壳层、任务栏与快捷方式。
#[allow(dead_code)]
pub fn encode_multi_size_ico() -> Vec<u8> {
    const SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];
    let mut images = Vec::with_capacity(SIZES.len());
    for &size in &SIZES {
        let pixels = render_logo_bgra(size);
        images.push((size, encode_ico_dib(size, &pixels)));
    }

    let count = images.len() as u16;
    let mut out = Vec::new();
    // ICONDIR 头部（6 字节）
    out.extend_from_slice(&0u16.to_le_bytes()); // Reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // Type = 1 (ICO)
    out.extend_from_slice(&count.to_le_bytes());

    // 计算数据起始偏移
    let mut offset = 6u32 + 16u32 * u32::from(count);
    for (size, data) in &images {
        let dim = if *size >= 256 { 0u8 } else { *size as u8 };
        out.push(dim); // bWidth
        out.push(dim); // bHeight
        out.push(0); // bColorCount
        out.push(0); // bReserved
        out.extend_from_slice(&1u16.to_le_bytes()); // wPlanes
        out.extend_from_slice(&32u16.to_le_bytes()); // wBitCount
        out.extend_from_slice(&(data.len() as u32).to_le_bytes()); // dwBytesInRes
        out.extend_from_slice(&offset.to_le_bytes()); // dwImageOffset
        offset += data.len() as u32;
    }

    for (_, data) in images {
        out.extend_from_slice(&data);
    }
    out
}

#[allow(dead_code)]
fn encode_ico_dib(size: u32, pixels: &[u32]) -> Vec<u8> {
    let s = size as usize;
    let and_row_bytes = s.div_ceil(32) * 4;
    let xor_bytes = s * s * 4;
    let and_bytes = and_row_bytes * s;
    let mut buf = Vec::with_capacity(40 + xor_bytes + and_bytes);

    // BITMAPINFOHEADER（ICO 中 biHeight 必须为实际高度的 2 倍）
    buf.extend_from_slice(&40u32.to_le_bytes()); // biSize
    buf.extend_from_slice(&(size as i32).to_le_bytes()); // biWidth
    buf.extend_from_slice(&((size * 2) as i32).to_le_bytes()); // biHeight
    buf.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    buf.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    buf.extend_from_slice(&0u32.to_le_bytes()); // biCompression (BI_RGB)
    buf.extend_from_slice(&((xor_bytes + and_bytes) as u32).to_le_bytes()); // biSizeImage
    buf.extend_from_slice(&0i32.to_le_bytes()); // biXPelsPerMeter
    buf.extend_from_slice(&0i32.to_le_bytes()); // biYPelsPerMeter
    buf.extend_from_slice(&0u32.to_le_bytes()); // biClrUsed
    buf.extend_from_slice(&0u32.to_le_bytes()); // biClrImportant

    // XOR 位图（自底向上，BGRA 字节序）
    for y in (0..s).rev() {
        for x in 0..s {
            let argb = pixels[y * s + x];
            buf.push((argb & 0xff) as u8);
            buf.push(((argb >> 8) & 0xff) as u8);
            buf.push(((argb >> 16) & 0xff) as u8);
            buf.push(((argb >> 24) & 0xff) as u8);
        }
    }

    // AND 掩码（自底向上，alpha == 0 时置 1）
    for y in (0..s).rev() {
        let mut row = vec![0u8; and_row_bytes];
        for x in 0..s {
            let a = (pixels[y * s + x] >> 24) & 0xff;
            if a < 16 {
                row[x / 8] |= 0x80 >> (x % 8);
            }
        }
        buf.extend_from_slice(&row);
    }
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_valid_multi_resolution_ico_with_seven_entries() {
        let ico = encode_multi_size_ico();
        assert!(ico.len() > 200_000, "ICO 应包含 7 档 32bpp 图像数据");
        assert_eq!(&ico[0..4], &[0, 0, 1, 0]);
        assert_eq!(u16::from_le_bytes([ico[4], ico[5]]), 7);
        // 核验 16px、32px、256px（0 表示 256）尺寸表项
        assert_eq!(ico[6], 16);
        assert_eq!(ico[6 + 16 * 2], 32);
        assert_eq!(ico[6 + 16 * 6], 0);
    }

    #[test]
    fn rendered_logo_has_transparent_corners_and_bright_center_star() {
        let px = render_logo_bgra(32);
        assert_eq!(px[0] >> 24, 0, "四角应保持透明");
        let center = px[16 * 32 + 16];
        assert!((center >> 24) > 240, "中心应完全不透明");
        let r = (center >> 16) & 0xff;
        let g = (center >> 8) & 0xff;
        let b = center & 0xff;
        assert!(r > 230 && g > 235 && b > 240, "中心星芒应为高亮度冰白色");
    }
}
