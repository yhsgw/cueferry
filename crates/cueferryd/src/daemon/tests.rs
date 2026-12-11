use super::*;

fn state(control: Option<&str>) -> Value {
    let mut v = json!({"queue": [{"uri": "spotify:track:a"}, {"uri": "spotify:track:b"}]});
    if let Some(c) = control {
        v["control"] = json!(c);
    }
    v
}

#[test]
fn a_row_matches_only_by_position_and_uri() {
    let s = state(None);
    assert!(queue_row_is(&s, false, 1, "spotify:track:b"));
    assert!(!queue_row_is(&s, false, 0, "spotify:track:b"));
    assert!(!queue_row_is(&s, false, 5, "spotify:track:b"));
    assert!(!queue_row_is(&json!({}), false, 0, "spotify:track:a"));
    assert!(!queue_row_is(
        &json!({"queue": null}),
        false,
        0,
        "spotify:track:a"
    ));
}

#[test]
fn a_queue_from_another_target_than_the_one_chosen_is_not_a_match() {
    // The screen shows the remote device's queue, but the skips would go to Soloist (or the reverse).
    let remote_state = state(Some("remote"));
    assert!(queue_row_is(&remote_state, true, 0, "spotify:track:a"));
    assert!(!queue_row_is(&remote_state, false, 0, "spotify:track:a"));
    let soloist_state = state(Some("soloist"));
    assert!(queue_row_is(&soloist_state, false, 0, "spotify:track:a"));
    assert!(!queue_row_is(&soloist_state, true, 0, "spotify:track:a"));
}

#[test]
fn a_row_without_a_uri_cannot_be_checked_so_it_never_matches() {
    let s = json!({"queue": [{"uri": "", "name": ""}]});
    assert!(!queue_row_is(&s, false, 0, ""));
}
