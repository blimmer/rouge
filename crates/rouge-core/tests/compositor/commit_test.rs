use rouge_core::testing::TestResult;
use rouge_core::{Commit, Credit, Frame};

#[test]
fn a_credit_numbers_each_commit_and_returns_when_the_last_is_acknowledged() -> TestResult {
    let mut credit = Credit::default();
    assert!(credit.available());
    let _first = credit.send(Commit::default());
    assert!(!credit.available());
    credit.acknowledge(&shown(1));
    assert!(credit.available());
    let _second = credit.send(Commit::default());
    credit.acknowledge(&shown(1));
    assert!(
        !credit.available(),
        "an older acknowledgement does not count"
    );
    credit.acknowledge(&shown(2));
    assert!(credit.available());
    Ok(())
}

#[test]
fn a_required_commit_is_sent_while_another_is_in_flight_and_its_answer_covers_both() -> TestResult {
    let mut credit = Credit::default();
    let _stale = credit.send(Commit::default());
    credit.require();
    assert!(credit.due());
    assert!(credit.available(), "a required commit need not wait");
    let _required = credit.send(Commit::default());
    assert!(!credit.due());
    assert!(
        !credit.available(),
        "and once it is sent, the next one does"
    );
    credit.acknowledge(&shown(2));
    credit.acknowledge(&shown(1));
    assert!(
        credit.available() && credit.settled(),
        "a late answer to the older commit changes nothing"
    );
    Ok(())
}

#[test]
fn a_required_commit_is_due_until_sent_and_settled_once_it_is_acknowledged() -> TestResult {
    let mut credit = Credit::default();
    let _before = credit.send(Commit::default());
    credit.require();
    assert!(credit.due());
    credit.acknowledge(&shown(1));
    assert!(
        !credit.settled(),
        "acknowledged, but laid out before it was required"
    );
    let _carrying = credit.send(Commit::default());
    assert!(!credit.due());
    assert!(!credit.settled());
    credit.acknowledge(&shown(2));
    assert!(credit.settled());
    Ok(())
}

fn shown(seq: u64) -> Frame {
    Frame {
        seq,
        size: (100, 100),
        composite: None,
    }
}
