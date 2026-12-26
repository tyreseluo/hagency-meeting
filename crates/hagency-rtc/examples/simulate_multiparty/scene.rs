//! Cameras and presentation rendered directly as colored macroblocks. No camera, font or native encoder required.
use hagency_rtc::{audio::SAMPLES, synthetic::encode_cavlc_i16x16_annex_b};
use std::f32::consts::TAU;

pub struct Colleague {
    pub name: &'static str,
    pub greeting: &'static str,
    initials: [char; 2],
    tint: [u8; 2],
    hz: f32,
}

pub const PEOPLE: [Colleague; 8] = [
    Colleague {
        name: "林晓晓 · 产品设计",
        greeting: "大家好，音视频画面很清晰！",
        initials: ['L', 'X'],
        tint: [130, 85],
        hz: 196.,
    },
    Colleague {
        name: "陈宇航 · 架构师",
        greeting: "我这边也连上了，声音很清楚。",
        initials: ['C', 'Y'],
        tint: [177, 138],
        hz: 147.,
    },
    Colleague {
        name: "Sarah Wu · 硬件工程",
        greeting: "Hi，大家好！我在实验室这边 👋",
        initials: ['S', 'W'],
        tint: [101, 179],
        hz: 220.,
    },
    Colleague {
        name: "周明 · 移动端",
        greeting: "手机端也到了，可以开始啦。",
        initials: ['Z', 'M'],
        tint: [169, 163],
        hz: 165.,
    },
    Colleague {
        name: "何安 · 测试",
        greeting: "大家好，我来跟一下今天的测试结果。",
        initials: ['H', 'A'],
        tint: [84, 144],
        hz: 185.,
    },
    Colleague {
        name: "Alex Li · 后端",
        greeting: "早些时候的日志我整理好了，待会一起看。",
        initials: ['A', 'L'],
        tint: [176, 102],
        hz: 131.,
    },
    Colleague {
        name: "杨宁 · 交互设计",
        greeting: "嗨，新版交互稿已经准备好了。",
        initials: ['Y', 'N'],
        tint: [104, 97],
        hz: 247.,
    },
    Colleague {
        name: "宋杰 · 运维",
        greeting: "大家好，服务监控一切正常 👍",
        initials: ['S', 'J'],
        tint: [135, 181],
        hz: 175.,
    },
];

// Each row is a five-bit mask, most significant pixel first.
fn glyph(c: char) -> [u8; 7] {
    match c {
        'A' => [14, 17, 17, 31, 17, 17, 17],
        'C' => [15, 16, 16, 16, 16, 16, 15],
        'E' => [31, 16, 16, 30, 16, 16, 31],
        'R' => [30, 17, 17, 30, 20, 18, 17],
        'H' => [17, 17, 17, 31, 17, 17, 17],
        'J' => [7, 2, 2, 2, 2, 18, 12],
        'L' => [16, 16, 16, 16, 16, 16, 31],
        'M' => [17, 27, 21, 21, 17, 17, 17],
        'N' => [17, 25, 25, 21, 19, 19, 17],
        'S' => [15, 16, 16, 14, 1, 1, 30],
        'W' => [17, 17, 17, 21, 21, 21, 10],
        'X' => [17, 17, 10, 4, 10, 17, 17],
        'Y' => [17, 17, 10, 4, 4, 4, 4],
        'Z' => [31, 1, 2, 4, 8, 16, 31],
        _ => unreachable!(),
    }
}

