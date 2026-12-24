//! Surfaces for the outside of buildings: cladding, roofs, metals, paving.
use super::*;

/// Scales with round lower ends, each row over the joints of the one below.
/// Gives the scale and its height.
fn fishscale(t: &Tile, p: Vec2, width: f32, lap: f32, seed: u32) -> (Block, f32) {
    let n = t.cells(Vec2::new(width, width * 0.5));
    let size = t.size / n.as_vec2();
    let r = size.x * 0.5;
    let row = (p.y / size.y).floor() as i32;
    let mut best = None;
    // The upper row lies on top wherever it reaches.
    for k in [row, row - 1] {
        let shift = if k.rem_euclid(2) == 0 { 0.0 } else { 0.5 };
        let i = (p.x / size.x - shift).floor();
        let at = Vec2::new(
            p.x - (i + shift + 0.5) * size.x,
            p.y - k as f32 * size.y - r,
        );
        let edge = if at.y < 0.0 {
            r - at.length()
        } else {
            r - at.x.abs()
        };
        if edge > 0.0 || k < row {
            let id = IVec2::new((i as i32).rem_euclid(n.x), k.rem_euclid(n.y));
            best = Some((id, at, edge.max(0.0)));
            break;
        }
    }
    let (id, at, edge) = best.unwrap_or_default();
    let b = Block {
        id,
        at,
        half: Vec2::splat(r),
    };
    let up = ((at.y + r) / (2.0 * r)).clamp(0.0, 1.0);
    let lip = smooth(0.0, 0.004, edge);
    let h = lap * (1.0 - up * 0.8) * (0.25 + 0.75 * lip) + b.lean(lap * 0.3, seed);
    (b, h)
}

pub(super) fn fishscale_copper(t: &Tile, p: Vec2) -> Spot {
    let (b, h) = fishscale(t, p, 0.16, 0.0045, 500);
    let q = p + Vec2::new(b.rand(503), b.rand(504)) * t.size;
    let edge = 1.0 - (b.at.length() / b.half.x).min(1.0);
    let runs = t.fbm(p, Vec2::new(0.05, 0.7), 4, 505);
    let patina = smooth(
        0.05,
        0.75,
        t.cloud(p, 0.5, 5, 506) * 0.7 + runs * 0.45 + b.rand(507) * 0.35 + (0.25 - edge) * 0.35,
    );
    let copper = among(
        &[rgb(96, 58, 40), rgb(140, 84, 54), rgb(168, 104, 68)],
        b.rand(508) * 0.8 + t.cloud(q, 0.08, 3, 509) * 0.25 + 0.1,
    );
    let green = among(
        &[rgb(84, 124, 108), rgb(118, 160, 142), rgb(148, 184, 166)],
        0.5 + t.cloud(q, 0.04, 4, 510) * 0.5,
    );
    Spot {
        height: h + t.cloud(q, 0.09, 2, 511) * 0.0005,
        color: copper.lerp(green, patina * 0.85),
        rough: 0.36 + patina * 0.44,
    }
}

pub(super) fn fishscale_slate(t: &Tile, p: Vec2) -> Spot {
    let (b, h) = fishscale(t, p, 0.2, 0.008, 520);
    let q = p + Vec2::new(b.rand(523), b.rand(524)) * t.size;
    let v = t.cloud(q, 0.12, 4, 525) * 3.5;
    let step = v.floor() + smooth(0.0, 0.16, v.fract());
    let c = among(
        &[
            rgb(58, 62, 72),
            rgb(78, 82, 94),
            rgb(98, 100, 108),
            rgb(92, 80, 92),
        ],
        b.rand(526) * 0.9 + 0.05,
    ) * (0.95 + t.cloud(q, 0.04, 4, 527) * 0.18);
    let moss = smooth(0.5, 0.85, t.cloud(p, 0.3, 5, 528));
    Spot {
        height: h + step * 0.0004,
        color: c.lerp(rgb(112, 120, 92), moss * 0.35),
        rough: 0.52 + moss * 0.3 + grit(t, q) * 0.05,
    }
}

