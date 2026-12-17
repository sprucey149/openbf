use super::LeavingPulse;

/// `re-boundary.md` T4: starts bright, swings round 128 in 0.28 s, resets.
#[test]
fn the_pulse_swings_round_the_middle_and_restarts() {
    let mut p = LeavingPulse::default();
    assert_eq!(p.step(false, 0.1), None);
    let first = p.step(true, 0.0).unwrap();
    assert!((first - 254.0 / 255.0).abs() < 1e-3);
    let (mut low, mut high, mut crossed) = (1.0f32, 0.0f32, 0);
    let mut last = first;
    for _ in 0..60 {
        let a = p.step(true, 1.0 / 60.0).unwrap();
        (low, high) = (low.min(a), high.max(a));
        crossed += usize::from((last - 0.5) * (a - 0.5) < 0.0);
        last = a;
    }
    assert!(low < 0.1 && high > 0.9, "{low}..{high}");
    assert!(
        (6..=8).contains(&crossed),
        "two crossings a 0.28 s swing: {crossed}"
    );
    assert_eq!(p.step(false, 1.0 / 30.0), None);
    assert!(
        (p.step(true, 0.0).unwrap() - first).abs() < 1e-6,
        "from the top"
    );
}
