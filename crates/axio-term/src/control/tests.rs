use std::time::{Duration, Instant};

use super::*;
use crate::input::{KeyCode, Modifiers};

struct Clock(Instant);

impl Clock {
    fn at(&self, millis: u64) -> Instant {
        self.0 + Duration::from_millis(millis)
    }
}

fn clock() -> Clock {
    Clock(Instant::now())
}

fn key(control: &mut Control, key: Key, now: Instant) -> Vec<Command> {
    let mut out = Vec::new();
    control.event(Event::Key(key), now, &mut out);
    out
}

fn typed(control: &mut Control, text: &str, now: Instant) {
    for c in text.chars() {
        key(control, Key::char(c), now);
    }
}

fn paste(control: &mut Control, text: &str, now: Instant) -> Vec<Command> {
    let mut out = Vec::new();
    control.event(Event::Paste(text.into()), now, &mut out);
    out
}

const ENTER: Key = Key::plain(KeyCode::Enter);
const ESC: Key = Key::plain(KeyCode::Escape);
const CTRL_C: Key = Key::ctrl('c');
const CTRL_D: Key = Key::ctrl('d');

#[test]
fn enter_sends_when_idle_and_new_line_keys_insert_a_line_break() {
    let time = clock();
    let mut control = Control::new();
    assert_eq!(key(&mut control, ENTER, time.at(0)), [], "nothing to send");
    typed(&mut control, "fix", time.at(0));
    for new_line in [Key::new(KeyCode::Enter, Modifiers::SHIFT), Key::ctrl('j')] {
        assert_eq!(key(&mut control, new_line, time.at(0)), [Command::Redraw]);
    }
    typed(&mut control, "the build\\", time.at(0));
    assert_eq!(key(&mut control, ENTER, time.at(0)), [Command::Redraw]);
    typed(&mut control, "now", time.at(0));
    assert_eq!(
        key(&mut control, ENTER, time.at(0)),
        [Command::Submit("fix\n\nthe build\nnow".into())]
    );
    assert!(control.editor().is_empty());
    typed(&mut control, "next", time.at(0));
    assert_eq!(
        key(
            &mut control,
            Key::new(KeyCode::Enter, Modifiers::ALT),
            time.at(0)
        ),
        [Command::Submit("next".into())]
    );
}

#[test]
fn keys_typed_while_busy_stay_in_order_and_steer_or_queue() {
    let time = clock();
    let mut control = Control::new();
    control.set_work(Work::Responding);
    typed(&mut control, "also check", time.at(0));
    paste(&mut control, " the tests", time.at(1));
    assert_eq!(control.editor().text(), "also check the tests");
    assert_eq!(
        key(&mut control, ENTER, time.at(2)),
        [Command::Steer("also check the tests".into())]
    );
    typed(&mut control, "then commit", time.at(3));
    control.set_work(Work::Tool);
    assert_eq!(
        key(
            &mut control,
            Key::new(KeyCode::Enter, Modifiers::ALT),
            time.at(4)
        ),
        [Command::Queue("then commit".into())]
    );
    // Up on an empty draft asks for the latest queued message.
    assert_eq!(
        key(&mut control, Key::plain(KeyCode::Up), time.at(5)),
        [Command::Recall]
    );
}

#[test]
fn ctrl_c_stops_work_clears_the_draft_and_exits_on_a_second_press() {
    let time = clock();
    let mut control = Control::new();
    control.set_work(Work::Tool);
    typed(&mut control, "draft", time.at(0));
    assert_eq!(key(&mut control, CTRL_C, time.at(0)), [Command::StopTurn]);
    assert_eq!(control.editor().text(), "draft", "a stop keeps the draft");

    control.set_work(Work::Idle);
    assert_eq!(key(&mut control, CTRL_C, time.at(10)), [Command::Redraw]);
    assert!(control.editor().is_empty());
    assert_eq!(
        key(&mut control, Key::plain(KeyCode::Up), time.at(20)),
        [Command::Redraw]
    );
    assert_eq!(control.editor().text(), "draft", "Up restores it");
    key(&mut control, CTRL_C, time.at(30));

    assert_eq!(key(&mut control, CTRL_C, time.at(40)), [Command::Warn]);
    assert_eq!(
        key(&mut control, CTRL_C, time.at(2_100)),
        [Command::Warn],
        "too late for the first press to count"
    );
    assert_eq!(key(&mut control, CTRL_C, time.at(3_000)), [Command::Exit]);
}

