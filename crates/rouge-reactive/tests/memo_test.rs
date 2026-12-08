use rouge_reactive::testing::{counter, in_root, recorder};
use rouge_reactive::{ReadSignal, Scope, Signal, batch, effect, memo, signal, untrack};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[test]
fn an_unwatched_memo_is_lazy_and_computes_once_until_a_source_changes() {
    in_root(|| {
        let (s, m, runs) = doubled(2);
        assert_eq!(runs.get(), 0, "memo must not run before first read");
        assert_eq!(
            (m.get(), m.get_untracked(), m.get(), runs.get()),
            (4, 4, 4, 1)
        );
        s.set(3);
        assert_eq!(runs.get(), 1, "unobserved memo must not recompute eagerly");
        assert_eq!((m.get(), m.get_untracked(), runs.get()), (6, 6, 2));
        assert!(!s.is_observed());
    });
}

#[test]
fn unwatched_memos_through_a_chain_and_a_diamond_recompute_only_after_a_change() {
    in_root(|| {
        let s = signal(1);
        let (runs, bump) = counter();
        let left = memo(move || s.get() + 1);
        let right = memo(move || s.get() * 10);
        let joined = memo(move || {
            bump();
            left.get() + right.get()
        });
        let tail = memo(move || joined.get() * 2);
        effect(move || {
            left.get();
        });
        assert_eq!((tail.get(), tail.get(), runs.get()), (24, 24, 1));

        s.set(2);
        assert_eq!((tail.get(), joined.get(), runs.get()), (46, 23, 2));

        batch(|| {
            s.set(3);
            assert_eq!(tail.get_untracked(), 68);
            s.set(4);
            assert_eq!(tail.get(), 90);
        });
        assert_eq!((tail.get(), runs.get()), (90, 4));
        assert!(
            s.is_observed() && left.is_observed(),
            "an effect watches `left`"
        );
        assert!(!right.is_observed() && !joined.is_observed() && !tail.is_observed());
    });
}

#[test]
fn an_unwatched_memo_that_recomputes_an_equal_value_leaves_its_readers_cached() {
    in_root(|| {
        let s = signal(1);
        let parity = memo(move || s.get() % 2);
        let (runs, bump) = counter();
        let label = memo(move || {
            bump();
            format!("parity {}", parity.get())
        });
        assert_eq!(label.get(), "parity 1");
        s.set(3);
        assert_eq!((label.get(), runs.get()), ("parity 1".to_string(), 1));
        s.set(4);
        assert_eq!((label.get(), runs.get()), ("parity 0".to_string(), 2));
    });
}

#[test]
fn an_unwatched_memo_checks_only_the_sources_its_last_run_read() {
    in_root(|| {
        let use_a = signal(true);
        let (a, b) = (signal(1), signal(10));
        let (runs, bump) = counter();
        let m = memo(move || {
            bump();
            if use_a.get() { a.get() } else { b.get() }
        });
        assert_eq!(m.get(), 1);
        b.set(11);
        assert_eq!((m.get(), runs.get()), (1, 1));
        use_a.set(false);
        assert_eq!((m.get(), runs.get()), (11, 2));
        a.set(2);
        assert_eq!((m.get(), runs.get()), (11, 2));
        b.set(12);
        assert_eq!((m.get(), runs.get()), (12, 3));
    });
}

#[test]
fn a_memo_that_stops_being_watched_keeps_its_value_until_a_source_changes() {
    in_root(|| {
        let (s, m, runs) = doubled(1);
        let scope = Scope::new();
        scope.run(|| {
            effect(move || {
                m.get();
            });
        });
        scope.dispose();
        assert!(!s.is_observed() && !m.is_observed());
        assert_eq!((m.get(), runs.get()), (2, 1));

        s.set(2);
        assert_eq!((m.get(), runs.get()), (4, 2));

        let (seen, record) = recorder();
        effect(move || record(m.get()));
        assert_eq!(
            runs.get(),
            2,
            "watching a current memo again does not recompute it"
        );
        s.set(3);
        assert_eq!((seen.borrow().clone(), runs.get()), (vec![4, 6], 3));
    });
}

