use rouge_core::{VirtualItems, VirtualSource, virtual_items};
use rouge_reactive::{KeyOrder, batch, keyed_list, memo, signal};
use std::collections::VecDeque;
use std::rc::Rc;

#[rouge_core::test]
fn a_keyed_list_keys_rows_by_its_own_keys_and_remounts_a_key_inserted_again() {
    let list = keyed_list(|(id, _): &(&'static str, u32)| *id);
    list.extend([("a", 1), ("b", 2)]);
    assert_eq!((list.key(1), list.index_of(&"b")), (Some("b"), Some(1)));
    assert_eq!(list.with_item(1, |(_, plays)| *plays), Some(2));
    let first = list.entry(0);
    batch(|| {
        list.remove(&"a");
        list.prepend(("a", 3));
    });
    assert_eq!(list.key(0), Some("a"), "the key stays the same");
    assert_ne!(list.entry(0), first, "but the entry is a new one");
    assert_eq!(list.with_item(0, |(_, plays)| *plays), Some(3));
}

#[rouge_core::test]
fn indexed_sources_key_rows_by_index_and_lend_their_items() {
    let words = signal(vec!["alpha", "beta"]);
    assert_eq!(
        (words.len(), words.key(1), words.key(2)),
        (2, Some(1), None)
    );
    assert_eq!(words.with_item(1, |word| word.len()), Some(4));
    assert_eq!(words.read_only().with_item(0, |word| *word), Some("alpha"));
    let squares = virtual_items(|| 3, |index| index * index);
    assert_eq!(
        (squares.len(), squares.key(2), squares.key(3)),
        (3, Some(2), None)
    );
    assert_eq!(squares.index_of(&2), Some(2));
    assert_eq!(squares.with_item(2, |square| *square), Some(4));
    assert_eq!(squares.with_item(3, |square| *square), None);
}

#[rouge_core::test]
fn keyed_by_keys_items_from_vec_and_vec_deque_signals() {
    let vec_rows = signal(vec![(10_u32, "ten"), (20, "twenty")]);
    let vec_source = vec_rows.keyed_by(|(id, _)| *id);
    let vec_clone = vec_source.clone();
    let watched = {
        let vec_source = vec_source.clone();
        memo(move || vec_source.index_of(&20))
    };
    assert_eq!(watched.get(), Some(1));
    assert_eq!(vec_source.len(), 2);
    assert_eq!(vec_source.key(0), Some(10));
    assert_eq!(vec_source.key(2), None);
    assert_eq!(vec_source.index_of(&20), Some(1));
    assert_eq!(vec_source.index_of(&99), None);
    assert_eq!(vec_clone.with_item(1, |(_, name)| *name), Some("twenty"));
    vec_rows.update(|rows| rows.insert(0, (5, "five")));
    assert_eq!(watched.get(), Some(2));
    assert_eq!(vec_clone.index_of(&20), Some(2));
    assert_eq!(vec_clone.key(0), Some(5));

    let deque_rows = signal(VecDeque::from([(1_u32, "one"), (2, "two")]));
    let deque_source = deque_rows.keyed_by(|(id, _)| *id);
    let deque_clone = deque_source.clone();
    assert_eq!(deque_source.len(), 2);
    assert_eq!(deque_source.key(1), Some(2));
    assert_eq!(deque_source.index_of(&1), Some(0));
    assert_eq!(deque_clone.with_item(0, |(_, name)| *name), Some("one"));
    deque_rows.update(|rows| rows.push_front((0, "zero")));
    assert_eq!(deque_source.index_of(&1), Some(1));
    assert_eq!(deque_source.index_of(&2), Some(2));
}

#[rouge_core::test]
fn key_order_signals_track_moves_and_new_generations_as_virtual_sources() {
    let order = signal(KeyOrder::new());
    order.update(|order| {
        order.push_back("a");
        order.push_back("b");
        order.push_front("z");
    });
    assert_eq!(order.len(), 3);
    assert_eq!(order.key(0), Some("z"));
    assert_eq!(order.index_of(&"b"), Some(2));
    let first_a = order.entry(1);
    order.update(|order| {
        order.move_to(2, 0);
    });
    assert_eq!(order.key(0), Some("b"));
    assert_eq!(order.index_of(&"b"), Some(0));
    assert_eq!(order.index_of(&"z"), Some(1));
    order.update(|order| {
        order.remove_key(&"a");
        order.push_front("a");
    });
    assert_eq!(order.key(0), Some("a"));
    assert_ne!(order.entry(0), first_a);

    let shared = signal(Rc::new(KeyOrder::from_iter(["x", "y"])));
    assert_eq!(shared.len(), 2);
    assert_eq!(shared.key(1), Some("y"));
    assert_eq!(shared.index_of(&"x"), Some(0));
}