#[test]
fn escape_backs_out_one_layer() {
    let time = clock();
    let mut control = Control::new();
    assert_eq!(key(&mut control, ESC, time.at(0)), [], "idle: nothing");

    control.set_work(Work::Tool);
    assert_eq!(key(&mut control, ESC, time.at(0)), [Command::StopTool]);
    assert_eq!(
        key(&mut control, ESC, time.at(200)),
        [Command::StopTurn],
        "again within a second stops the turn"
    );
    assert_eq!(key(&mut control, ESC, time.at(2_000)), [Command::StopTool]);
    assert_eq!(key(&mut control, ESC, time.at(3_500)), [Command::StopTool]);

    control.set_work(Work::Responding);
    assert_eq!(key(&mut control, ESC, time.at(9_000)), [Command::StopTurn]);
}

#[test]
fn ctrl_d_exits_only_with_an_empty_draft() {
    let time = clock();
    let mut control = Control::new();
    typed(&mut control, "ab", time.at(0));
    key(&mut control, Key::plain(KeyCode::Left), time.at(0));
    assert_eq!(key(&mut control, CTRL_D, time.at(0)), [Command::Redraw]);
    assert_eq!(control.editor().text(), "a");
    key(&mut control, Key::plain(KeyCode::Backspace), time.at(0));
    assert_eq!(key(&mut control, CTRL_D, time.at(0)), [Command::Exit]);
}

#[test]
fn ctrl_z_suspends_and_unbound_keys_do_nothing() {
    let time = clock();
    let mut control = Control::new();
    assert_eq!(
        key(&mut control, Key::ctrl('z'), time.at(0)),
        [Command::Suspend]
    );
    assert_eq!(key(&mut control, Key::plain(KeyCode::F(5)), time.at(0)), []);
    let mut out = Vec::new();
    control.event(
        Event::Reply(crate::input::Reply::DeviceAttributes),
        time.at(0),
        &mut out,
    );
    assert_eq!(out, []);
}

#[test]
fn stray_input_never_answers_a_prompt() {
    let time = clock();
    let mut control = Control::new();
    control.set_work(Work::Tool);
    control.open_prompt(time.at(1_000));
    // A pasted answer and a newline go to the draft.
    assert_eq!(
        paste(&mut control, "y\n", time.at(1_000)),
        [Command::Redraw]
    );
    // So does a key in the guard window, and Enter sends nothing.
    assert_eq!(
        key(&mut control, Key::char('y'), time.at(1_100)),
        [Command::Redraw]
    );
    assert_eq!(key(&mut control, ENTER, time.at(1_200)), []);
    assert!(control.guarded());
    assert_eq!(control.editor().text(), "y\ny");
    // After the window, keys answer.
    assert_eq!(
        key(&mut control, Key::char('n'), time.at(1_300)),
        [Command::Answer(Key::char('n'))]
    );
    assert_eq!(
        key(&mut control, ENTER, time.at(1_400)),
        [Command::Answer(ENTER)]
    );
    // Pastes still go to the draft.
    assert_eq!(paste(&mut control, "y", time.at(1_500)), [Command::Redraw]);
    assert_eq!(control.editor().text(), "y\nyy");
    control.close();

    // Keys typed just before a prompt appears are reported too.
    typed(&mut control, " ", time.at(5_000));
    control.open_prompt(time.at(5_200));
    assert!(control.guarded());
    control.close();
    control.open_prompt(time.at(9_000));
    assert!(!control.guarded());
}

#[test]
fn keys_sent_with_a_draft_are_not_stray() {
    let time = clock();
    let mut control = Control::new();
    typed(&mut control, "Fix it", time.at(1_000));
    assert_eq!(
        key(&mut control, ENTER, time.at(1_000)),
        [Command::Submit("Fix it".into())]
    );
    control.set_work(Work::Responding);
    // The reply asks for approval at once; no key went to the draft.
    control.open_prompt(time.at(1_100));
    assert!(!control.guarded());
    control.close();

    // So with steering and queueing.
    typed(&mut control, "and this", time.at(2_000));
    key(&mut control, ENTER, time.at(2_000));
    control.open_prompt(time.at(2_050));
    assert!(!control.guarded());
}

#[test]
fn escape_and_ctrl_c_decline_a_prompt() {
    let time = clock();
    let mut control = Control::new();
    control.set_work(Work::Tool);
    control.open_prompt(time.at(0));
    assert_eq!(key(&mut control, ESC, time.at(10)), [Command::Decline]);
    // Declining focuses the draft again.
    assert_eq!(
        key(&mut control, Key::char('x'), time.at(20)),
        [Command::Redraw]
    );
    control.open_prompt(time.at(1_000));
    assert_eq!(
        key(&mut control, CTRL_C, time.at(1_500)),
        [Command::Decline, Command::StopTurn]
    );
    assert_eq!(key(&mut control, ESC, time.at(1_600)), [Command::StopTool]);
}

