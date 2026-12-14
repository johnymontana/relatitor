use super::NeighbourRead;

#[test]
fn invalidating_a_quiet_read_preserves_a_click_on_another_group() {
    let check = |pending| NeighbourRead::Check {
        g: 1,
        count: 50,
        pending,
    };
    assert_eq!(check(None).invalidate(), None);
    let queued = check(Some(3));
    assert_eq!(queued.invalidate(), Some(queued));
    assert_eq!(NeighbourRead::Append { g: 2, skip: 50 }.invalidate(), None);
}
