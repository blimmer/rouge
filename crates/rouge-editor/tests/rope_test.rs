mod support;

use rouge_editor::{Bias, EditError, Point, Rope, Utf16Point};
use std::iter::once;
use std::ops::Range;
use support::{Rng, TestResult};

#[test]
fn rope_handles_crlf_chunk_boundaries_and_nested_slices() -> TestResult {
    let mut rope = Rope::from("0123456789abcde\r");
    rope.push_str("\nhello🦀\rworld\nlast");
    assert!(rope.eq_str("0123456789abcde\r\nhello🦀\rworld\nlast"));
    assert_eq!(rope.line_count(), 4);
    assert_eq!(rope.line_range(0)?, 0..15);
    assert_eq!(rope.line_range(1)?, 17..26);
    assert_eq!(rope.line_range(2)?, 27..32);
    assert_eq!(rope.line_range(3)?, 33..37);
    assert_eq!(rope.to_point(16), Err(EditError::InvalidPoint));
    assert_eq!(rope.clip_offset(16, Bias::Left), 15);
    assert_eq!(rope.clip_offset(16, Bias::Right), 17);

    let sub1 = rope.slice(10..30)?;
    assert_eq!(sub1.to_string(), "abcde\r\nhello🦀\rwor");
    assert_eq!(sub1.line_count(), 3);
    assert_eq!(sub1.line_range(0)?, 0..5);
    assert_eq!(sub1.line_range(1)?, 7..16);
    assert_eq!(sub1.line_range(2)?, 17..20);

    let sub2 = sub1.slice(5..18)?;
    assert_eq!(sub2.to_string(), "\r\nhello🦀\rw");
    assert_eq!(sub2.line_count(), 3);
    assert_eq!(sub2.line_range(0)?, 0..0);
    assert_eq!(sub2.line_range(1)?, 2..11);
    assert_eq!(sub2.line_range(2)?, 12..13);
    assert_eq!(sub2.to_utf16_point(11)?, Utf16Point::new(1, 7));
    assert_eq!(sub2.to_offset(Utf16Point::new(1, 7))?, 11);

    Ok(())
}

#[test]
fn rope_matches_str_model_across_500_random_edits() -> TestResult {
    let alphabet = [
        "a",
        "bc",
        "é",
        "α",
        "🦀",
        "\t",
        "\n",
        "\r",
        "\r\n",
        "hello\r\nworld",
    ];
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut rope = Rope::new();
    let mut model = String::new();

    for step in 0..520 {
        let op = rng.below(4);
        match op {
            0 => {
                let sample = alphabet[rng.below(alphabet.len())];
                rope.push_str(sample);
                model.push_str(sample);
            }
            1 => {
                let start = random_boundary(&model, &mut rng);
                let end = random_boundary(&model, &mut rng);
                let (lo, hi) = if start <= end {
                    (start, end)
                } else {
                    (end, start)
                };
                let insert = alphabet[rng.below(alphabet.len())];
                rope.replace(lo..hi, insert)?;
                model.replace_range(lo..hi, insert);
            }
            2 => {
                let extra_str = alphabet[rng.below(alphabet.len())].repeat(1 + rng.below(4));
                rope.append(Rope::from(extra_str.as_str()));
                model.push_str(&extra_str);
            }
            _ => {
                if !model.is_empty() {
                    let start = random_boundary(&model, &mut rng);
                    let end = random_boundary(&model, &mut rng);
                    let (lo, hi) = if start <= end {
                        (start, end)
                    } else {
                        (end, start)
                    };
                    rope = rope.slice(lo..hi)?;
                    model = model[lo..hi].to_owned();
                }
            }
        }

        if step % 10 == 0 || step > 500 {
            verify_equivalence(&rope, &model)?;
        }
    }
    verify_equivalence(&rope, &model)?;
    Ok(())
}

