use gpui::TestAppContext;

use super::Rig;

#[gpui::test]
fn pin_a_manual_update_check_says_updates_are_turned_off(cx: &mut TestAppContext) {
    if super::ran_in_its_own_home(pin_a_manual_update_check_says_updates_are_turned_off) {
        return;
    }
    let mut rig = Rig::mount(cx);

    rig.act(|app, _, cx| app.request_update_check(cx));

    assert_eq!(rig.toasts(), ["Updates are turned off in this build"]);
    let app = rig.app.clone();
    let (checking, status) = rig.cx.update(|_, cx| {
        let state = &app.read(cx).self_update;
        (state.manual_check.is_some(), state.update_status.clone())
    });
    assert!(!checking);
    assert_eq!(status, None);
}
