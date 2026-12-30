use crate::{
    edit::Editor,
    net::{self, Admin, Session, Ticket},
    room::{self, Action, Event, View, Vote},
    screen,
};
use anyhow::Result;
use crossterm::{
    event::{self, EventStream, KeyCode as K, KeyEvent, KeyEventKind, KeyModifiers as M},
    execute,
};
use futures_util::StreamExt;
use std::io::stdout;
use tokio::{
    signal::unix::{SignalKind, signal},
    sync::mpsc,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Chat,
    Help,
    Status,
    Invite,
    Exit,
}

pub struct Model {
    pub me: String,
    pub host: bool,
    pub view: View,
    pub page: Page,
    pub editor: Editor,
    pub notice: String,
    pub disconnected: Option<String>,
    pub joining: bool,
    pub scroll: usize,
    pub unread: usize,
    pub page_size: usize,
    pub filter: String,
    changed_during_draft: bool,
}

impl Model {
    fn new(me: String, host: bool) -> Self {
        Self {
            me,
            host,
            view: View::default(),
            page: Page::Chat,
            editor: Editor::default(),
            notice: String::new(),
            disconnected: None,
            joining: false,
            scroll: 0,
            unread: 0,
            page_size: 5,
            filter: String::new(),
            changed_during_draft: false,
        }
    }

    fn switch(&mut self, page: Page) {
        self.page = if self.page == page { Page::Chat } else { page };
        self.latest();
        self.notice.clear();
    }

    fn latest(&mut self) {
        self.unread = 0;
        self.scroll = 0;
    }

    fn receive(&mut self, event: Option<Event>) {
        match event {
            Some(Event::Welcome(view)) => {
                self.changed_during_draft = !self.editor.text.is_empty();
                self.view = view;
                self.disconnected = None;
                self.page = Page::Chat;
                self.filter.clear();
                self.latest();
            }
            Some(Event::Notice(msg)) => self.notice = msg,
            Some(Event::Update(e, s)) => {
                if !self.editor.text.is_empty()
                    && self.view.state.check.as_ref().map(|c| c.id)
                        != s.check.as_ref().map(|c| c.id)
                {
                    self.changed_during_draft = true;
                }
                self.view.append(e);
                self.view.state = s;
                if self.scroll > 0 && self.page == Page::Chat {
                    self.unread += 1;
                }
            }
            Some(Event::Ping) => {}
            other => {
                self.disconnected = Some(match other {
                    Some(Event::Closed(msg)) => msg,
                    _ => "Connection lost. Check the log before resending.".into(),
                });
                self.page = Page::Chat;
                self.notice.clear();
                self.latest();
            }
        }
    }

    fn paste(&mut self, pasted: &str) {
        if self.page != Page::Chat || self.disconnected.is_some() {
            return;
        }
        // Bracketed paste only drafts text. An explicit Enter is required.
        self.notice.clear();
        if pasted.len() > room::MESSAGE {
            self.notice = "Paste too long. Limit it to 1024 UTF-8 bytes.".into();
            return;
        }
        let s = pasted.replace(['\n', '\t', '\r'], " ");
        if !room::safe(&s, room::MESSAGE) || !self.editor.insert(&s) {
            self.notice = "Paste rejected. Use one line of up to 1024 bytes.".into();
        }
    }