/// Wood with its grain running up.
fn upright(t: &Tile, p: Vec2, seed: u32) -> (f32, f32) {
    let turned = Tile {
        size: Vec2::new(t.size.y, t.size.x),
    };
    grain(&turned, Vec2::new(p.y, p.x), seed)
}

pub(super) fn cedar_shakes(t: &Tile, p: Vec2) -> Spot {
    let (b, h) = lapped(t, p, 0.14, 0.2, 0.013, 540);
    let q = p + Vec2::new(b.rand(545), b.rand(546)) * t.size;
    let (dark, g) = upright(t, q, 547);
    let ridges = t.fbm(q, Vec2::new(0.007, 0.4), 3, 548);
    let c = among(
        &[
            rgb(168, 120, 80),
            rgb(146, 98, 62),
            rgb(128, 98, 74),
            rgb(140, 124, 106),
        ],
        b.rand(549) * 0.75 + 0.12 + t.cloud(p, 0.4, 4, 550) * 0.35,
    ) * (1.05 - dark * 0.32);
    let gap = h < -0.004;
    Spot {
        height: h + g * 4.0 + ridges * 0.0011,
        color: c * if gap { 0.35 } else { 1.0 },
        rough: 0.82 + dark * 0.08,
    }
}

/// Upright boards `width` wide: which, and how far from its middle.
fn strip(t: &Tile, p: Vec2, width: f32) -> (i32, f32, f32) {
    let n = (t.size.x / width).round();
    let w = t.size.x / n;
    let x = p.x / w;
    (
        (x.floor() as i32).rem_euclid(n as i32),
        (x.fract() - 0.5) * w,
        w,
    )
}

pub(super) fn charred_timber(t: &Tile, p: Vec2) -> Spot {
    let (i, at, w) = strip(t, p, 0.14);
    let q = p + Vec2::new(rand(i, 0, 560), rand(i, 1, 560)) * t.size;
    let (dark, g) = upright(t, q, 561);
    // Fire leaves the wood in small scales, like the back of a crocodile.
    let scale = t.cell(
        q + Vec2::new(t.cloud(q, 0.03, 2, 562), 0.0) * 0.008,
        Vec2::new(0.014, 0.042),
        0.75,
        563,
    );
    let crack = 1.0 - smooth(0.02, 0.16, scale.edge);
    let face = smooth(0.001, 0.004, w * 0.5 - at.abs());
    let sheen = rand(scale.id.x, scale.id.y, 564);
    let c = among(
        &[rgb(22, 21, 22), rgb(40, 38, 38), rgb(62, 58, 56)],
        0.25 + sheen * 0.45 + t.cloud(q, 0.2, 3, 565) * 0.3,
    );
    Spot {
        height: g * 2.0 + sheen * 0.0005 - crack * 0.0016 - (1.0 - face) * 0.006,
        color: c * (1.0 - crack * 0.55) * (0.3 + 0.7 * face),
        rough: 0.5 + sheen * 0.22 + dark * 0.05,
    }
}

pub(super) fn board_batten(t: &Tile, p: Vec2) -> Spot {
    let (i, at, w) = strip(t, p, 0.3);
    let q = p + Vec2::new(rand(i, 0, 570), rand(i, 1, 570)) * t.size;
    let (dark, g) = upright(t, q, 571);
    // A narrow batten covers each joint.
    let batten = w * 0.5 - at.abs();
    let on = 1.0 - smooth(0.0215, 0.0235, batten);
    let shade = smooth(0.0225, 0.036, batten);
    let stroke = t.fbm(q, Vec2::new(0.004, 0.4), 3, 572);
    let worn = smooth(0.45, 0.8, t.cloud(p, 0.16, 5, 573) + stroke * 0.25);
    let c = rgb(222, 220, 210) * (0.97 + stroke * 0.03 - dark * 0.05);
    Spot {
        height: on * 0.019 + g * 1.6 + stroke * 0.0001,
        color: c.lerp(rgb(158, 146, 126), worn * 0.4) * (0.8 + 0.2 * shade.max(on)),
        rough: 0.55 + worn * 0.25,
    }
}