#[test]
fn unwatched_memos_in_a_disposed_scope_leave_their_sources_unobserved() {
    in_root(|| {
        let s = signal(1);
        let scope = Scope::new();
        let outer = scope.run(|| {
            let inner = memo(move || s.get() + 1);
            memo(move || inner.get() * 2)
        });
        assert_eq!(outer.get(), 4);
        scope.dispose();
        assert!(!s.is_observed() && !outer.is_alive());

        let (runs, bump) = counter();
        effect(move || {
            s.get();
            bump();
        });
        s.set(2);
        assert_eq!(runs.get(), 2);
    });
}

#[test]
fn memo_is_cached_while_an_effect_watches_it() {
    in_root(|| {
        let (s, m, runs) = doubled(2);
        effect(move || {
            m.get();
        });
        assert_eq!((m.get(), m.get_untracked(), runs.get()), (4, 4, 1));
        s.set(3);
        assert_eq!((m.get(), m.get_untracked(), runs.get()), (6, 6, 2));
    });
}

#[test]
fn reading_an_unwatched_memo_leaves_its_sources_unobserved() {
    in_root(|| {
        let s = signal(1);
        let inner = memo(move || s.get() + 1);
        let outer = memo(move || inner.get() * 10);

        assert_eq!(outer.get_untracked(), 20);
        assert!(
            !inner.is_observed() && !s.is_observed(),
            "an untracked read"
        );

        assert_eq!(outer.get(), 20);
        assert!(
            !inner.is_observed() && !s.is_observed(),
            "a tracked read outside any effect"
        );

        let (seen, record) = recorder();
        let trigger = signal(0);
        effect(move || {
            trigger.get();
            record((outer.get_untracked(), untrack(|| outer.get())));
        });
        assert!(!s.is_observed(), "reads an effect does not track");

        s.set(2);
        trigger.set(1);
        assert_eq!(*seen.borrow(), [(20, 20), (30, 30)]);
        assert!(!s.is_observed());
    });
}

#[test]
fn an_unwatched_memo_read_again_in_the_same_batch_is_computed_once() {
    in_root(|| {
        let (s, m, runs) = doubled(1);
        let seen = batch(|| {
            let first = (m.get_untracked(), m.get_untracked());
            s.set(2);
            (first, (m.get_untracked(), m.get()))
        });
        assert_eq!((seen, runs.get()), (((2, 2), (4, 4)), 2));
        assert!(
            !s.is_observed(),
            "and a tracked read lets go once the batch ends"
        );
    });
}

#[test]
fn an_effect_that_peeks_at_a_memo_and_then_watches_it_computes_it_once() {
    in_root(|| {
        let (s, m, runs) = doubled(1);
        let (seen, record) = recorder();
        effect(move || {
            let (first, record) = (m.get_untracked(), record.clone());
            effect(move || record((first, m.get())));
        });
        assert_eq!((seen.borrow().clone(), runs.get()), (vec![(2, 2)], 1));
        assert!(s.is_observed());
    });
}

#[test]
fn a_memo_handed_between_effects_in_one_batch_keeps_its_value() {
    in_root(|| {
        let (s, m, runs) = doubled(1);
        let old = Scope::new();
        old.run(|| {
            effect(move || {
                m.get();
            });
        });
        let (seen, record) = recorder();
        batch(|| {
            old.dispose();
            effect(move || record(m.get()));
        });
        assert_eq!((seen.borrow().clone(), runs.get()), (vec![2], 1));
        s.set(2);
        assert_eq!((seen.borrow().clone(), runs.get()), (vec![2, 4], 2));
    });
}

