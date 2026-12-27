use super::*;
use crate::modules::ai::chat::AiChatTaskStatus::*;

fn running(id: &str) -> TrayChatTask {
    TrayChatTask {
        task_id: id.into(),
        conversation_id: "chat-1".into(),
        model: None,
        title: "检查 $user/agent".into(),
        status: Running,
        waiting_for_input: false,
        agent: true,
        compressing: false,
        approval: false,
        step: None,
        subagent_ids: vec![],
        elapsed_seconds: 64,
    }
}

#[test]
fn attention_precedes_steps_and_waiting_stops_motion_and_pause() {
    let mut rows = [running("a"), running("b")];
    rows[0].approval = true;
    for task in &mut rows {
        task.waiting_for_input = true;
        task.step = Some("进行的步骤".into());
        assert!(!moving(task));
        assert!(!can_control(task, Operation::Pause));
        assert!(can_control(task, Operation::Stop));
    }
    assert_eq!(detail(&rows[0]), "需要手动授权");
    assert_eq!(detail(&rows[1]), "需要人工输入");
    assert_eq!(summary(&rows, Read::Ready), "1 待授权 · 1 待输入");
    rows[0].status = Cancelling;
    assert_eq!(detail(&rows[0]), "正在停止");
    assert!(!can_control(&rows[0], Operation::Stop));
}

#[test]
fn task_text_keeps_elapsed_steps_and_hides_internal_skill_prefixes() {
    let mut task = running("a");
    assert_eq!(title(&task), "检查 agent");
    assert_eq!(elapsed(task.elapsed_seconds), "1:04");
    assert_eq!(detail(&task), "");
    task.step = Some("读取 $user/tool".into());
    assert_eq!(detail(&task), "读取 tool");
    task.compressing = true;
    assert_eq!(detail(&task), "正在压缩上下文");
    task.status = Pausing;
    assert_eq!(detail(&task), "正在暂停");
    task.status = Paused;
    assert_eq!(detail(&task), "已暂停");
    assert_eq!(summary(&[task], Read::Ready), "1 个任务已暂停");
}

#[test]
fn confirmation_cannot_target_a_later_run_and_cancel_has_no_effect() {
    let mut menu = Menu::default();
    menu.snapshot(Ok(vec![running("old")]));
    let key = TaskId::from(&menu.rows[0]);
    assert_eq!(menu.press(Key::Stop(key.clone())), Effect::None);
    assert!(menu.confirm.is_some());
    assert_eq!(menu.press(Key::New), Effect::None);
    assert_eq!(menu.escape(), Effect::None);
    assert!(menu.confirm.is_none());
    menu.press(Key::Stop(key.clone()));
    menu.snapshot(Ok(vec![running("new")]));
    assert_eq!(menu.press(Key::Confirm), Effect::None);
    assert_eq!(menu.press(Key::Stop(key)), Effect::None);
    assert!(menu.confirm.is_none());
    let key = TaskId::from(&menu.rows[0]);
    menu.press(Key::Stop(key.clone()));
    assert_eq!(
        menu.press(Key::Confirm),
        Effect::Control(key, Operation::Stop)
    );
    assert_eq!(menu.press(Key::Confirm), Effect::None);
}

#[test]
fn only_current_eligible_task_accepts_each_control_once() {
    let mut menu = Menu::default();
    menu.snapshot(Ok(vec![running("a")]));
    let id = TaskId::from(&menu.rows[0]);
    let mut wrong = id.clone();
    wrong.conversation = "other".into();
    assert_eq!(menu.press(Key::Pause(wrong)), Effect::None);
    assert_eq!(menu.press(Key::Resume(id.clone())), Effect::None);
    assert_eq!(
        menu.press(Key::Pause(id.clone())),
        Effect::Control(id.clone(), Operation::Pause)
    );
    assert_eq!(menu.press(Key::Pause(id.clone())), Effect::None);
    assert_eq!(menu.press(Key::Stop(id.clone())), Effect::None);
    menu.complete(&id, None);
    menu.rows[0].status = Paused;
    assert_eq!(
        menu.press(Key::Resume(id.clone())),
        Effect::Control(id.clone(), Operation::Resume)
    );
    menu.complete(&id, None);
    menu.rows[0].agent = false;
    assert_eq!(menu.press(Key::Resume(id)), Effect::None);
}

#[test]
fn exit_and_navigation_stay_separate_from_control() {
    let mut menu = Menu::default();
    for state in [Read::Loading, Read::Failed] {
        menu.read = state;
        assert_eq!(menu.press(Key::Exit), Effect::None);
        assert_eq!(menu.press(Key::Cancel), Effect::None);
    }
    menu.snapshot(Ok(vec![]));
    assert_eq!(
        menu.press(Key::Exit),
        Effect::Dispatch(Action::Exit { confirmed: false })
    );
    menu.snapshot(Ok(vec![running("a")]));
    assert_eq!(menu.press(Key::Exit), Effect::None);
    assert_eq!(
        menu.press(Key::Confirm),
        Effect::Dispatch(Action::Exit { confirmed: true })
    );
    menu.confirm = None;
    let id = TaskId::from(&menu.rows[0]);
    assert_eq!(
        menu.press(Key::Task(id)),
        Effect::Dispatch(Action::Conversation("chat-1".into()))
    );
    assert_eq!(menu.press(Key::New), Effect::Dispatch(Action::New));
    assert_eq!(
        menu.press(Key::Settings),
        Effect::Dispatch(Action::Settings)
    );
    assert_eq!(menu.press(Key::Open), Effect::Dispatch(Action::Open));
    assert_eq!(menu.escape(), Effect::Dismiss);
}