pub(super) fn timber_slats(t: &Tile, p: Vec2) -> Spot {
    let (i, at, w) = strip(t, p, 0.06);
    let q = p + Vec2::new(rand(i, 0, 580), rand(i, 1, 580)) * t.size;
    let (dark, g) = upright(t, q, 581);
    let d = w * 0.5 - 0.0085 - at.abs();
    let face = smooth(0.0, 0.0025, d);
    let c = among(
        &[
            rgb(186, 132, 84),
            rgb(164, 108, 66),
            rgb(138, 86, 52),
            rgb(116, 72, 46),
        ],
        rand(i, 2, 580) * 0.55 + dark * 0.55,
    );
    Spot {
        height: g * 1.4 + (rand(i, 3, 580) - 0.5) * 0.0006 - (1.0 - face) * 0.02,
        color: (rgb(26, 23, 21)).lerp(c, face),
        rough: 0.5 + dark * 0.16,
    }
}

pub(super) fn oiled_teak(t: &Tile, p: Vec2) -> Spot {
    let (dark, g) = upright(t, p, 590);
    let figure = t.fbm(p, Vec2::new(0.09, 0.7), 4, 591);
    let c = among(
        &[
            rgb(178, 122, 74),
            rgb(152, 98, 58),
            rgb(122, 74, 44),
            rgb(88, 52, 32),
        ],
        dark * 0.7 + figure * 0.35 + 0.12,
    );
    Spot {
        height: g * 0.9,
        color: c,
        rough: 0.36 + dark * 0.18,
    }
}

pub(super) fn corrugated_metal(t: &Tile, p: Vec2) -> Spot {
    let n = (t.size.x / 0.076).round();
    let wave = (p.x / t.size.x * n * std::f32::consts::TAU).cos();
    // Sheets lie over each other every now and then, held by rows of screws.
    let (sheet, at, _) = strip(t, p, 0.76);
    let seam = smooth(0.0, 0.003, (at + 0.35).abs());
    let runs = t.fbm(p, Vec2::new(0.03, 1.0), 4, 601);
    let patch = t.cloud(p, 0.4, 5, 602);
    let rust = smooth(0.35, 0.8, patch * 0.7 + runs * 0.55 + (1.0 - seam) * 0.5);
    let spangle = t.cell(p, Vec2::splat(0.018), 1.0, 603);
    let zinc = rgb(150, 156, 160)
        * (0.92 + rand(spangle.id.x, spangle.id.y, 604) * 0.1 + rand(sheet, 0, 605) * 0.05);
    let brown = among(
        &[rgb(98, 54, 34), rgb(142, 80, 46), rgb(168, 104, 62)],
        0.5 + t.cloud(p, 0.03, 4, 606) * 0.6,
    );
    Spot {
        height: wave * 0.007 - (1.0 - seam) * 0.0012 + rust * grit(t, p) * 0.0003,
        color: zinc.lerp(brown, rust * 0.9) * (0.95 + runs * 0.06),
        rough: 0.36 + rust * 0.5,
    }
}

pub(super) fn weathering_steel(t: &Tile, p: Vec2) -> Spot {
    let b = courses(t, p, 1.2, 0.8, 0.0, 610);
    let d = b.inside(0.0005);
    let face = smooth(0.0012, 0.0035, d);
    let q = p + Vec2::new(b.rand(611), b.rand(612)) * t.size;
    let bloom = t.cloud(q, 0.22, 6, 613);
    let runs = t.fbm(p, Vec2::new(0.04, 1.1), 4, 614);
    let fine = t.cloud(p, 0.012, 4, 615);
    let c = among(
        &[
            rgb(62, 40, 32),
            rgb(98, 58, 40),
            rgb(128, 76, 48),
            rgb(154, 98, 62),
        ],
        0.45 + bloom * 0.45 + runs * 0.3 + fine * 0.22 + (b.rand(616) - 0.5) * 0.15,
    );
    Spot {
        height: fine * 0.0003 + bloom * 0.0002 - (1.0 - face) * 0.007,
        color: c * (0.25 + 0.75 * face),
        rough: 0.82 + fine * 0.08,
    }
}