impl Colleague {
    pub fn frame(&self, frame: u64, speaking: bool) -> Vec<u8> {
        let phase = (frame % 120) as f32 * TAU / 120. + self.hz;
        let [cb, cr] = self.tint;
        let mut tiles = [[0; 3]; 220];
        for (i, tile) in tiles.iter_mut().enumerate() {
            let (x, y) = ((i % 20) as f32, (i / 20) as f32);
            let wave = (phase * 3. + x * 0.45 + y * 0.3).sin();
            let luma = 64. + 17. * wave + 2. * x;
            *tile = [luma as u8, cb, cr];
        }
        for (offset, letter) in [4, 11].into_iter().zip(self.initials) {
            draw_letter(&mut tiles, 20, offset, 2, letter);
        }
        // Symmetric animated meters and a running light along the bottom.
        for x in 0..3 {
            let pulse = (phase * 9. + x as f32 * 1.6).sin();
            let half = if speaking {
                (2. + pulse * 1.9) as usize
            } else {
                usize::from(pulse > 0.5)
            };
            for y in 5 - half..=5 + half {
                for col in [x, 19 - x] {
                    tiles[y * 20 + col] = if speaking {
                        [191, 98, 65]
                    } else {
                        [145, cb, cr]
                    };
                }
            }
        }
        for x in 0..20 {
            let age = (frame as usize / 2 + 20 - x) % 20;
            tiles[200 + x] = [180 - age as u8 * 7, cb, cr];
        }
        encode_cavlc_i16x16_annex_b(20, 11, &tiles, frame as u16).unwrap()
    }

    // One 20 ms mono block at 48 kHz. Fade both ends of each turn to zero.
    pub fn voice(&self, block: u64) -> [f32; SAMPLES] {
        std::array::from_fn(|i| {
            let t = (block as usize * SAMPLES + i) as f32 / 48000.;
            let fade = (t.min(2.5 - t) / 0.08).clamp(0., 1.);
            let envelope = 0.052 + 0.012 * (TAU * 3.2 * t).sin();
            let phase = TAU * self.hz * t;
            fade * envelope * (phase.sin() + 0.42 * (2. * phase).sin() + 0.2 * (3. * phase).sin())
        })
    }
}

fn draw_letter(tiles: &mut [[u8; 3]], width: usize, left: usize, top: usize, letter: char) {
    for (y, row) in glyph(letter).into_iter().enumerate() {
        for x in 0..5 {
            if row & (16 >> x) != 0 {
                tiles[(y + top) * width + left + x] = [235, 128, 128];
            }
        }
    }
}

// Constant YCbCr per tile is equivalent to a flat 16×16 NV12 block.
// Avoid allocating and resampling a 640×352 intermediate image.
pub fn dashboard(frame: u64) -> Vec<u8> {
    const BG: [u8; 3] = [36, 138, 123];
    const HEADER: [u8; 3] = [108, 143, 70];
    const PANEL: [u8; 3] = [55, 141, 123];
    const INK: [u8; 3] = [235, 128, 128];
    const COLORS: [[u8; 3]; 3] = [[182, 116, 61], [154, 172, 103], [191, 65, 160]];
    let mut tiles = [BG; 40 * 22];
    tiles[..40 * 9].fill(HEADER);
    for (i, c) in "SCREEN".chars().enumerate() {
        draw_letter(&mut tiles, 40, 2 + i * 6, 1, c);
    }
    let cursor = frame as usize % 36;
    for (i, color) in COLORS.into_iter().enumerate() {
        let left = 2 + 12 * i;
        for row in 10..19 {
            tiles[row * 40 + left..row * 40 + left + 11].fill(PANEL);
        }
        tiles[400 + left..400 + left + 11].fill(if cursor / 12 == i { INK } else { color });
        for bar in 0..5 {
            let phase = (frame % 64) as f32 * TAU / 64. + (bar + i * 2) as f32;
            let height = 1 + ((phase.sin() + 1.) * 2.5).round() as usize;
            for y in 0..height {
                tiles[(17 - y) * 40 + left + 1 + bar * 2] = color;
            }
        }
    }
    tiles[802..838].fill(PANEL);
    tiles[802..802 + cursor].fill(COLORS[cursor / 12]);
    tiles[802 + cursor] = INK;
    encode_cavlc_i16x16_annex_b(40, 22, &tiles, frame as u16).unwrap()
}
