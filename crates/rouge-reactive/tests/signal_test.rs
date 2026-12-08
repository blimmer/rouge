use rouge_reactive::testing::{counter, in_root, recorder};
use rouge_reactive::{Scope, effect, memo, signal};

#[test]
fn display_formats_the_value_and_tracks_the_read() {
    in_root(|| {
        let n = signal(1);
        let label = memo(move || format!("n = {n}"));
        assert_eq!(label.get(), "n = 1");
        n.set(2);
        assert_eq!(label.get(), "n = 2", "formatting subscribed to the signal");
        assert_eq!(format!("{} / {label}", n.read_only()), "2 / n = 2");
    });
}

#[test]
fn signal_get_set_update() {
    in_root(|| {
        let s = signal(1);
        assert_eq!(s.get(), 1);
        s.set(2);
        assert_eq!(s.get(), 2);
        s.update(|v| *v += 10);
        assert_eq!(s.with(|v| *v), 12);
        assert_eq!(s.try_update(|v| *v * 2), Some(24));
        let read = s.read_only();
        s.set(3);
        assert_eq!(read.get(), 3, "a read-only handle shares state");
    });
}

#[test]
fn set_if_changed_skips_equal_values() {
    in_root(|| {
        let s = signal(1);
        let (runs, bump) = counter();
        effect(move || {
            s.get();
            bump();
        });
        assert!(!s.set_if_changed(1));
        assert_eq!(runs.get(), 1);
        assert!(s.set_if_changed(2));
        assert_eq!(runs.get(), 2);
    });
}

#[test]
fn many_subscribers_all_notified_once() {
    in_root(|| {
        let s = signal(0);
        let (runs, bump) = counter();
        for _ in 0..1000 {
            let bump = bump.clone();
            effect(move || {
                s.get();
                bump();
            });
        }
        s.set(1);
        assert_eq!(runs.get(), 2000);
    });
}

#[test]
fn a_bool_signal_toggles_and_picks_between_two_values() {
    in_root(|| {
        let on = signal(false);
        let label = on.pick("on", "off");
        assert_eq!(label(), "off");
        on.toggle();
        assert!(on.get());
        assert_eq!(label(), "on");
    });
}

#[test]
fn is_observed_follows_the_live_subscribers_of_a_signal() {
    in_root(|| {
        let (s, trigger) = (signal(0), signal(0));
        assert!(!s.is_observed(), "nothing has read the signal yet");
        s.get_untracked();
        assert!(!s.is_observed(), "an untracked read does not subscribe");

        let (seen, record) = recorder::<bool>();
        let scope = Scope::new();
        scope.run(|| {
            effect(move || {
                trigger.get();
                record(s.is_observed());
                s.get();
            });
        });
        assert!(s.is_observed(), "the effect subscribed to the signal");
        trigger.set(1);
        assert_eq!(
            seen.borrow().as_slice(),
            &[false, true],
            "the subscription from the first run survives into the re-run"
        );
        scope.dispose();
        assert!(!s.is_observed(), "disposing the effect unsubscribed it");

        let (a, b, use_a) = (signal(1), signal(10), signal(true));
        let pick = memo(move || if use_a.get() { a.get() } else { b.get() });
        effect(move || {
            pick.get();
        });
        assert_eq!(pick.get(), 1);
        assert!(a.is_observed(), "the memo reads `a` on this branch");
        assert!(!b.is_observed(), "the memo never reached `b`");
        use_a.set(false);
        assert_eq!(pick.get(), 10);
        assert!(b.is_observed(), "the memo now reads `b`");
        assert!(
            !a.is_observed(),
            "the memo dropped its subscription to `a` when the branch changed"
        );

        let other = Scope::new();
        let inner = other.run(|| signal(0));
        effect(move || {
            inner.get();
            s.get();
        });
        assert!(inner.is_observed());
        other.dispose();
        assert!(!inner.is_alive());
        assert!(!inner.is_observed(), "a disposed signal observes nothing");
    });
}