#[test]
fn a_picker_takes_keys_until_it_closes() {
    let time = clock();
    let mut control = Control::new();
    control.open_picker();
    assert_eq!(
        key(&mut control, Key::char('s'), time.at(0)),
        [Command::PickerKey(Key::char('s'))]
    );
    assert_eq!(paste(&mut control, "src", time.at(0)), [Command::Redraw]);
    assert_eq!(key(&mut control, ESC, time.at(0)), [Command::ClosePicker]);
    assert_eq!(control.editor().text(), "src");

    control.open_picker();
    assert_eq!(
        key(&mut control, CTRL_C, time.at(0)),
        [Command::ClosePicker]
    );
    control.set_work(Work::Responding);
    control.open_picker();
    assert_eq!(
        key(&mut control, CTRL_C, time.at(0)),
        [Command::ClosePicker, Command::StopTurn]
    );
}

#[test]
fn a_menu_beside_the_draft_takes_only_its_keys() {
    let time = clock();
    let mut control = Control::new();
    typed(&mut control, "/he", time.at(0));
    control.set_menu(true);
    for menu_key in [
        Key::plain(KeyCode::Up),
        Key::plain(KeyCode::Down),
        Key::plain(KeyCode::PageDown),
        Key::plain(KeyCode::PageUp),
        Key::plain(KeyCode::Tab),
        ENTER,
        ESC,
    ] {
        assert_eq!(
            key(&mut control, menu_key, time.at(0)),
            [Command::MenuKey(menu_key)]
        );
    }
    // Other keys edit the draft, and Ctrl+C still clears it.
    assert_eq!(
        key(&mut control, Key::char('l'), time.at(0)),
        [Command::Redraw]
    );
    assert_eq!(control.editor().text(), "/hel");
    assert_eq!(key(&mut control, CTRL_C, time.at(0)), [Command::Redraw]);
    assert!(control.editor().is_empty());
    // Busy, Esc is the menu's too rather than a stop.
    typed(&mut control, "/", time.at(0));
    control.set_work(Work::Responding);
    assert_eq!(key(&mut control, ESC, time.at(0)), [Command::MenuKey(ESC)]);
    // Closed, the keys mean what they always do.
    control.set_menu(false);
    assert_eq!(key(&mut control, ESC, time.at(0)), [Command::StopTurn]);
    control.set_work(Work::Idle);
    assert_eq!(
        key(&mut control, ENTER, time.at(0)),
        [Command::Submit("/".into())]
    );
    // A picker or prompt over the editor takes the keys before the menu.
    typed(&mut control, "/", time.at(0));
    control.set_menu(true);
    control.open_picker();
    assert_eq!(
        key(&mut control, ENTER, time.at(0)),
        [Command::PickerKey(ENTER)]
    );
}

#[test]
fn ctrl_o_asks_for_details_unless_a_picker_or_prompt_is_open() {
    let time = clock();
    let mut control = Control::new();
    let ctrl_o = Key::ctrl('o');
    assert_eq!(key(&mut control, ctrl_o, time.at(0)), [Command::Details]);
    typed(&mut control, "draft", time.at(0));
    control.set_work(Work::Tool);
    assert_eq!(key(&mut control, ctrl_o, time.at(0)), [Command::Details]);
    assert_eq!(control.editor().text(), "draft");
    control.open_picker();
    assert_eq!(
        key(&mut control, ctrl_o, time.at(0)),
        [Command::PickerKey(ctrl_o)]
    );
    control.close();
    control.open_prompt(time.at(0));
    assert_eq!(
        key(&mut control, ctrl_o, time.at(1_000)),
        [Command::Answer(ctrl_o)]
    );
}

#[test]
fn up_and_down_past_the_draft_rows_and_ctrl_r_ask_for_history() {
    let time = clock();
    let mut control = Control::new();
    typed(&mut control, "one line", time.at(0));
    assert_eq!(
        key(&mut control, Key::plain(KeyCode::Up), time.at(1)),
        [Command::Recall]
    );
    assert_eq!(
        key(&mut control, Key::plain(KeyCode::Down), time.at(2)),
        [Command::Newer]
    );
    assert_eq!(
        key(&mut control, Key::ctrl('r'), time.at(3)),
        [Command::Search]
    );
    control.open_picker();
    assert_eq!(
        key(&mut control, Key::plain(KeyCode::Down), time.at(4)),
        [Command::PickerKey(Key::plain(KeyCode::Down))]
    );
}
