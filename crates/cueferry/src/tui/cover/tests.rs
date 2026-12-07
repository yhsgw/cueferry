use super::*;
use serde_json::json;

fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    move |k| {
        pairs
            .iter()
            .find(|(n, _)| *n == k)
            .map(|(_, v)| v.to_string())
    }
}

#[test]
fn the_terminals_that_draw_kitty_graphics_are_recognised_and_the_others_are_not() {
    for yes in [
        &[("TERM", "xterm-kitty")][..],
        &[("KITTY_WINDOW_ID", "3")],
        &[("TERM", "xterm-ghostty")],
        &[("TERM_PROGRAM", "WezTerm")],
        &[("TERM_PROGRAM", "ghostty")],
    ] {
        assert!(supports_kitty(&env(yes)), "{yes:?}");
    }
    for no in [
        &[][..],
        &[("TERM", "xterm-256color")],
        &[("TERM_PROGRAM", "iTerm.app")],
        &[("TERM", "linux")],
    ] {
        assert!(!supports_kitty(&env(no)), "{no:?}");
    }
}

#[test]
fn tmux_and_screen_and_the_off_switch_turn_it_off_even_in_kitty() {
    for off in [
        &[("TERM", "xterm-kitty"), ("TMUX", "/tmp/tmux-1/default,1,0")][..],
        &[("KITTY_WINDOW_ID", "3"), ("STY", "1234.pts-0")],
        &[("TERM", "xterm-kitty"), ("CUEFERRY_COVER", "off")],
        &[("TERM", "xterm-kitty"), ("CUEFERRY_COVER", " OFF ")],
    ] {
        assert!(!supports_kitty(&env(off)), "{off:?}");
    }
    assert!(
        supports_kitty(&env(&[("TERM", "xterm-kitty"), ("TMUX", "")])),
        "an empty TMUX is not tmux"
    );
    assert!(supports_kitty(&env(&[
        ("TERM", "xterm-kitty"),
        ("CUEFERRY_COVER", "on")
    ])));
}

fn cover(w: u32, h: u32) -> Cover {
    Cover {
        url: "https://i.scdn.co/image/ab67616d00001e02aaaa".into(),
        width: w,
        height: h,
        rgb: (0..w * h * 3).map(|i| (i % 251) as u8).collect(),
    }
}

/// Split a sequence into its `(keys, payload)` pairs and check the framing.
fn commands(seq: &str) -> Vec<(String, String)> {
    seq.split("\x1b\\")
        .filter(|s| !s.is_empty())
        .map(|s| {
            let body = s
                .strip_prefix("\x1b_G")
                .unwrap_or_else(|| panic!("no APC start: {s:?}"));
            let (keys, payload) = body.split_once(';').unwrap_or((body, ""));
            (keys.to_string(), payload.to_string())
        })
        .collect()
}

#[test]
fn a_cover_is_sent_in_chunks_of_at_most_4096_characters_with_m_set_until_the_last() {
    let seq = place_sequence(&cover(96, 96), COVER_COLS, COVER_ROWS);
    let cmds = commands(&seq);
    assert!(cmds.len() > 1, "96 x 96 x 3 bytes does not fit one chunk");
    let total: usize = cmds.iter().map(|(_, p)| p.len()).sum();
    assert_eq!(total, (96 * 96 * 3_usize).div_ceil(3) * 4);
    for (i, (keys, payload)) in cmds.iter().enumerate() {
        assert!(payload.len() <= 4096, "{}", payload.len());
        let last = i + 1 == cmds.len();
        assert!(
            keys.contains(&format!("m={}", u8::from(!last))),
            "{i}: {keys}"
        );
        if !last {
            assert_eq!(payload.len() % 4, 0, "a non-final chunk is a multiple of 4");
        }
    }
}

#[test]
fn only_the_first_chunk_carries_the_picture_and_placement_keys() {
    let cmds = commands(&place_sequence(&cover(96, 96), 8, 4));
    let first = &cmds[0].0;
    for key in ["a=T", "f=24", "s=96", "v=96", "c=8", "r=4", "C=1", "q=2"] {
        assert!(
            first.split(',').any(|k| k == key),
            "{key} missing in {first}"
        );
    }
    assert!(first.contains(&format!("i={IMAGE_ID}")));
    for (keys, _) in &cmds[1..] {
        assert!(!keys.contains("a=") && !keys.contains("s="), "{keys}");
    }
}

#[test]
fn a_small_cover_is_one_command_with_m_zero() {
    let cmds = commands(&place_sequence(&cover(8, 8), 8, 4));
    assert_eq!(cmds.len(), 1);
    assert!(cmds[0].0.ends_with("m=0"), "{}", cmds[0].0);
}