#[test]
fn byte_point_and_utf16_positions_are_checked_accurately() -> TestResult {
    let text = Rope::from("a🦀\r\né\rb\n");
    assert_eq!(text.line_count(), 4);
    assert_eq!(text.longest_line(), (0, 5));
    assert_eq!(text.line_range(3)?, 12..12);
    assert_eq!(text.line_range(4), Err(EditError::InvalidPoint));
    assert_eq!(Rope::new().line_range(0)?, 0..0);
    assert_eq!(text.to_utf16_point(6), Err(EditError::InvalidPoint));
    assert_eq!(text.to_point(6), Err(EditError::InvalidPoint));
    assert_eq!(text.to_utf16_point(2), Err(EditError::InvalidRange));
    for (line, column) in [(0, 2), (0, 4), (1, 2), (3, 1), (4, 0), (0, usize::MAX)] {
        let point = Utf16Point { line, column };
        assert_eq!(text.to_offset(point), Err(EditError::InvalidPoint));
    }
    assert!(text.slice(0..usize::MAX).is_err());
    assert!(text.slice(2..5).is_err());
    assert_eq!(text.slice(1..7)?.chunks().collect::<String>(), "🦀\r\n");
    Ok(())
}

#[test]
fn slices_expose_line_metrics_relative_to_their_own_text() -> TestResult {
    let text = "🙂\r\na\r\nb\r";
    let rope = Rope::from(text);
    for start in 0..=text.len() {
        for end in start..=text.len() {
            let Some(sub) = text.get(start..end) else {
                continue;
            };
            let (slice, flat) = (rope.slice(start..end)?, Rope::from(sub));
            assert_eq!(slice.line_count(), flat.line_count(), "{start}..{end}");
            for offset in 0..=sub.len() {
                let point = flat.to_utf16_point(offset);
                assert_eq!(slice.to_utf16_point(offset), point, "{start}..{end}");
                if let Ok(point) = point {
                    assert_eq!(slice.to_offset(point)?, offset, "{start}..{end}");
                }
            }
        }
    }
    Ok(())
}

#[test]
fn metrics_cover_a_multi_chunk_text() -> TestResult {
    let line = "α🙂\r\n";
    let text = Rope::from(line.repeat(20_000));
    assert!(text.chunks().count() > 1);
    assert_eq!(text.line_count(), 20_001);
    let middle = line.len() * 10_000;
    let point = Utf16Point::new(10_000, 3);
    assert_eq!(text.to_offset(point)?, middle + 6);
    assert_eq!(text.to_utf16_point(middle + 6)?, point);
    assert_eq!(text.line_range(10_000)?, middle..middle + 6);
    Ok(())
}

#[test]
fn wide_chunks_crlf_append_and_failed_replace_preserve_invariants() -> TestResult {
    let prefix_128 = format!("{}\r", "a".repeat(127));
    let suffix_128 = format!(
        "\n{}🦀é{}\r\n{}",
        "b".repeat(70),
        "c".repeat(40),
        "d".repeat(90)
    );
    let expected = format!("{prefix_128}{suffix_128}");

    let mut via_push = Rope::from(prefix_128.as_str());
    via_push.push_str(&suffix_128);
    verify_equivalence(&via_push, &expected)?;

    let mut via_append = Rope::from(prefix_128.as_str());
    via_append.append(Rope::from(suffix_128.as_str()));
    verify_equivalence(&via_append, &expected)?;

    assert_eq!(via_append.to_point(128), Err(EditError::InvalidPoint));
    assert_eq!(via_append.clip_offset(128, Bias::Left), 127);
    assert_eq!(via_append.clip_offset(128, Bias::Right), 129);
    assert_eq!(
        via_append.clip_offset(Utf16Point::new(1, 71), Bias::Left),
        129 + 70
    );
    assert_eq!(
        via_append.clip_offset(Utf16Point::new(1, 71), Bias::Right),
        129 + 74
    );
    assert_eq!(
        via_append.clip_offset(Point::new(1, 72), Bias::Left),
        129 + 70
    );
    assert_eq!(
        via_append.clip_offset(Point::new(1, 72), Bias::Right),
        129 + 74
    );

    let snapshot = via_append.clone();
    assert_eq!(
        via_append.replace(129 + 71..129 + 74, "x"),
        Err(EditError::InvalidRange)
    );
    assert_eq!(
        via_append.replace(129 + 70..129 + 72, "x"),
        Err(EditError::InvalidRange)
    );
    assert_eq!(via_append, snapshot);

    via_append.replace(127..129, "\r\n")?;
    assert_eq!(via_append, snapshot);

    let p = Point::new(2, 5) + Point::new(0, 3);
    assert_eq!(p, Point::new(2, 8));
    assert_eq!(p - Point::new(2, 5), Point::new(0, 3));
    let u = Utf16Point::new(1, 4) + Utf16Point::new(2, 3);
    assert_eq!(u, Utf16Point::new(3, 3));
    assert_eq!(u - Utf16Point::new(1, 4), Utf16Point::new(2, 3));

    Ok(())
}

