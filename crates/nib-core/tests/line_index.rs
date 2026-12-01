use nib_core::{Buffer, Position};

#[test]
fn cjk_and_ascii_share_character_positions() {
    let buffer = Buffer::from_text("第一行\nsecond line\n第三行");
    assert_eq!(buffer.len_lines(), 3);
    assert_eq!(buffer.line_text(0).as_deref(), Some("第一行"));
    assert_eq!(buffer.line_text(1).as_deref(), Some("second line"));
    assert_eq!(buffer.char_to_position(4), Some(Position::new(1, 0)));
    assert_eq!(buffer.position_to_char(Position::new(2, 2)), Some(18));
}

#[test]
fn replacement_can_join_lines() {
    let mut buffer = Buffer::from_text("a\nb\nc");
    buffer.replace_range(1..2, "").unwrap();
    assert_eq!(buffer.to_string(), "ab\nc");
    assert_eq!(buffer.len_lines(), 2);
}
