use imara_diff::{Algorithm, Diff, InternedInput};
use std::ops::Range;

const MIN_BUDGET: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Hunk {
    pub(crate) old: Range<usize>,
    pub(crate) new: Range<usize>,
}

pub(crate) fn line_diff(old: &str, new: &str) -> Vec<Hunk> {
    if old == new {
        return Vec::new();
    }
    let (old, new) = (format!("\n{old}"), format!("\n{new}"));
    let (old_bounds, new_bounds) = (bounds(&old), bounds(&new));
    let mut input = InternedInput::default();
    input.update_before(tokens(&old, &old_bounds));
    input.update_after(tokens(&new, &new_bounds));
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_no_heuristic(&input);
    let hunks: Vec<_> = diff.hunks().collect();
    let kept = input.before.len() - diff.count_removals() as usize;
    if hunks.len() > MIN_BUDGET && hunks.len() * 2 > kept {
        return trim(&old, &new, 0..old.len(), 0..new.len())
            .into_iter()
            .collect();
    }
    let span = |bounds: &[usize], range: Range<u32>| {
        bounds[range.start as usize]..bounds[range.end as usize]
    };
    hunks
        .into_iter()
        .filter_map(|hunk| {
            let (a, b) = (
                span(&old_bounds, hunk.before),
                span(&new_bounds, hunk.after),
            );
            trim(&old, &new, a, b)
        })
        .collect()
}

fn bounds(text: &str) -> Vec<usize> {
    let mut bounds: Vec<usize> = text.match_indices('\n').map(|(at, _)| at).collect();
    bounds.push(text.len());
    bounds
}

fn tokens<'a>(text: &'a str, bounds: &'a [usize]) -> impl Iterator<Item = &'a str> {
    bounds.windows(2).map(|pair| &text[pair[0]..pair[1]])
}

fn trim(old: &str, new: &str, a: Range<usize>, b: Range<usize>) -> Option<Hunk> {
    let (left, right) = (&old[a.clone()], &new[b.clone()]);
    let limit = left.len().min(right.len());
    let mut prefix = common(left.bytes(), right.bytes()).min(limit);
    while !left.is_char_boundary(prefix) || !right.is_char_boundary(prefix) {
        prefix -= 1;
    }
    let mut suffix = common(left.bytes().rev(), right.bytes().rev()).min(limit - prefix);
    while !left.is_char_boundary(left.len() - suffix)
        || !right.is_char_boundary(right.len() - suffix)
    {
        suffix -= 1;
    }
    let real = |range: Range<usize>| match range.start {
        0 => range,
        start => start - 1..range.end - 1,
    };
    let old = real(a.start + prefix..a.end - suffix);
    let new = real(b.start + prefix..b.end - suffix);
    (!old.is_empty() || !new.is_empty()).then_some(Hunk { old, new })
}

fn common(left: impl Iterator<Item = u8>, right: impl Iterator<Item = u8>) -> usize {
    left.zip(right).take_while(|(a, b)| a == b).count()
}
