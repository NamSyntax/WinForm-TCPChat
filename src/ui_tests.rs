use super::*;
use crate::room::{Check, Entry, Member, State};
use ratatui::{Terminal, backend::TestBackend};

fn sample(id: u64) -> Event {
    Event::Update(
        Entry {
            id,
            seconds: 0,
            by: Some("Nam".into()),
            text: "Release report ".repeat(60),
        },
        State {
            check: Some(Check {
                id,
                question: "Ship now? ".repeat(12),
            }),
            people: vec![Member {
                name: "Nam".into(),
                vote: Vote::Hold("CI".into()),
            }],
        },
    )
}

#[test]
fn a_draft_vote_for_an_old_question_needs_confirmation() {
    let mut m = Model::new("Nam".into(), false);
    let (tx, mut input) = mpsc::channel(1);
    m.receive(Some(sample(1)));
    m.paste("/ready");
    m.receive(Some(sample(2)));
    assert!(m.submit(&tx).is_err());
    assert!(input.try_recv().is_err());
    assert_eq!(m.editor.text, "/ready");
    m.submit(&tx).unwrap();
    assert!(matches!(
        input.try_recv().unwrap(),
        Action::Vote {
            check: 2,
            answer: Vote::Ready
        }
    ));
}

#[test]
fn bracketed_paste_and_retry_never_submit_without_enter() {
    let mut m = Model::new("Nam".into(), false);
    let (tx, mut input) = mpsc::channel(1);
    m.paste("Hello\n/rotate");
    assert_eq!(m.editor.text, "Hello /rotate");
    m.receive(None);
    assert!(m.submit(&tx).is_err());
    m.receive(Some(Event::Welcome(View::default())));
    assert!(input.try_recv().is_err());
    m.submit(&tx).unwrap();
    assert!(matches!(input.try_recv().unwrap(),Action::Chat(s) if s=="Hello /rotate"));
}

#[test]
fn terminal_resize_help_and_long_lines() {
    let mut model = Model::new("Nam".into(), true);
    model.receive(Some(sample(1)));
    model.editor.insert(&"Đà Lạt 🦀 ".repeat(30));
    for (width, height) in [(24, 8), (42, 14), (67, 18), (88, 14), (120, 40)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        for page in [Page::Chat, Page::Status, Page::Help, Page::Exit] {
            model.page = page;
            terminal
                .draw(|frame| screen::draw(frame, &mut model, None))
                .unwrap();
        }
    }
    model.switch(Page::Help);
    model.key(KeyEvent::new(K::PageDown, M::NONE), &mpsc::channel(1).0);
    assert!(model.scroll > 0);
}

#[test]
fn unicode_editing_respects_combining_marks_and_wide_glyphs() {
    let mut editor = Editor::default();
    editor.insert("A\u{300}🦀");
    assert_eq!(editor.view(3), ("🦀", 2));
    editor.left();
    editor.backspace();
    assert_eq!(editor.text, "🦀");
    editor.delete();
    assert_eq!(editor.text, "");
    assert!(!editor.insert(&"🌄".repeat(300)));
}

#[test]
fn accidental_exit_needs_confirmation() {
    let mut m = Model::new("Nam".into(), true);
    let (tx, _) = mpsc::channel(1);
    let close = KeyEvent::new(K::Char('c'), M::CONTROL);
    assert!(!m.key(close, &tx));
    assert!(!m.key(KeyEvent::new(K::Esc, M::NONE), &tx));
    assert!(m.page == Page::Chat);
    assert!(!m.key(close, &tx));
    assert!(m.key(close, &tx));
}

#[test]
fn smallest_window_keeps_a_chat_line_under_a_long_check() {
    let mut model = Model::new("Nam".into(), true);
    model.receive(Some(sample(1)));
    let mut terminal = Terminal::new(TestBackend::new(42, 14)).unwrap();
    terminal
        .draw(|f| screen::draw(f, &mut model, None))
        .unwrap();
    let screen: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(screen.contains("Ship now?") && screen.contains("Release report"));
}
