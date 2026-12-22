//! The HDR10 check on made-up pictures, the relabelling rule, the known games and the plan.
use super::*;

/// A small deterministic source of made-up scenes (xorshift64*).
struct Dice(u64);
impl Dice {
    fn unit(&mut self) -> f32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 40) as f32 / (1u64 << 24) as f32
    }
    fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.unit()
    }
    /// About normal, mean 0 and deviation 1.
    fn bell(&mut self) -> f32 {
        (0..12).map(|_| self.unit()).sum::<f32>() - 6.
    }
}

/// Linear BT.709 light of surfaces up to `saturation`, 1.0 = the picture's white, with a few
/// lamps far above it.
fn scene(dice: &mut Dice, saturation: f32, key: f32) -> Vec<[f32; 3]> {
    (0..4096)
        .map(|_| {
            let hue = dice.unit() * std::f32::consts::TAU;
            let amount = dice.unit() * dice.unit().sqrt() * saturation;
            let colour = [0., 2.094, 4.189]
                .map(|turn: f32| 1. - amount + amount * (0.5 + 0.5 * (hue + turn).cos()));
            let lamp = if dice.unit() < 0.02 {
                dice.between(5., 40.)
            } else {
                1.
            };
            let light = key * dice.bell().exp() * lamp;
            colour.map(|value| value * light)
        })
        .collect()
}

/// An SDR game's codes, its white at `cap`; a fiftieth is white text and red bars with `hud`.
fn ordinary(scene: &[[f32; 3]], hud: bool, cap: f32) -> Vec<[f32; 3]> {
    let count = scene.len();
    scene
        .iter()
        .enumerate()
        .map(|(at, light)| {
            if hud && at * 50 < count {
                return if at % 3 == 0 {
                    [0.9, 0.15, 0.1]
                } else {
                    [0.95; 3]
                };
            }
            light.map(|value| srgb_code(value / (1. + value * 0.6)) * cap)
        })
        .collect()
}

fn pq_code(nits: f32) -> f32 {
    let y = (nits.max(0.) / 10000.).powf(2610. / 16384.);
    ((3424. / 4096. + 2413. / 128. * y) / (1. + 2392. / 128. * y)).powf(2523. / 32.)
}

/// The same scene as an HDR10 game codes it: white at 200 nits, highlights up to `peak`.
fn hdr10(scene: &[[f32; 3]], hud: bool, peak: f32) -> Vec<[f32; 3]> {
    let count = scene.len();
    scene
        .iter()
        .enumerate()
        .map(|(at, light)| {
            let mut nits = light.map(|value| value * 200.);
            if hud && at * 50 < count {
                nits = if at % 3 == 0 {
                    [160., 4., 2.]
                } else {
                    [180.; 3]
                };
            }
            let high = nits.iter().copied().fold(1e-6, f32::max);
            let shoulder = (high / (1. + high / peak * 0.9)).min(peak) / high;
            let [r, g, b] = nits.map(|value| value * shoulder);
            [
                pq_code(0.627404 * r + 0.329283 * g + 0.043313 * b),
                pq_code(0.069097 * r + 0.919540 * g + 0.011362 * b),
                pq_code(0.016391 * r + 0.088013 * g + 0.895595 * b),
            ]
        })
        .collect()
}

/// What Windows composes for codes without a colour space, its SDR brightness at `scale`.
fn composed(codes: &[[f32; 3]], scale: f32) -> Vec<[f32; 3]> {
    codes
        .iter()
        .map(|rgb| {
            rgb.map(|code| {
                let linear = if code <= 0.04045 {
                    code / 12.92
                } else {
                    ((code + 0.055) / 1.055).powf(2.4)
                };
                linear * scale
            })
        })
        .collect()
}

fn run(pictures: u32, seed: u64, codes: impl Fn(&mut Dice) -> Vec<[f32; 3]>) -> Verdict {
    let mut dice = Dice(seed);
    let mut check = Check::default();
    for _ in 0..pictures {
        let picture = codes(&mut dice);
        check.observe(&composed(&picture, 3.), 3.);
    }
    check.verdict()
}

