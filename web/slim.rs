// SPDX-License-Identifier: AGPL-3.0-or-later

/// A script without the lines that are only a comment, and without indentation, as the
/// chip's flash is small. Who wrote it and its licence stay.
fn slim(script: &str) -> String {
    let mut out = String::with_capacity(script.len());
    let mut inside = false;
    for line in script.lines().map(str::trim) {
        let starts = !inside && line.starts_with("/*");
        // Something after it on its last line is no comment.
        let whole = !line.contains("*/") || line.ends_with("*/");
        let comment = inside || (starts && whole) || line.starts_with("//");
        inside = (inside || starts) && !line.contains("*/");
        if line.is_empty() || comment && !line.contains("SPDX") && !line.contains("Copyright") {
            continue;
        }
        out += line;
        out.push('\n');
    }
    out
}