#[test]
fn the_payload_decodes_back_to_the_pixels() {
    let c = cover(40, 30);
    let cmds = commands(&place_sequence(&c, 8, 4));
    let joined: String = cmds.iter().map(|(_, p)| p.as_str()).collect();
    let back = base64::engine::general_purpose::STANDARD
        .decode(joined)
        .unwrap();
    assert_eq!(back, c.rgb);
}

#[test]
fn delete_names_the_image_and_frees_it_and_never_clears_everything() {
    let d = delete_sequence();
    assert!(d.starts_with("\x1b_G") && d.ends_with("\x1b\\"));
    assert!(
        d.contains("a=d") && d.contains("d=I") && d.contains(&format!("i={IMAGE_ID}")),
        "{d:?}"
    );
    assert!(!d.contains("d=A") && !d.contains("d=a"), "{d:?}");
}

#[test]
fn the_cursor_is_saved_moved_and_restored_around_a_write() {
    assert_eq!(at_cell(0, 0, "X"), "\x1b7\x1b[1;1HX\x1b8");
    assert_eq!(at_cell(3, 5, "X"), "\x1b7\x1b[6;4HX\x1b8");
}

#[test]
fn a_reply_is_accepted_only_when_it_is_what_the_daemon_sends() {
    let ok = |w: u64, h: u64, bytes: usize| {
        json!({"url": "https://i.scdn.co/image/ab67616d00001e02aaaa", "width": w, "height": h,
               "data": base64::engine::general_purpose::STANDARD.encode(vec![1u8; bytes])})
    };
    let c = Cover::from_reply(&ok(4, 2, 24)).unwrap();
    assert_eq!((c.width, c.height, c.rgb.len()), (4, 2, 24));
    assert!(
        Cover::from_reply(&ok(4, 2, 23)).is_none(),
        "the length must be w * h * 3"
    );
    assert!(Cover::from_reply(&ok(0, 2, 0)).is_none());
    assert!(
        Cover::from_reply(&ok(500, 500, 750_000)).is_none(),
        "a picture larger than 128 px is dropped"
    );
    assert!(
        Cover::from_reply(&json!({"width": 1, "height": 1, "data": "!!!", "url": "u"})).is_none()
    );
    assert!(Cover::from_reply(&json!({})).is_none());
}

#[test]
fn a_picture_is_sent_once_and_not_again_while_nothing_changes() {
    let mut p = Painter::default();
    let c = cover(8, 8);
    assert_eq!(p.sync(None, (100, 24)), "", "nothing wanted, nothing shown");
    let first = p.sync(Some(&c), (100, 24));
    assert!(first.contains("a=T") && !first.contains("a=d"), "{first:?}");
    assert_eq!(p.sync(Some(&c), (100, 24)), "");
    assert_eq!(p.sync(Some(&c), (100, 24)), "");
}

#[test]
fn another_cover_replaces_the_picture_and_losing_it_deletes_it() {
    let mut p = Painter::default();
    let a = cover(8, 8);
    let mut b = cover(8, 8);
    b.url = "https://i.scdn.co/image/ab67616d00001e02bbbb".into();
    p.sync(Some(&a), (100, 24));
    let swap = p.sync(Some(&b), (100, 24));
    assert!(
        swap.starts_with(&delete_sequence()) && swap.contains("a=T"),
        "{swap:?}"
    );
    assert_eq!(p.sync(None, (100, 24)), delete_sequence());
    assert_eq!(p.sync(None, (100, 24)), "", "once");
}

#[test]
fn a_resize_puts_the_picture_back_even_when_its_corner_did_not_move() {
    let mut p = Painter::default();
    let c = cover(8, 8);
    p.sync(Some(&c), (80, 24));
    let after = p.sync(Some(&c), (100, 24));
    assert!(
        after.starts_with(&delete_sequence()) && after.contains("a=T"),
        "{after:?}"
    );
    // The draw loop also invalidates on a resize event (the terminal may have cleared its graphics).
    p.invalidate();
    let again = p.sync(Some(&c), (100, 24));
    assert!(
        again.starts_with(&delete_sequence()) && again.contains("a=T"),
        "{again:?}"
    );
    assert_eq!(p.sync(Some(&c), (100, 24)), "");
}

#[test]
fn invalidating_with_nothing_wanted_still_deletes_what_may_be_left_behind() {
    let mut p = Painter::default();
    p.sync(Some(&cover(8, 8)), (80, 24));
    p.invalidate();
    assert_eq!(p.sync(None, (80, 24)), delete_sequence());
    assert_eq!(p.sync(None, (80, 24)), "");
}

#[test]
fn leaving_deletes_the_picture_only_if_there_is_one() {
    let mut p = Painter::default();
    assert_eq!(p.clear(), "");
    p.sync(Some(&cover(8, 8)), (80, 24));
    assert_eq!(p.clear(), delete_sequence());
    assert_eq!(p.clear(), "");
}
