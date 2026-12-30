//! The host is the single writer. Only the room attaches names and times to messages.
use std::{
    collections::{BTreeMap, VecDeque},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;
use tokio::sync::{mpsc, watch};

pub const CAPACITY: usize = 12;
pub const HISTORY: usize = 100;
pub const MESSAGE: usize = 1024;
pub const QUESTION: usize = 120;
pub const REASON: usize = 80;
pub const QUEUE: usize = 48;
pub const HOST: u64 = 0;
pub type Secret = [u8; 16];

pub fn valid_name(name: &str) -> bool {
    (1..=16).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub fn safe(text: &str, max: usize) -> bool {
    text.len() <= max && !text.trim().is_empty() && !text.chars().any(|c| {
        c.is_control() || matches!(c,
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
    })
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Vote {
    Pending,
    Ready,
    Hold(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Member {
    pub name: String,
    pub vote: Vote,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub id: u64,
    pub seconds: u64,
    pub by: Option<String>,
    pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Check {
    pub id: u64,
    pub question: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct State {
    pub check: Option<Check>,
    pub people: Vec<Member>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct View {
    pub title: String,
    pub state: State,
    pub log: VecDeque<Entry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Action {
    Chat(String),
    Vote { check: u64, answer: Vote },
    Ask(String),
    End,
    Rotate,
    Kick(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Event {
    Welcome(View),
    Update(Entry, State),
    Notice(String),
    Closed(String),
    Ping,
}

impl State {
    pub fn counts(&self) -> (usize, usize) {
        (
            self.people.iter().filter(|m| m.vote == Vote::Ready).count(),
            self.people
                .iter()
                .filter(|m| matches!(m.vote, Vote::Hold(_)))
                .count(),
        )
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            (1..=CAPACITY).contains(&self.people.len()),
            "Invalid roster"
        );
        if let Some(check) = &self.check {
            ensure!(safe(&check.question, QUESTION), "Invalid question");
        }
        for p in &self.people {
            ensure!(valid_name(&p.name), "Invalid name");
            if let Vote::Hold(s) = &p.vote {
                ensure!(safe(s, REASON), "Invalid reason");
            }
        }
        Ok(())
    }
}

impl Entry {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.by.as_deref().is_none_or(valid_name) && safe(&self.text, MESSAGE),
            "Invalid entry"
        );
        Ok(())
    }
}

impl Event {
    // A pasted invitation can point to an untrusted server. Never render its raw text.
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::Welcome(v) => {
                ensure!(safe(&v.title, 48) && v.log.len() <= HISTORY, "Invalid room");
                v.state.validate()?;
                for e in &v.log {
                    e.validate()?;
                }
            }
            Self::Update(e, s) => {
                e.validate()?;
                s.validate()?;
            }
            Self::Closed(s) | Self::Notice(s) => ensure!(safe(s, 180), "Invalid notice"),
            Self::Ping => {}
        }
        Ok(())
    }
}

impl View {
    pub fn append(&mut self, entry: Entry) {
        if self.log.len() == HISTORY {
            self.log.pop_front();
        }
        self.log.push_back(entry);
    }
}

pub type Feed = mpsc::Sender<Event>;

pub enum Input {
    Join {
        id: u64,
        name: String,
        key: Secret,
        feed: Feed,
    },
    Do(u64, Action),
    Leave(u64),
}

struct Peer {
    name: String,
    vote: Vote,
    feed: Feed,
}

pub struct Room {
    title: String,
    peers: BTreeMap<u64, Peer>,
    log: VecDeque<Entry>,
    next: u64,
    check: Option<Check>,
    secret: watch::Sender<Secret>,
}

impl Room {
    pub fn new(title: String, host: String, feed: Feed, secret: watch::Sender<Secret>) -> Self {
        let mut room = Self {
            title,
            peers: BTreeMap::new(),
            log: VecDeque::new(),
            next: 1,
            check: None,
            secret,
        };
        room.add(HOST, host, feed);
        room
    }

    fn state(&self) -> State {
        State {
            check: self.check.clone(),
            people: self
                .peers
                .values()
                .map(|p| Member {
                    name: p.name.clone(),
                    vote: p.vote.clone(),
                })
                .collect(),
        }
    }

    fn add(&mut self, id: u64, name: String, feed: Feed) {
        self.peers.insert(
            id,
            Peer {
                name: name.clone(),
                vote: Vote::Pending,
                feed: feed.clone(),
            },
        );
        let _ = feed.try_send(Event::Welcome(View {
            title: self.title.clone(),
            state: self.state(),
            log: self.log.clone(),
        }));
        self.publish(
            None,
            if id == HOST {
                format!("{name} opened the room")
            } else {
                format!("{name} joined")
            },
        );
    }

    fn publish(&mut self, by: Option<String>, text: String) {
        let e = Entry {
            id: self.next,
            seconds: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            by,
            text,
        };
        self.next += 1;
        let event = Event::Update(e.clone(), self.state());
        if self.log.len() == HISTORY {
            self.log.pop_front();
        }
        self.log.push_back(e);
        let mut stalled = Vec::new();
        for (&id, peer) in &self.peers {
            if peer.feed.try_send(event.clone()).is_err() {
                stalled.push(id);
            }
        }
        // A slow receiver must never stop the others or skip part of an active check.
        for id in stalled {
            self.remove(id, "lost connection");
        }
    }

    fn reset(&mut self) {
        self.check = None;
        for peer in self.peers.values_mut() {
            peer.vote = Vote::Pending;
        }
    }

    fn remove(&mut self, id: u64, why: &str) {
        let Some(peer) = self.peers.remove(&id) else {
            return;
        };
        let mut text = format!("{} {why}", peer.name);
        if self.check.is_some() {
            self.reset();
            text.push_str(". Check cancelled because the team changed.");
        }
        self.publish(None, text);
    }

    pub fn process(&mut self, input: Input) -> bool {
        match input {
            Input::Join {
                id,
                name,
                key,
                feed,
            } => {
                let decline = if !bool::from(self.secret.borrow().ct_eq(&key)) {
                    Some("Invalid invitation. Request the current code from the host.")
                } else if !valid_name(&name) {
                    Some("Use 1–16 ASCII letters, digits, dots, hyphens or underscores.")
                } else if self.peers.len() >= CAPACITY {
                    Some("Room full. Try again when someone leaves.")
                } else if self
                    .peers
                    .values()
                    .any(|p| p.name.eq_ignore_ascii_case(&name))
                {
                    Some("Name in use. Choose another name or wait for your old session to expire.")
                } else {
                    None
                };
                if let Some(reason) = decline {
                    let _ = feed.try_send(Event::Closed(reason.into()));
                } else {
                    self.add(id, name, feed);
                }
            }
            Input::Leave(id) => self.remove(id, "left"),
            Input::Do(id, action) => {
                if let Err(reason) = self.act(id, action)
                    && let Some(p) = self.peers.get(&id)
                {
                    let _ = p.feed.try_send(Event::Notice(reason.into()));
                }
            }
        }
        self.peers.contains_key(&HOST)
    }

    fn act(&mut self, id: u64, action: Action) -> Result<(), &'static str> {
        let peer = self.peers.get_mut(&id).ok_or("Session expired")?;
        let name = peer.name.clone();
        match action {
            Action::Chat(s) => {
                if !safe(&s, MESSAGE) {
                    return Err("Use one line of up to 1024 UTF-8 bytes.");
                }
                self.publish(Some(name), s);
            }
            Action::Vote { check, answer } => {
                if self.check.as_ref().is_none_or(|c| c.id != check) {
                    return Err("Check changed. Review the current question before answering.");
                }
                if peer.vote == answer {
                    return Err("Your answer is already recorded.");
                }
                let message = match &answer {
                    Vote::Ready => format!("{name} is ready"),
                    Vote::Pending => format!("{name} withdrew their answer"),
                    Vote::Hold(reason) if safe(reason, REASON) => {
                        format!("{name} put a hold on the check: {reason}")
                    }
                    _ => return Err("Give a reason of up to 80 UTF-8 bytes."),
                };
                peer.vote = answer;
                self.publish(None, message);
            }
            _ if id != HOST => return Err("Only the host can do that."),
            Action::Ask(question) => {
                if !safe(&question, QUESTION) {
                    return Err("Ask a question of up to 120 UTF-8 bytes.");
                }
                self.reset();
                self.check = Some(Check {
                    id: self.next,
                    question: question.clone(),
                });
                self.publish(None, format!("{name} started a check: {question}"));
            }
            Action::End => {
                if self.check.is_none() {
                    return Err("No check is open.");
                }
                let (ready, held) = self.state().counts();
                self.reset();
                self.publish(
                    None,
                    format!(
                        "{name} ended the check. {ready}/{} ready, {held} on hold.",
                        self.peers.len()
                    ),
                );
            }
            Action::Rotate => {
                self.rotate()?;
                self.publish(None, "Host replaced the invitation code".into());
            }
            Action::Kick(target) => {
                let Some((&guest, p)) = self
                    .peers
                    .iter()
                    .find(|(_, p)| p.name.eq_ignore_ascii_case(&target))
                else {
                    return Err("No one here uses that name.");
                };
                if guest == HOST {
                    return Err("The host cannot be removed.");
                }
                self.rotate()?;
                let _ = p
                    .feed
                    .try_send(Event::Closed("The host removed you from the room.".into()));
                self.remove(guest, "was removed. Invitation code replaced");
            }
        }
        Ok(())
    }

    fn rotate(&self) -> Result<(), &'static str> {
        self.secret.send_replace(
            crate::net::new_secret()
                .map_err(|_| "Could not create a new code. Previous code still active.")?,
        );
        Ok(())
    }

    pub fn close(self) {
        for p in self.peers.values() {
            let _ = p
                .feed
                .try_send(Event::Closed("The host closed the room.".into()));
        }
    }
}