pub(super) fn aged_bronze(t: &Tile, p: Vec2) -> Spot {
    let cloud = t.cloud(p, 0.16, 5, 620);
    let rub = smooth(0.2, 0.7, t.cloud(p, 0.07, 4, 621));
    let brush = t.fbm(p, Vec2::new(0.0025, 0.12), 3, 622);
    let green = smooth(0.5, 0.85, t.cloud(p, 0.1, 6, 623));
    let c = rgb(84, 62, 42)
        .lerp(rgb(148, 108, 64), rub * 0.6)
        .lerp(rgb(92, 128, 110), green * 0.55);
    Spot {
        height: brush * 0.00004 + cloud * 0.0001,
        color: c * (0.97 + brush * 0.07 + cloud * 0.08),
        rough: 0.4 - rub * 0.1 + green * 0.35 + brush * 0.04,
    }
}

/// Cast concrete: its colour, and its height with the air bubbles in it.
fn concrete(t: &Tile, p: Vec2, seed: u32) -> (f32, Vec3) {
    let cloud = t.cloud(p, 0.6, 5, seed);
    let fine = t.cloud(p, 0.02, 4, seed + 10);
    let bubble = holes(t, p, 0.03, 0.22, seed + 20);
    let c = among(
        &[rgb(136, 133, 127), rgb(160, 157, 150), rgb(182, 178, 170)],
        0.5 + cloud * 0.5 + fine * 0.18,
    );
    (fine * 0.0002 - bubble * 0.002, c * (1.0 - bubble * 0.35))
}

pub(super) fn board_concrete(t: &Tile, p: Vec2) -> Spot {
    // The grain and joints of the boards it was cast against.
    let b = courses(t, p, 2.4, 0.15, 0.3, 630);
    let q = p + Vec2::new(b.rand(631), b.rand(632)) * t.size;
    let (dark, g) = grain(t, q, 633);
    let (h, c) = concrete(t, p, 640);
    let joint = 1.0 - smooth(0.0005, 0.0035, b.inside(0.0));
    let dirt = washed(t, p);
    Spot {
        height: h - g * 6.0 + b.lean(0.0035, 634) + joint * 0.0022,
        color: (c * (0.96 + b.rand(635) * 0.1 - dark * 0.09)).lerp(rgb(92, 88, 80), dirt * 0.22),
        rough: 0.86,
    }
}

pub(super) fn concrete_panels(t: &Tile, p: Vec2) -> Spot {
    let n = t.cells(Vec2::new(1.2, 1.2));
    let size = t.size / n.as_vec2();
    let cell = (p / size).floor();
    let at = p - (cell + 0.5) * size;
    let b = Block {
        id: cell.as_ivec2().rem_euclid(n),
        at,
        half: size * 0.5,
    };
    let (h, c) = concrete(t, p, 660);
    let face = smooth(0.004, 0.008, b.inside(0.002));
    // Where the ties that held the forms went through.
    let tie = (at.abs() - size * 0.27).length();
    let cone = 1.0 - smooth(0.011, 0.016, tie);
    let ring = 1.0 - smooth(0.0, 0.004, (tie - 0.017).abs());
    let runs = smooth(0.2, 0.9, t.fbm(p, Vec2::new(0.05, 0.9), 4, 664));
    Spot {
        height: h * 0.7 + b.lean(0.001, 665) - (1.0 - face) * 0.012 - cone * 0.014,
        color: (c * (0.95 + b.rand(666) * 0.1)).lerp(rgb(104, 100, 92), runs * 0.25 + ring * 0.12)
            * (0.3 + 0.7 * face)
            * (1.0 - cone * 0.5),
        rough: 0.74 + runs * 0.1,
    }
}