#[test]
fn hdr10_games_are_found_at_every_usual_peak() {
    for (seed, peak) in [(11, 600.), (12, 1000.), (13, 2000.), (14, 4000.)] {
        let verdict = run(120, seed, |dice| {
            let (saturation, key) = (dice.between(0.3, 1.), dice.between(0.03, 0.5));
            hdr10(&scene(dice, saturation, key), true, peak)
        });
        assert_eq!(verdict, Verdict::LooksHdr10, "peak {peak}");
    }
}

#[test]
fn ordinary_games_with_white_or_strong_colours_are_never_suggested() {
    for (seed, hud, cap, saturation) in [
        (21, true, 1., (0.1, 1.)),
        (22, false, 1., (0.1, 0.4)),
        (23, false, 1., (0.7, 1.)),
        (24, true, 0.97, (0.3, 0.6)),
    ] {
        let verdict = run(200, seed, |dice| {
            let amount = dice.between(saturation.0, saturation.1);
            let key = dice.between(0.03, 0.4);
            ordinary(&scene(dice, amount, key), hud, cap)
        });
        assert_eq!(verdict, Verdict::Ordinary, "seed {seed}");
    }
}

#[test]
fn a_grey_or_short_look_says_nothing() {
    // A film in grey: HDR10 or not cannot be told without colour.
    let grey = |dice: &mut Dice| hdr10(&scene(dice, 0.02, 0.2), false, 1000.);
    assert_eq!(run(60, 31, grey), Verdict::Unsure);
    let game = |dice: &mut Dice| hdr10(&scene(dice, 0.8, 0.3), true, 1000.);
    assert_eq!(run(Check::PICTURES - 1, 32, game), Verdict::Unsure);
    assert_eq!(run(Check::PICTURES, 32, game), Verdict::LooksHdr10);
    let mut check = Check::default();
    for _ in 0..200 {
        check.observe(&[[1.5; 3]; 16], 3.);
        check.observe(&[[0.5; 3]; 2048], 0.);
        check.observe(&[[0.5; 3]; 2048], f32::NAN);
    }
    assert_eq!(
        check.verdict(),
        Verdict::Unsure,
        "too few pixels, no brightness"
    );
}

#[test]
fn a_hint_is_taken_back_once_white_shows() {
    let mut dice = Dice(41);
    let mut check = Check::default();
    for _ in 0..60 {
        let light = scene(&mut dice, 0.8, 0.3);
        check.observe(&composed(&hdr10(&light, true, 1000.), 2.), 2.);
    }
    assert_eq!(check.verdict(), Verdict::LooksHdr10);
    for _ in 0..3 {
        check.observe(&composed(&[[0.96; 3]; 4096], 2.), 2.);
    }
    assert_eq!(check.verdict(), Verdict::Ordinary);
}

#[test]
fn real_hdr_light_above_white_is_no_unlabelled_picture() {
    let mut check = Check::default();
    let mut picture = vec![[0.4, 0.3, 0.2]; 4096];
    picture[..40].fill([9.; 3]);
    check.observe(&picture, 3.);
    assert_eq!(check.verdict(), Verdict::Ordinary);
    // BT.2020 colours of a labelled picture are negative in scRGB.
    let mut check = Check::default();
    picture[..40].fill([-0.4, 1., 0.1]);
    check.observe(&picture, 3.);
    assert_eq!(check.verdict(), Verdict::Ordinary);
}

#[test]
fn only_the_chosen_game_in_front_is_relabelled() {
    let all = Look {
        chosen: true,
        fp16: true,
        game_in_front: true,
        carries_hdr: true,
        real_display: Some(true),
        windows_hdr: Some(true),
    };
    assert!(reads_as_hdr10(all));
    for look in [
        Look {
            chosen: false,
            ..all
        },
        Look { fp16: false, ..all },
        Look {
            game_in_front: false,
            ..all
        },
        Look {
            carries_hdr: false,
            ..all
        },
        // A device that asks for a virtual display, and one Windows does not know.
        Look {
            real_display: Some(false),
            ..all
        },
        Look {
            real_display: None,
            ..all
        },
        // The HDR monitor was unplugged and an SDR one took over.
        Look {
            windows_hdr: Some(false),
            ..all
        },
        Look {
            windows_hdr: None,
            ..all
        },
    ] {
        assert!(!reads_as_hdr10(look), "{look:?}");
    }
}