    fn submit(&mut self, tx: &mpsc::Sender<Action>) -> Result<(), &'static str> {
        let line = self.editor.text.trim();
        if line.is_empty() {
            return Ok(());
        }
        let (cmd, arg) = line
            .split_once(' ')
            .map(|(c, a)| (c, a.trim()))
            .unwrap_or((line, ""));
        if self.changed_during_draft && matches!(cmd, "/ready" | "/hold" | "/undo" | "/end") {
            self.changed_during_draft = false;
            return Err("Check changed. Review the new question and press Enter again to confirm.");
        }
        let mut page = None;
        let action = match cmd {
            "/help" if arg.is_empty() => {
                page = Some(Page::Help);
                None
            }
            "/status" if arg.is_empty() => {
                page = Some(Page::Status);
                None
            }
            "/exit" | "/quit" if arg.is_empty() => {
                page = Some(Page::Exit);
                None
            }
            "/invite" if self.host && arg.is_empty() => {
                page = Some(Page::Invite);
                None
            }
            "/find" => {
                self.filter = arg.to_lowercase();
                None
            }
            "/ask" if self.host => {
                if !room::safe(arg, room::QUESTION) {
                    return Err("Use /ask QUESTION with up to 120 bytes.");
                }
                Some(Action::Ask(arg.into()))
            }
            "/end" if self.host && arg.is_empty() => Some(Action::End),
            "/kick" if self.host => {
                if !room::valid_name(arg) {
                    return Err("Use /kick NAME. Press F2 for names.");
                }
                Some(Action::Kick(arg.into()))
            }
            "/rotate" if self.host && arg.is_empty() => Some(Action::Rotate),
            "/ready" | "/hold" | "/undo" => {
                let Some(check) = &self.view.state.check else {
                    return Err("No check is open. The host can start one with /ask.");
                };
                let answer = match cmd {
                    "/ready" if arg.is_empty() => Vote::Ready,
                    "/undo" if arg.is_empty() => Vote::Pending,
                    "/hold" if room::safe(arg, room::REASON) => Vote::Hold(arg.into()),
                    _ => return Err("Use /ready, /hold REASON (up to 80 bytes) or /undo."),
                };
                Some(Action::Vote {
                    check: check.id,
                    answer,
                })
            }
            _ if line.starts_with('/') && !line.starts_with("//") => {
                return Err("Unknown command or unavailable here. Press F1 for help.");
            }
            _ => {
                let text = if line.starts_with("//") {
                    &line[1..]
                } else {
                    line
                };
                if !room::safe(text, room::MESSAGE) {
                    return Err("Use up to 1024 UTF-8 bytes without control characters.");
                }
                Some(Action::Chat(text.into()))
            }
        };
        if let Some(action) = action {
            if self.disconnected.is_some() {
                return Err("Offline. Reconnect before sending.");
            }
            tx.try_send(action)
                .map_err(|_| "Not queued. Check your connection and retry.")?;
            self.filter.clear();
        }
        self.editor.clear();
        self.changed_during_draft = false;
        self.latest();
        if let Some(page) = page {
            self.switch(page);
        }
        Ok(())
    }

    fn key(&mut self, key: KeyEvent, tx: &mpsc::Sender<Action>) -> bool {
        let ctrl = key.modifiers.contains(M::CONTROL);
        let quit = ctrl && matches!(key.code, K::Char('c' | 'd'));
        if self.page == Page::Exit {
            if quit || matches!(key.code, K::Char('y' | 'Y')) {
                return true;
            }
            self.switch(Page::Chat);
            return false;
        }
        if quit {
            self.switch(Page::Exit);
            return false;
        }
        self.notice.clear();
        match key.code {
            K::Esc => {
                if self.page != Page::Chat {
                    self.switch(Page::Chat);
                } else if !self.filter.is_empty() {
                    self.filter.clear();
                    self.latest();
                } else {
                    self.latest();
                }
            }
            K::F(1) => self.switch(Page::Help),
            K::F(2) => self.switch(Page::Status),
            K::F(3) if self.host => self.switch(Page::Invite),
            K::PageUp if self.page != Page::Chat => {
                self.scroll = self.scroll.saturating_sub(self.page_size)
            }
            K::PageDown if self.page != Page::Chat => {
                self.scroll = self.scroll.saturating_add(self.page_size)
            }
            K::PageUp => self.scroll = self.scroll.saturating_add(self.page_size),
            K::PageDown => {
                self.scroll = self.scroll.saturating_sub(self.page_size);
                if self.scroll == 0 {
                    self.unread = 0;
                }
            }
            _ if self.page != Page::Chat || self.disconnected.is_some() => {}
            K::Enter => {
                if let Err(msg) = self.submit(tx) {
                    self.notice = msg.into();
                }
            }
            K::Backspace => self.editor.backspace(),
            K::Delete => self.editor.delete(),
            K::Left => self.editor.left(),
            K::Right => self.editor.right(),
            K::Home => self.editor.start(),
            K::End => {
                self.editor.end();
                self.latest();
            }
            K::Char('u') if ctrl => {
                self.editor.clear();
                self.changed_during_draft = false;
            }
            K::Char(c) if !ctrl && !key.modifiers.contains(M::ALT) && !c.is_control() => {
                if !self.editor.insert(&c.to_string()) {
                    self.notice =
                        "Draft full. Shorten the message or press Ctrl+U to clear.".into();
                }
            }
            _ => {}
        }
        false
    }
}

struct ScreenGuard;
impl Drop for ScreenGuard {
    fn drop(&mut self) {
        let _ = execute!(stdout(), event::DisableBracketedPaste);
        let _ = ratatui::try_restore();
    }
}

pub async fn run(
    name: String,
    mut session: Session,
    admin: Option<&Admin>,
    ticket: Option<Ticket>,
) -> Result<()> {
    let mut term = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut hup = signal(SignalKind::hangup())?;
    let mut terminal = ratatui::try_init()?;
    let _guard = ScreenGuard;
    execute!(stdout(), event::EnableBracketedPaste)?;
    let mut keys = EventStream::new();
    let mut model = Model::new(name, admin.is_some());
    let (result, mut retries) = mpsc::channel(1);
    loop {
        terminal.draw(|frame| screen::draw(frame, &mut model, admin))?;
        tokio::select! {
            _ = term.recv() => break,
            _ = interrupt.recv() => break,
            _ = hup.recv() => break,
            event = session.events.recv(), if model.disconnected.is_none() => model.receive(event),
            Some(retry) = retries.recv(), if model.joining => {
                model.joining = false;
                match retry {
                    Ok(next) => {
                        session = next;
                        model.disconnected = None;
                        model.notice = "Reconnected. Check the log before resending.".into();
                    }
                    Err(err) => model.disconnected = Some(format!("{err}")),
                }
            }
            event = keys.next() => {
                match event.transpose()? {
                    None => break,
                    Some(event::Event::Key(key)) if key.kind == KeyEventKind::Press => {
                        if key.code == K::Char('r') && key.modifiers.contains(M::CONTROL)
                            && model.disconnected.is_some() && !model.joining && model.page == Page::Chat
                            && let Some(ticket) = ticket.clone()
                        {
                            let name = model.me.clone();
                            let tx = result.clone();
                            model.joining = true;
                            model.notice.clear();
                            tokio::spawn(async move {
                                let _ = tx.send(net::join(&ticket, &name).await).await;
                            });
                        } else if model.key(key, &session.commands) {
                            break;
                        }
                    }
                    Some(event::Event::Paste(s)) => model.paste(&s),
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "ui_tests.rs"]
mod tests;