pub(super) fn travertine(t: &Tile, p: Vec2) -> Spot {
    let b = courses(t, p, 0.8, 0.4, 0.0, 680);
    let q = p + Vec2::new(b.rand(681), b.rand(682)) * t.size;
    let bend = t.cloud(q, 0.4, 3, 683) * 0.03;
    let beds = t.fbm(q + Vec2::new(0.0, bend), Vec2::new(0.9, 0.03), 4, 684);
    // Long holes lie in the beds.
    let hole = smooth(
        0.42,
        0.62,
        t.fbm(q + Vec2::new(0.0, bend), Vec2::new(0.05, 0.0065), 3, 685) + beds * 0.18,
    );
    let face = smooth(0.0008, 0.0026, b.inside(0.0));
    let c = among(
        &[
            rgb(188, 164, 130),
            rgb(210, 190, 158),
            rgb(224, 208, 180),
            rgb(232, 220, 198),
        ],
        0.55 + beds * 0.5 + (b.rand(686) - 0.5) * 0.25,
    );
    Spot {
        height: b.lean(0.0012, 687) - hole * 0.003 - (1.0 - face) * 0.005,
        color: c * (1.0 - hole * 0.42) * (0.4 + 0.6 * face),
        rough: 0.5 + hole * 0.4,
    }
}

pub(super) fn ledge_stone(t: &Tile, p: Vec2) -> Spot {
    let b = courses(t, p, 0.36, 0.05, 0.75, 700);
    let q = p + Vec2::new(b.rand(701), b.rand(702)) * t.size;
    let split = t.cloud(q, 0.06, 5, 703);
    let d = b.inside(0.004) - t.cloud(p, 0.03, 3, 704).max(0.0) * 0.004;
    let face = smooth(0.0, 0.005, d);
    let c = among(
        &[
            rgb(96, 92, 88),
            rgb(134, 122, 106),
            rgb(158, 140, 114),
            rgb(118, 112, 110),
            rgb(150, 122, 92),
        ],
        b.rand(705) * 0.95,
    ) * (0.94 + split * 0.2 + t.cloud(q, 0.01, 3, 706) * 0.12);
    Spot {
        // Every stone stands out as far as it likes.
        height: face * (b.rand(707) * 0.014 + split * 0.004 + b.lean(0.003, 708))
            - (1.0 - face) * 0.01,
        color: c * (0.22 + 0.78 * face),
        rough: 0.88,
    }
}

pub(super) fn long_brick(t: &Tile, p: Vec2) -> Spot {
    let b = courses(t, p, 0.48, 0.05, 0.25, 720);
    let q = p + Vec2::new(b.rand(721), b.rand(722)) * t.size;
    let chips = t.cloud(q, 0.025, 4, 723);
    let d = b.inside(0.003) - 0.0035 - chips.max(0.0) * 0.0025;
    let face = smooth(-0.0005, 0.0025, d);
    let fire = t.cloud(q, 0.1, 4, 724);
    let c = among(
        &[
            rgb(42, 40, 42),
            rgb(62, 58, 58),
            rgb(84, 74, 70),
            rgb(108, 84, 72),
        ],
        b.rand(725) * 0.75 + fire * 0.3 + 0.08,
    ) * (0.95 + t.cloud(q, 0.007, 2, 726) * 0.16);
    let pit = holes(t, q, 0.014, 0.2, 727);
    let sand = t.cloud(p, 0.0055, 2, 728);
    Spot {
        height: face * (b.lean(0.003, 729) + chips * 0.0008 - pit * 0.0014)
            - (1.0 - face) * (0.008 - sand * 0.0006),
        color: (rgb(98, 94, 90) * (0.94 + sand * 0.14)).lerp(c, face) * (1.0 - pit * face * 0.3),
        rough: 0.78 - smooth(0.3, 0.8, fire) * 0.2,
    }
}