#[test]
fn a_chain_of_memos_stays_linked_to_its_sources_only_while_an_effect_reads_it() {
    in_root(|| {
        let s = signal(1);
        let (runs, bump) = counter();
        let a = memo(move || s.get() + 1);
        let b = memo(move || {
            bump();
            a.get() * 10
        });
        let c = memo(move || b.get() + 1);
        let (near, far, farther) = (Scope::new(), Scope::new(), Scope::new());
        for (scope, memo) in [(near, a), (far, c), (farther, c)] {
            scope.run(|| {
                effect(move || {
                    memo.get();
                });
            });
        }
        assert!(a.is_observed() && b.is_observed() && c.is_observed());

        far.dispose();
        assert!(
            b.is_observed() && c.is_observed(),
            "one effect still watches `c`"
        );
        farther.dispose();
        assert!(
            !c.is_observed() && !b.is_observed(),
            "unlinking cascades once the last effect is disposed"
        );
        assert!(
            a.is_observed() && s.is_observed(),
            "and stops at `a`, which another effect still watches"
        );
        near.dispose();
        assert!(!a.is_observed() && !s.is_observed());

        let reading = signal(true);
        effect(move || {
            if reading.get() {
                c.get();
            }
        });
        assert!(s.is_observed());
        reading.set(false);
        assert!(
            !c.is_observed() && !s.is_observed(),
            "an effect that stops reading unlinks too"
        );

        s.set(2);
        assert!(!s.is_observed(), "a write does not relink");
        let (seen, record) = recorder();
        effect(move || record(b.get()));
        assert!(
            s.is_observed() && a.is_observed() && b.is_observed(),
            "watching it again relinks"
        );
        s.set(3);
        assert_eq!(*seen.borrow(), [30, 40], "and reads fresh values");
        assert_eq!(runs.get(), 3, "one run each time the value changed");
    });
}

#[test]
fn memo_short_circuits_when_value_unchanged() {
    in_root(|| {
        let s = signal(1);
        let parity = memo(move || s.get() % 2);
        let (runs, bump) = counter();
        effect(move || {
            parity.get();
            bump();
        });
        assert_eq!(runs.get(), 1);
        s.set(3);
        s.set(5);
        assert_eq!(
            runs.get(),
            1,
            "effect must not re-run when memo value is equal"
        );
        s.set(4);
        assert_eq!(runs.get(), 2);
    });
}

#[test]
fn diamond_is_glitch_free_and_runs_once() {
    in_root(|| {
        let a = signal(1);
        let b = memo(move || a.get() + 1);
        let c = memo(move || a.get() * 10);
        let (seen, record) = recorder();
        effect(move || record((b.get(), c.get())));
        a.set(2);
        a.set(3);
        assert_eq!(*seen.borrow(), vec![(2, 10), (3, 20), (4, 30)]);
    });
}

#[test]
fn deep_chain_propagates() {
    in_root(|| {
        let s = signal(0u64);
        let mut m = memo(move || s.get());
        for _ in 0..200 {
            let prev = m;
            m = memo(move || prev.get() + 1);
        }
        let out = Rc::new(Cell::new(0));
        let out2 = out.clone();
        effect(move || out2.set(m.get()));
        assert_eq!(out.get(), 200);
        s.set(5);
        assert_eq!(out.get(), 205);
    });
}

#[test]
fn memo_owned_nodes_are_disposed_on_recompute() {
    in_root(|| {
        let s = signal(0);
        let owned = Rc::new(RefCell::new(Vec::new()));
        let owned2 = owned.clone();
        let m = memo(move || {
            owned2.borrow_mut().push(signal(s.get()));
            s.get()
        });
        for i in 0..10 {
            s.set(i);
            m.get();
        }
        let alive = owned.borrow().iter().filter(|o| o.is_alive()).count();
        assert_eq!(
            (owned.borrow().len(), alive),
            (10, 1),
            "only the latest run's signal survives"
        );
    });
}

#[test]
fn select_notifies_only_when_the_selected_part_changes() {
    in_root(|| {
        let state = signal((1, "a"));
        let number = state.select(|state| state.0);
        let (runs, bump) = counter();
        effect(move || {
            number.get();
            bump();
        });
        state.update(|state| state.1 = "b");
        assert_eq!(runs.get(), 1);
        state.update(|state| state.0 = 2);
        assert_eq!((runs.get(), number.get()), (2, 2));
    });
}

fn doubled(initial: i32) -> (Signal<i32>, ReadSignal<i32>, Rc<Cell<u32>>) {
    let source = signal(initial);
    let (runs, bump) = counter();
    let derived = memo(move || {
        bump();
        source.get() * 2
    });
    (source, derived, runs)
}
