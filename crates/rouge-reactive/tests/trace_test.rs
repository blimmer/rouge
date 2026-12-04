use rouge_reactive::testing::in_root;
use rouge_reactive::{
    TraceKind, effect, memo, observer, run_once, signal, start_trace, take_stale_reads, take_trace,
    untrack,
};
use std::cell::Cell;
use std::rc::Rc;

#[test]
fn a_trace_records_each_write_and_the_computations_it_caused_in_order() {
    in_root(|| {
        let source = signal(1);
        let doubled = memo(move || source.get() * 2);
        effect(move || {
            doubled.get();
        });
        start_trace();
        source.set(2);
        let trace = take_trace();
        let kinds: Vec<TraceKind> = trace.iter().map(|event| event.kind).collect();
        assert_eq!(
            kinds,
            [TraceKind::Wrote, TraceKind::Memo, TraceKind::Effect]
        );
        assert_eq!(trace[0].node, source.id());
        assert_eq!(trace[1].node, doubled.id());
        assert_eq!(trace[1].cause, Some(source.id()));
        assert_eq!(trace[2].cause, Some(doubled.id()));
        source.set(3);
        assert!(take_trace().is_empty(), "taking a trace stops it");
    });
}

#[cfg(debug_assertions)]
#[test]
fn traced_nodes_carry_the_line_that_made_them() {
    in_root(|| {
        let line = line!() + 1;
        let source = signal(1);
        effect(move || {
            source.get();
        });
        start_trace();
        source.set(2);
        let trace = take_trace();
        let made = trace[0].at.map(|at| (at.file(), at.line()));
        assert_eq!(made, Some((file!(), line)));
        assert_eq!(
            trace[0].to_string(),
            format!("signal written ({}:{line})", file!())
        );
        assert!(trace[1].to_string().starts_with("effect ran ("));
    });
}

#[test]
fn the_running_computation_is_known_while_it_runs() {
    in_root(|| {
        assert_eq!(observer(), None);
        let seen = Rc::new(Cell::new(None));
        let inside = seen.clone();
        effect(move || inside.set(observer()));
        assert!(seen.get().is_some());
        assert_eq!(observer(), None);
    });
}

#[test]
fn a_tracked_read_in_run_once_code_is_stale_until_a_computation_or_untrack_takes_over() {
    in_root(|| {
        let source = signal(1);
        source.get();
        assert!(take_stale_reads().is_empty(), "outside run-once code");
        let line = line!() + 2;
        run_once(|| {
            source.get();
            source.get_untracked();
            untrack(|| source.get());
            effect(move || {
                source.get();
            });
            let derived = memo(move || source.get());
            derived.get_untracked();
        });
        let stale: Vec<_> = take_stale_reads()
            .into_iter()
            .map(|at| (at.file(), at.line()))
            .collect();
        assert_eq!(stale, [(file!(), line)]);
        assert_eq!(take_stale_reads().len(), 0);
    });
}

#[test]
fn the_same_line_is_reported_once() {
    in_root(|| {
        let source = signal(1);
        run_once(|| {
            for _ in 0..3 {
                source.get();
            }
        });
        assert_eq!(take_stale_reads().len(), 1);
    });
}