#[test]
fn appending_ropes_of_very_different_sizes_keeps_text_in_order() -> TestResult {
    let large = "α🙂 line\r\n".repeat(5_000);
    let mut rope = Rope::from(large.as_str());
    let mut model = large.clone();
    for step in 0..200 {
        let small = format!("<{step}>\n");
        let mut prefix = Rope::from(small.as_str());
        prefix.append(rope);
        rope = prefix;
        model.insert_str(0, &small);
        rope.append(Rope::from(small.as_str()));
        model.push_str(&small);
    }
    let mut tiny = Rope::from("start\n");
    tiny.append(rope.clone());
    rope.append(Rope::from(large.as_str()));
    assert!(rope.eq_str(&format!("{model}{large}")));
    assert!(tiny.eq_str(&format!("start\n{model}")));
    assert_eq!(tiny.line_count(), model.matches('\n').count() + 2);
    assert_eq!(tiny.to_offset(Point::new(1, 0))?, "start\n".len());
    Ok(())
}

#[test]
fn equality_tolerates_chunk_boundaries_inside_the_other_texts_chars() {
    let ascii = "a".repeat(302);
    let rope = Rope::from(ascii.as_str());
    for split in 0..=300 {
        let other = format!("{}é{}", "a".repeat(split), "a".repeat(300 - split));
        assert!(!rope.eq_str(&other), "eq_str at {split}");
        assert_ne!(rope, Rope::from(other.as_str()), "eq at {split}");
    }
}

fn random_boundary(s: &str, rng: &mut Rng) -> usize {
    let boundaries: Vec<usize> = s
        .char_indices()
        .map(|(i, _)| i)
        .chain(once(s.len()))
        .collect();
    boundaries[rng.below(boundaries.len())]
}

fn model_lines(text: &str) -> Vec<Range<usize>> {
    let raw = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    let mut idx = 0;
    while idx < raw.len() {
        match raw[idx] {
            b'\r' => {
                lines.push(start..idx);
                idx += 1;
                if idx < raw.len() && raw[idx] == b'\n' {
                    idx += 1;
                }
                start = idx;
            }
            b'\n' => {
                lines.push(start..idx);
                idx += 1;
                start = idx;
            }
            _ => idx += 1,
        }
    }
    lines.push(start..raw.len());
    lines
}

fn verify_equivalence(rope: &Rope, model: &str) -> TestResult {
    assert!(rope.eq_str(model));
    assert_eq!(rope.len_bytes(), model.len());
    assert_eq!(rope.len_chars(), model.chars().count());
    assert_eq!(
        rope.len_utf16(),
        model.chars().map(char::len_utf16).sum::<usize>()
    );
    assert_eq!(rope.chunks().collect::<String>(), model);

    let lines = model_lines(model);
    assert_eq!(rope.line_count(), lines.len());
    for (line_idx, expected_range) in lines.iter().enumerate() {
        assert_eq!(rope.line_range(line_idx)?, *expected_range);
        let slice = &model[expected_range.clone()];
        let mut utf16_col = 0usize;
        for (rel_byte, ch) in slice.char_indices() {
            let abs_byte = expected_range.start + rel_byte;
            let pt = Point::new(line_idx, rel_byte);
            let u16_pt = Utf16Point::new(line_idx, utf16_col);
            assert_eq!(rope.to_point(abs_byte)?, pt);
            assert_eq!(rope.to_offset(pt)?, abs_byte);
            assert_eq!(rope.to_utf16_point(abs_byte)?, u16_pt);
            assert_eq!(rope.to_offset(u16_pt)?, abs_byte);
            assert_eq!(rope.clip_offset(abs_byte, Bias::Left), abs_byte);
            assert_eq!(rope.clip_point(pt, Bias::Left), pt);
            utf16_col += ch.len_utf16();
        }
        let end_pt = Point::new(line_idx, expected_range.len());
        let end_u16 = Utf16Point::new(line_idx, utf16_col);
        assert_eq!(rope.to_point(expected_range.end)?, end_pt);
        assert_eq!(rope.to_offset(end_pt)?, expected_range.end);
        assert_eq!(rope.to_utf16_point(expected_range.end)?, end_u16);
        assert_eq!(rope.to_offset(end_u16)?, expected_range.end);
    }
    Ok(())
}
