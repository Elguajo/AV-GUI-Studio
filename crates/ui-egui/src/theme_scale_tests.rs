//! The type, radius and spacing scales in `theme`, and a guard that interface code takes its sizes
//! from them instead of writing numbers of its own.

use std::path::{Path, PathBuf};

use crate::theme::{margin, margin_xy, radius, space, text_size};

#[test]
fn the_type_scale_rises_in_whole_points_from_ui3_body_text() {
    let scale = [text_size::MICRO, text_size::SMALL, text_size::BODY, text_size::MEDIUM, text_size::LARGE, text_size::TITLE, text_size::DISPLAY];
    assert!(scale.windows(2).all(|w| w[0] < w[1]), "each size above the last: {scale:?}");
    assert!(scale.iter().all(|s| s.fract() == 0.0), "whole points: {scale:?}");
    assert_eq!(text_size::BODY, 11.0, "UI3's body text");
    assert_eq!(text_size::LARGE, 13.0, "UI3's large body text");
}

#[test]
fn radii_rise_to_round() {
    let scale = [radius::SMALL, radius::MEDIUM, radius::CARD, radius::LARGE, radius::FULL];
    assert!(scale.windows(2).all(|w| w[0] < w[1]), "{scale:?}");
}

#[test]
fn spacing_rises_on_the_two_point_grid_and_margins_keep_it() {
    let scale = [space::XXS, space::XS, space::S, space::M, space::L, space::XL, space::XXL, space::XXXL, space::HUGE];
    assert!(scale.windows(2).all(|w| w[0] < w[1]), "{scale:?}");
    assert!(scale.iter().all(|s| s % 2.0 == 0.0), "{scale:?}");
    // Every step fits a margin's i8 exactly.
    for s in scale {
        assert_eq!(f32::from(margin(s).left), s);
        assert_eq!(f32::from(margin_xy(s, space::XS).top), space::XS);
    }
}

/// Calls whose size argument must come from the scales: the call, then which arguments to check
/// (`None`: all of them).
const SIZED_CALLS: &[(&str, Option<usize>)] = &[
    ("regular(", Some(0)),
    ("semibold(", Some(0)),
    ("brand(", Some(0)),
    ("FontId::new(", Some(0)),
    ("FontId::proportional(", Some(0)),
    ("FontId::monospace(", Some(0)),
    ("CornerRadius::same(", Some(0)),
    ("add_space(", Some(0)),
    ("Margin::same(", Some(0)),
    ("Margin::symmetric(", None),
    ("item_spacing = vec2(", None),
    ("item_spacing = egui::vec2(", None),
];

/// Assignments whose value must come from the scales.
const SIZED_ASSIGNMENTS: &[&str] = &["item_spacing.x = ", "item_spacing.y = "];

/// Files left out: the scales themselves, tests, and the presenter's drawing of a device to scale
/// (its radii follow the device's proportions, not the interface).
fn skipped(rel: &str) -> bool {
    rel == "theme.rs" || rel == "present/device.rs" || rel.ends_with("_tests.rs") || rel.ends_with("/tests.rs") || rel == "tests.rs"
}

/// A number written in the code (`8`, `8.0`, `-4.0`), other than zero: zero is no size.
fn nonzero_literal(arg: &str) -> bool {
    let a = arg.trim().trim_end_matches("f32").trim_end_matches("_u8").trim_end_matches("u8");
    a.parse::<f64>().is_ok_and(|v| v != 0.0)
}

/// The text between the bracket that opens at `start` and the one that closes it.
fn arguments(line: &str, start: usize) -> &str {
    let mut depth = 0;
    for (i, c) in line[start..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => return &line[start..start + i],
            ')' => depth -= 1,
            _ => {}
        }
    }
    &line[start..]
}

/// Top-level arguments of an argument list (commas inside brackets do not split).
fn split_arguments(args: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut from) = (0, 0);
    for (i, c) in args.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                out.push(&args[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(&args[from..]);
    out
}

/// Sizes written as numbers in `source`, as `line: text`.
fn literal_sizes(source: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (n, line) in source.lines().enumerate() {
        let code = line.split("//").next().unwrap_or("");
        for (call, which) in SIZED_CALLS {
            for (at, _) in code.match_indices(call) {
                // `regular(` inside a longer name (`irregular(`) is something else.
                if code[..at].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_') {
                    continue;
                }
                let args = split_arguments(arguments(code, at + call.len()));
                let checked: Vec<&str> = match which {
                    Some(i) => args.get(*i).copied().into_iter().collect(),
                    None => args,
                };
                if checked.iter().any(|a| nonzero_literal(a)) {
                    found.push(format!("{}: {}", n + 1, line.trim()));
                }
            }
        }
        for assignment in SIZED_ASSIGNMENTS {
            for (at, _) in code.match_indices(assignment) {
                let value = code[at + assignment.len()..].split(';').next().unwrap_or("");
                if nonzero_literal(value) {
                    found.push(format!("{}: {}", n + 1, line.trim()));
                }
            }
        }
    }
    found
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn the_guard_finds_sizes_written_as_numbers() {
    let src = "p.text(c, a, s, regular(11.5), col);\nui.add_space(8.0); ui.add_space(space::M);\n\
               let r = CornerRadius::same(4);\nlet z = CornerRadius::same(0);\n\
               ui.spacing_mut().item_spacing.x = 6.0;\nui.spacing_mut().item_spacing = vec2(0.0, 0.0);\n\
               Margin::symmetric(16, 0)\nirregular(4.0)\n// regular(12.0) in a comment\nsemibold(size)";
    let found = literal_sizes(src);
    let lines: Vec<&str> = found.iter().map(|f| f.split(':').next().unwrap_or("")).collect();
    assert_eq!(lines, ["1", "2", "3", "5", "7"], "{found:#?}");
}

#[test]
fn interface_code_takes_text_sizes_radii_and_spacing_from_the_scales() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&root, &mut files);
    assert!(files.len() > 100, "the sources were found under {}", root.display());
    let mut found = Vec::new();
    for f in files {
        let rel = f.strip_prefix(&root).unwrap_or(&f).to_string_lossy().replace('\\', "/");
        if skipped(&rel) {
            continue;
        }
        let source = std::fs::read_to_string(&f).unwrap_or_default();
        found.extend(literal_sizes(&source).into_iter().map(|l| format!("{rel}:{l}")));
    }
    assert!(
        found.is_empty(),
        "take these sizes from theme::text_size, theme::radius or theme::space (or name a drawing's own size in a constant):\n{}",
        found.join("\n")
    );
}