#[test]
fn task_list_scrolls_without_moving_chrome_and_keyboard_reveals_each_row() {
    use super::super::layout::{Bounds, Layout};
    let mut menu = Menu::default();
    menu.snapshot(Ok((0..40).map(|i| running(&i.to_string())).collect()));
    for dpi in [96, 120, 144, 192] {
        let bounds = Bounds {
            width: 320 * dpi / 96,
            height: 480 * dpi / 96,
            dpi: dpi as u32,
        };
        let mut l = Layout::new(bounds, &menu, 0);
        assert!(l.thumb.is_some());
        let first = l.buttons[0].rect;
        let mut key = None;
        for _ in 0..124 {
            let (next, scroll) = l.focus_next(key.as_ref(), false).unwrap();
            key = Some(next.clone());
            l = Layout::new(bounds, &menu, scroll);
            let b = l.active().iter().find(|b| b.key == next).unwrap();
            assert_eq!(l.visible_rect(b), b.rect);
            assert_eq!(l.buttons[0].rect, first);
        }
        assert_eq!(key, Some(Key::Exit));
        assert!(l.scroll > 0);
        assert_eq!(l.focus_next(key.as_ref(), false).unwrap().0, Key::Settings);
        assert_eq!(l.focus_next(None, true).unwrap().0, Key::Exit);
        assert!(l.anchor().is_some());
        assert!(l.max_scroll > 0);
        assert!(l.list.contains(l.list.x, l.list.y));
        assert_eq!(l.bounds.dpi, dpi as u32);
    }
}

#[test]
fn keyboard_skips_disabled_controls_and_stays_inside_confirmation() {
    use super::super::layout::{Bounds, Layout};
    let mut menu = Menu::default();
    menu.snapshot(Ok(vec![running("a")]));
    menu.rows[0].waiting_for_input = true;
    let bounds = Bounds {
        width: 320,
        height: 480,
        dpi: 96,
    };
    let id = TaskId::from(&menu.rows[0]);
    let list = Layout::new(bounds, &menu, 0);
    let (next, _) = list
        .focus_next(Some(&Key::Task(id.clone())), false)
        .unwrap();
    assert_eq!(next, Key::Stop(id));
    menu.press(next);
    let dialog = Layout::new(bounds, &menu, 0);
    let d = dialog.dialog.as_ref().unwrap();
    assert_eq!(d.heading, "确定结束任务？");
    assert!(d.description.contains("检查 agent"));
    assert_eq!(dialog.active().len(), 2);
    assert_eq!(dialog.active()[0].name, "取消");
    assert_eq!(
        dialog.focus_next(Some(&Key::Confirm), false).unwrap().0,
        Key::Cancel
    );
    assert!(d.rect.contains(d.actions[0].rect.x, d.actions[0].rect.y));
    menu.press(Key::Confirm);
    let pending = Layout::new(bounds, &menu, 0);
    assert_eq!(pending.focus_next(None, false), None);
    assert_eq!(menu.escape(), Effect::Dismiss);
    assert_eq!(menu.press(Key::Confirm), Effect::None);
}

#[test]
fn screen_reader_output_removes_internal_prefixes_and_includes_the_model_and_status() {
    use super::super::layout::{Bounds, Layout};
    use crate::modules::ai::chat::TrayTaskModel;
    let mut menu = Menu::default();
    let mut task = running("a");
    task.model = Some(TrayTaskModel {
        model_id: "demo".into(),
        display_name: "$user/工具".into(),
        icon: None,
        provider_icon: None,
    });
    task.step = Some("$user/步骤".into());
    menu.snapshot(Ok(vec![task]));
    let layout = Layout::new(
        Bounds {
            width: 320,
            height: 480,
            dpi: 96,
        },
        &menu,
        0,
    );
    let row = layout
        .buttons
        .iter()
        .find(|b| matches!(b.key, Key::Task(_)))
        .unwrap();
    assert_eq!(row.name, "检查 agent，工具，运行中，步骤，1:04");
    assert!(layout.active().iter().all(|b| !b.name.contains("$user/")));
}

#[test]
fn rejected_navigation_keeps_the_existing_error_row_and_accepts_one_retry() {
    use std::cell::Cell;
    use std::rc::Rc;
    let mut menu = Menu::default();
    let attempts = Rc::new(Cell::new(0));
    let calls = attempts.clone();
    let mut dispatch: Option<Dispatch> = Some(Box::new(move |action| {
        assert_eq!(action, Action::New);
        let attempt = calls.get();
        calls.set(attempt + 1);
        if attempt == 0 {
            Err("请稍后重试")
        } else {
            Ok(())
        }
    }));
    assert!(!menu.dispatch(Action::New, &mut dispatch));
    assert_eq!(menu.error.as_deref(), Some("请稍后重试"));
    assert!(menu.dispatch(Action::New, &mut dispatch));
    assert!(!menu.dispatch(Action::New, &mut dispatch));
    assert_eq!(attempts.get(), 2);
}
