use rouge_theme::{IDENTITY_SLOTS, Rgba, UiPalette, identity, identity_slot};

#[test]
fn every_identity_reads_against_its_canvas() {
    for (dark, canvas) in [(false, UiPalette::light()), (true, UiPalette::dark())] {
        for slot in 0..IDENTITY_SLOTS {
            for ground in [canvas.canvas, canvas.chrome] {
                let contrast = identity(slot, dark).contrast(ground);
                assert!(
                    contrast >= 4.5,
                    "slot {slot} is {contrast:.2}:1 when dark is {dark}"
                );
            }
        }
    }
}

#[test]
fn no_two_identities_look_alike() {
    for dark in [false, true] {
        for first in 0..IDENTITY_SLOTS {
            for second in first + 1..IDENTITY_SLOTS {
                let gap = distance(identity(first, dark), identity(second, dark));
                assert!(
                    gap > 40.0,
                    "slots {first} and {second} are {gap:.0} apart when dark is {dark}"
                );
            }
        }
    }
}

#[test]
fn an_id_always_lands_in_the_same_slot() {
    assert_eq!(identity_slot("priya"), identity_slot("priya"));
    assert!(identity_slot("priya") < IDENTITY_SLOTS);
    assert_eq!(identity(IDENTITY_SLOTS + 3, false), identity(3, false));
}

#[test]
fn darkness_follows_contrast() {
    assert!(UiPalette::dark().canvas.is_dark());
    assert!(!UiPalette::light().canvas.is_dark());
    assert!(Rgba::rgb(0x40_40_40).is_dark());
}

fn distance(first: Rgba, second: Rgba) -> f32 {
    let delta = |a: u8, b: u8| f32::from(a) - f32::from(b);
    let (r, g, b) = (
        delta(first.r, second.r),
        delta(first.g, second.g),
        delta(first.b, second.b),
    );
    (r * r + g * g + b * b).sqrt()
}