pub(super) fn glazed_tile(t: &Tile, p: Vec2) -> Spot {
    let b = courses(t, p, 0.2, 0.1, 0.0, 740);
    let q = p + Vec2::new(b.rand(741), b.rand(742)) * t.size;
    let d = b.inside(0.004) - 0.0015;
    let face = smooth(0.0, 0.0018, d);
    // Glaze runs thin at the edges and pools in the middle.
    let pool = smooth(0.0, 0.016, d);
    let run = t.cloud(q, 0.05, 4, 743);
    let c = among(
        &[
            rgb(66, 122, 104),
            rgb(38, 94, 80),
            rgb(24, 74, 66),
            rgb(18, 58, 56),
        ],
        pool * 0.42 + b.rand(744) * 0.45 + run * 0.25,
    );
    let sand = t.cloud(p, 0.006, 2, 745);
    Spot {
        height: face * (b.lean(0.0022, 746) + pool * 0.0012 + run * 0.0004) - (1.0 - face) * 0.0025,
        color: (rgb(176, 170, 156) * (0.95 + sand * 0.1)).lerp(c, face),
        rough: 0.85 - face * 0.71,
    }
}

pub(super) fn trowelled_stucco(t: &Tile, p: Vec2) -> Spot {
    // Sweeps of the trowel: each leaves a low edge where it ends.
    let bend = Vec2::new(t.cloud(p, 0.25, 3, 760), t.cloud(p, 0.25, 3, 761)) * 0.09;
    let sweep = t.cell(p + bend, Vec2::new(0.34, 0.2), 0.95, 762);
    let own = rand(sweep.id.x, sweep.id.y, 763);
    let tilt = Vec2::from_angle(own * std::f32::consts::TAU).dot(sweep.from);
    let edge = 1.0 - smooth(0.0, 0.05, sweep.edge);
    let fine = t.cloud(p, 0.03, 4, 764);
    let dirt = washed(t, p);
    let c = rgb(226, 212, 188) * (0.96 + own * 0.05 + t.cloud(p, 0.4, 4, 765) * 0.07 + fine * 0.03);
    Spot {
        height: tilt * 0.0035 + edge * 0.0009 + fine * 0.0004 + grit(t, p) * 0.0002,
        color: c.lerp(rgb(168, 148, 120), dirt * 0.25),
        rough: 0.84,
    }
}

pub(super) fn herringbone_brick(t: &Tile, p: Vec2) -> Spot {
    const LONG: i32 = 3;
    const N: i32 = 18;
    let w = t.size.x / N as f32;
    let q = p / w;
    let c = q.floor().as_ivec2();
    let f = q - q.floor();
    let m = (c.x - c.y).rem_euclid(2 * LONG);
    let (id, along, across, turned) = if m < LONG {
        (IVec2::new(c.x - m, c.y), m as f32 + f.x, f.y, 0)
    } else {
        let k = 2 * LONG - 1 - m;
        (IVec2::new(c.x, c.y - k), k as f32 + f.y, f.x, 50)
    };
    let b = Block {
        id: IVec2::new(id.x.rem_euclid(N), id.y.rem_euclid(N) + turned),
        at: Vec2::new(along - LONG as f32 * 0.5, across - 0.5) * w,
        half: Vec2::new(LONG as f32, 1.0) * w * 0.5,
    };
    let own = p + Vec2::new(b.rand(781), b.rand(782)) * t.size;
    let chips = t.cloud(own, 0.025, 4, 783);
    let d = b.inside(0.006) - 0.002 - chips.max(0.0) * 0.0035;
    let face = smooth(0.0, 0.004, d);
    let c = among(
        &[
            rgb(112, 58, 46),
            rgb(146, 78, 58),
            rgb(164, 94, 68),
            rgb(132, 84, 72),
        ],
        b.rand(784) * 0.85 + t.cloud(own, 0.06, 3, 785) * 0.2 + 0.05,
    ) * (0.95 + t.cloud(own, 0.007, 2, 786) * 0.16);
    let sand = t.cloud(p, 0.007, 3, 787);
    let moss = smooth(0.1, 0.6, t.cloud(p, 0.4, 4, 788));
    let joint = rgb(128, 114, 92).lerp(rgb(82, 90, 54), moss * 0.7) * (0.95 + sand * 0.2);
    Spot {
        height: face * (b.lean(0.0028, 789) + chips * 0.0008)
            - (1.0 - face) * (0.006 - sand * 0.001),
        color: joint.lerp(c, face),
        rough: 0.86,
    }
}

