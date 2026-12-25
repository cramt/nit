//! Columns as JavaScript counts them. tree-sitter reports byte columns over UTF-8; nit's UI and
//! the wasm engine count UTF-16 units.

use tree_sitter::Point;

/// Saturating: a file with more than `u32::MAX` rows or columns is not one nit can show.
pub(crate) fn to_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The UTF-16 column of the position at `byte`, whose byte column is `point.column`.
pub(crate) fn utf16_col(source: &str, byte: usize, point: Point) -> u32 {
    let prefix = byte
        .checked_sub(point.column)
        .and_then(|line_start| source.get(line_start..byte));
    match prefix {
        // Almost every line: ASCII, where bytes and UTF-16 units are the same count.
        Some(prefix) if !prefix.is_ascii() => to_u32(prefix.encode_utf16().count()),
        _ => to_u32(point.column),
    }
}

/// The UTF-16 offset of byte offset `byte` in `line`.
pub(crate) fn utf16_at(line: &str, byte: usize) -> u32 {
    match line.get(..byte) {
        Some(prefix) if prefix.is_ascii() => to_u32(byte),
        Some(prefix) => to_u32(prefix.encode_utf16().count()),
        // Past the end or inside a character: count what is whole.
        None => to_u32(
            String::from_utf8_lossy(&line.as_bytes()[..byte.min(line.len())])
                .encode_utf16()
                .count(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_utf16_units_before_the_position() {
        let source = "a\nconst s = \"日本😀\"; x";
        let byte = source.len() - 1;
        let column = byte - 2;
        let col = utf16_col(source, byte, Point { row: 1, column });
        assert_eq!(col, 18);
        assert_eq!(utf16_col("abc", 2, Point { row: 0, column: 2 }), 2);
    }
}
