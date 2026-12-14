use super::{NeighbourJob, NeighbourRead};

#[test]
fn invalidating_a_quiet_read_preserves_a_click_on_another_group() {
    let check = NeighbourJob::Reading(NeighbourRead::Check { g: 1, count: 50 });
    assert_eq!(check.invalidate(), None);
    let queued = NeighbourJob::Cancelling {
        checking: 1,
        requested: 3,
    };
    assert_eq!(queued.invalidate(), Some(queued));
    assert_eq!(queued.loading(), Some(3));
    assert_eq!(queued.group(), 1);
    assert_eq!(
        NeighbourJob::Reading(NeighbourRead::Append { g: 2, skip: 50 }).invalidate(),
        None
    );
}