#[test]
fn the_check_runs_only_where_such_a_picture_can_be() {
    let known = |chosen, real, hdr, vendor| check_applies(true, chosen, real, hdr, vendor);
    assert!(known(false, true, Some(true), 0x1002));
    assert!(known(false, true, Some(true), 0x10de));
    assert!(!known(false, true, Some(true), 0x8086));
    assert!(!known(true, true, Some(true), 0x1002), "already chosen");
    assert!(!known(false, false, Some(true), 0x1002), "virtual");
    assert!(!known(false, true, Some(false), 0x1002));
    assert!(!known(false, true, None, 0x1002));
    assert!(
        !check_applies(false, false, true, Some(true), 0x1002),
        "a game nobody named is never guessed at"
    );
}

#[test]
fn a_real_display_is_asked_for_only_where_it_would_help() {
    assert!(needs_real_display(true, false, true, Some(false)));
    for (hdr, rtx_hdr, known, real, case) in [
        (false, false, true, Some(false), "an SDR stream"),
        (true, true, true, Some(false), "RTX HDR makes the picture"),
        (true, false, false, Some(false), "a game that asks Windows"),
        (true, false, true, Some(true), "already on a real display"),
        (true, false, true, None, "Windows does not say"),
    ] {
        assert!(!needs_real_display(hdr, rtx_hdr, known, real), "{case}");
    }
}

#[test]
fn the_setting_is_off_unless_chosen() {
    let config = |text: &str| Config::parse(text).unwrap();
    assert!(!chosen(&config("")));
    assert!(!chosen(&config("hdr_picture = windows\n")));
    assert!(chosen(&config("hdr_picture = hdr10\n")));
}

#[test]
fn games_are_known_by_steam_program_or_name() {
    let steam = |id| known(Some(id), None, "").map(|game| game.steam);
    assert_eq!(steam(1_245_620), Some(1_245_620));
    assert_eq!(steam(570), None);
    // Another Steam game's id wins over a name alike.
    assert_eq!(known(Some(570), None, "ELDEN RING"), None);
    let program = known(
        None,
        Some(r#""D:\Games\ELDEN RING\Game\EldenRing.exe""#),
        "My game",
    );
    assert_eq!(program.map(|game| game.steam), Some(1_245_620));
    let name = |name| known(None, None, name).map(|game| game.steam);
    assert_eq!(name("ELDEN RING™"), Some(1_245_620));
    assert_eq!(name("Sekiro™: Shadows Die Twice"), Some(814_380));
    assert_eq!(name("Atomfall"), Some(801_800));
    assert_eq!(
        name("Resident Evil 2"),
        None,
        "the first one has the same name"
    );
    assert_eq!(name(""), None);
    assert_eq!(known(None, Some(""), ""), None);
}

#[test]
fn the_plan_prefers_the_chosen_then_the_main_real_hdr_display() {
    let screen = |id: &str, real, hdr, primary| Screen {
        id: id.into(),
        name: format!("{id} name"),
        real,
        hdr,
        primary,
    };
    let virtual_one = screen("virtual", false, true, true);
    let old = screen("old", true, false, false);
    let tv = screen("tv", true, true, false);
    let desk = screen("desk", true, true, true);
    assert_eq!(plan(&[], None, false), Plan::Connect);
    let none = [virtual_one.clone(), old.clone()];
    assert_eq!(plan(&none, Some("old"), true), Plan::Connect);
    let all = [virtual_one, old, tv.clone(), desk.clone()];
    assert_eq!(plan(&all, None, false), Plan::PlayOn(desk.clone()));
    assert_eq!(plan(&all[..3], Some(""), false), Plan::PlayOn(tv.clone()));
    assert_eq!(plan(&all, Some("TV"), true), Plan::Ready(tv.clone()));
    assert_eq!(plan(&all, Some("tv"), false), Plan::PlayOn(tv));
    assert_eq!(plan(&all, Some("gone"), true), Plan::PlayOn(desk));
}