pub(super) fn cobblestones(t: &Tile, p: Vec2) -> Spot {
    let bend = Vec2::new(t.cloud(p, 0.06, 2, 800), t.cloud(p, 0.06, 2, 801)) * 0.01;
    let s = t.cell(p + bend, Vec2::splat(0.11), 0.72, 802);
    let r = |k: u32| rand(s.id.x, s.id.y, 803 + k);
    let d = s.edge - 0.06;
    let face = smooth(0.0, 0.08, d);
    let dome = smooth(0.0, 0.42, d).powf(0.7);
    let q = p + Vec2::new(r(0), r(1)) * t.size;
    let c = among(
        &[
            rgb(104, 102, 104),
            rgb(140, 132, 122),
            rgb(164, 150, 130),
            rgb(124, 108, 98),
            rgb(92, 96, 104),
        ],
        r(2) * 0.95,
    ) * (0.92 + t.cloud(q, 0.03, 4, 806) * 0.18 + t.cloud(q, 0.006, 2, 807) * 0.1);
    let sand = t.cloud(p, 0.007, 3, 808);
    let joint = rgb(104, 94, 78) * (0.92 + sand * 0.25);
    Spot {
        height: dome * (0.016 + r(3) * 0.006) + (1.0 - face) * sand * 0.0012,
        color: joint.lerp(c, face),
        rough: 0.9 - dome * 0.3,
    }
}

pub(super) fn checkered_tiles(t: &Tile, p: Vec2) -> Spot {
    // Square tiles set on their corners, dark and light by turns.
    let n = (t.size.x / 0.28).round();
    let q = p / t.size.x * n;
    let q = Vec2::new(q.x + q.y, q.y - q.x);
    let cell = q.floor();
    let side = t.size.x / n * FRAC_1_SQRT_2;
    let c = cell.as_ivec2();
    // The same tile again one repeat on: found by its middle.
    let middle = Vec2::new(cell.x - cell.y, cell.x + cell.y + 1.0) * 0.5;
    let wrap = |v: f32| (v * 2.0).round().rem_euclid(n * 2.0) as i32;
    let b = Block {
        id: IVec2::new(wrap(middle.x), wrap(middle.y)),
        at: (q - cell - 0.5) * side,
        half: Vec2::splat(side * 0.5),
    };
    let own = p + Vec2::new(b.rand(821), b.rand(822)) * t.size;
    let d = b.inside(0.002) - 0.0012 - t.cloud(p, 0.02, 3, 823).max(0.0) * 0.0015;
    let face = smooth(0.0, 0.0016, d);
    let speck = t.cloud(own, 0.02, 4, 824);
    let worn = smooth(0.2, 0.8, t.cloud(p, 0.35, 4, 825));
    let tile = if (c.x + c.y).rem_euclid(2) == 0 {
        rgb(44, 44, 48).lerp(rgb(84, 82, 82), worn * 0.45)
    } else {
        rgb(216, 206, 186).lerp(rgb(186, 172, 148), worn * 0.5)
    } * (0.96 + b.rand(826) * 0.08 + speck * 0.09);
    Spot {
        height: face * b.lean(0.0012, 827) - (1.0 - face) * 0.0018,
        color: rgb(136, 126, 110).lerp(tile, face),
        rough: 0.42 + worn * 0.3 + (1.0 - face) * 0.2,
    }
}
