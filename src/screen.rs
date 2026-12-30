//! Render from the latest room state. Long messages wrap on grapheme boundaries.
use crate::{
    net::Admin,
    room::{Entry, Member, State, Vote},
    ui::{Model, Page},
};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Paragraph, Wrap},
};
use std::sync::LazyLock;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

const INK: Color = Color::Rgb(16, 25, 35);
const BAND: Color = Color::Rgb(26, 40, 54);
const CARD: Color = Color::Rgb(24, 52, 59);
const WHITE: Color = Color::Rgb(234, 241, 247);
const MUTED: Color = Color::Rgb(161, 181, 200);
const GREEN: Color = Color::Rgb(117, 224, 195);
const SKY: Color = Color::Rgb(139, 197, 255);
const AMBER: Color = Color::Rgb(255, 203, 121);
const LILAC: Color = Color::Rgb(206, 181, 255);
static MONO: LazyLock<bool> = LazyLock::new(|| std::env::var_os("NO_COLOR").is_some());

fn color(fg: Color) -> Style {
    if *MONO {
        Style::default()
    } else {
        Style::default().fg(fg)
    }
}
fn bold(fg: Color) -> Style {
    color(fg).add_modifier(Modifier::BOLD)
}
fn bg(c: Color) -> Style {
    if *MONO {
        Style::default()
    } else {
        Style::default().bg(c)
    }
}

fn text(frame: &mut Frame, x: u16, y: u16, width: u16, s: impl Into<String>, style: Style) {
    frame.render_widget(
        Paragraph::new(s.into()).style(style),
        Rect::new(x, y, width, 1),
    );
}

fn fill(frame: &mut Frame, rect: Rect, c: Color) {
    frame.render_widget(Block::new().style(bg(c)), rect);
}

fn split(s: &str, max: usize) -> Vec<&str> {
    let mut rows = Vec::new();
    let mut tail = s;
    while tail.len() > max {
        let mut count = 0;
        let mut limit = 0;
        let mut space = None;
        for (i, g) in tail.grapheme_indices(true) {
            if count + g.width() > max {
                break;
            }
            count += g.width();
            limit = i + g.len();
            if g == " " {
                space = Some(limit);
            }
        }
        if limit == 0 || limit == tail.len() {
            break;
        }
        let at = space.filter(|point| *point >= limit / 2).unwrap_or(limit);
        rows.push(tail[..at].trim_end());
        tail = tail[at..].trim_start();
    }
    rows.push(tail);
    rows
}

fn label(member: &Member, active: bool) -> (&'static str, Color) {
    if !active {
        return ("here", MUTED);
    }
    match member.vote {
        Vote::Hold(_) => ("HOLD", AMBER),
        Vote::Ready => ("ready", GREEN),
        Vote::Pending => ("wait", MUTED),
    }
}

fn summary(state: &State) -> (String, Color) {
    let (ready, holds) = state.counts();
    let n = state.people.len();
    if holds > 0 {
        (format!("{ready}/{n} ready   {holds} on hold"), AMBER)
    } else if ready == n {
        (format!("All {n} ready"), GREEN)
    } else {
        (format!("{ready}/{n} ready   {} waiting", n - ready), SKY)
    }
}

fn check(frame: &mut Frame, m: &Model, w: u16) -> u16 {
    let state = &m.view.state;
    let Some(check) = state.check.as_ref() else {
        return 2;
    };
    let lines = split(&check.question, usize::from(w - 4));
    let (mut summary, mut tint) = summary(state);
    if m.disconnected.is_some() {
        summary = "Last known answers".into();
        tint = AMBER;
    }
    // Compact screens keep the entire question and reserve at least one chat line.
    let compact = frame.area().height < lines.len() as u16 + 13;
    let top = if compact { 1 } else { 2 };
    let height = lines.len() as u16 + top;
    fill(frame, Rect::new(0, top, w, height), CARD);
    text(frame, 2, top, 12, "TEAM CHECK", bold(GREEN));
    text(
        frame,
        w - 2 - summary.len() as u16,
        top,
        w - 4,
        summary,
        bold(tint),
    );
    for (i, line) in lines.iter().enumerate() {
        text(frame, 2, top + 1 + i as u16, w - 4, *line, bold(WHITE));
    }
    if compact {
        return top + height;
    }
    text(
        frame,
        2,
        1 + height,
        w - 4,
        if w >= 68 {
            "/ready    /hold REASON    /undo    F2  See everyone’s answer"
        } else {
            "/ready   /hold REASON   F2  Details"
        },
        color(MUTED),
    );
    height + 2
}

fn roster(frame: &mut Frame, m: &Model, area: Rect) {
    fill(frame, area, BAND);
    let state = &m.view.state;
    let x = area.x + 2;
    let w = area.width - 4;
    text(
        frame,
        x,
        area.y,
        w,
        format!("PEOPLE  /  {}", state.people.len()),
        bold(SKY),
    );
    for (i, person) in state
        .people
        .iter()
        .enumerate()
        .take(area.height.saturating_sub(3) as usize)
    {
        let y = area.y + 2 + i as u16;
        let (tag, tint) = label(person, state.check.is_some());
        let name = if person.name == m.me {
            bold(GREEN)
        } else {
            color(WHITE)
        };
        text(frame, x, y, w - 6, &person.name, name);
        text(frame, x + w - 5, y, 5, format!("{tag:>5}"), color(tint));
    }
    let y = area.bottom() - 1;
    if state.people.len() + 3 > usize::from(area.height) {
        text(frame, x, y, w, "F2  Show everyone", color(AMBER));
    } else if let Some(host) = state.people.first() {
        text(
            frame,
            x,
            y,
            w,
            format!("Host   {}", host.name),
            color(MUTED),
        );
    }
}

type Row = Line<'static>;
fn body(e: &Entry, m: &Model, width: usize) -> Vec<Row> {
    let mut spans = Vec::new();
    if width >= 52 {
        let minutes = (e.seconds / 60) % 1440;
        spans.push(Span::styled(
            format!("{:02}:{:02}  ", minutes / 60, minutes % 60),
            color(MUTED),
        ));
    }
    if let Some(name) = &e.by {
        let c = if name == &m.me {
            GREEN
        } else if m.view.state.people.first().is_some_and(|p| p.name == *name) {
            LILAC
        } else {
            SKY
        };
        spans.push(Span::styled(format!("{name}  "), bold(c)));
    }
    let prose = if e.by.is_some() {
        WHITE
    } else if e.text.contains("hold") || e.text.contains("cancelled") {
        AMBER
    } else {
        MUTED
    };
    let prefix: usize = spans.iter().map(Span::width).sum();
    let mut out = Vec::new();
    for (i, part) in split(&e.text, width - prefix).iter().enumerate() {
        let mut row = if i == 0 {
            std::mem::take(&mut spans)
        } else {
            vec![Span::raw(" ".repeat(prefix))]
        };
        row.push(Span::styled(part.to_string(), color(prose)));
        out.push(Line::from(row));
    }
    out
}

fn chat(frame: &mut Frame, m: &mut Model, area: Rect) {
    let width = usize::from(area.width);
    let mut lines = Vec::new();
    let mut incoming = 0;
    for (i, e) in m.view.log.iter().rev().enumerate() {
        if !m.filter.is_empty()
            && !e.text.to_lowercase().contains(&m.filter)
            && !e
                .by
                .as_deref()
                .is_some_and(|name| name.to_lowercase().contains(&m.filter))
        {
            continue;
        }
        let rows = body(e, m, width);
        if i < m.unread {
            incoming += rows.len();
        }
        lines.extend(rows.into_iter().rev());
        // Older rows cannot affect this viewport, even if new entries arrived mid-scroll.
        if i + 1 >= m.unread && lines.len() >= m.scroll + incoming + usize::from(area.height) {
            break;
        }
    }
    if lines.is_empty() {
        lines.push(Line::styled(
            "No matching messages. Esc clears the filter.",
            color(MUTED),
        ));
    }
    let heading = if area.height > 3 { 2 } else { 0 };
    let count = usize::from(area.height - heading);
    m.page_size = count.saturating_sub(1).max(1);
    m.scroll = (m.scroll + incoming).min(lines.len().saturating_sub(count));
    m.unread = 0;
    let title = if m.scroll > 0 {
        format!("EARLIER    +{} lines below   End  Live", m.scroll)
    } else if !m.filter.is_empty() {
        format!("FILTER    {}    Esc  Clear", m.filter)
    } else if width >= 52 {
        "ROOM LOG    UTC".into()
    } else {
        "ROOM LOG".into()
    };
    if heading > 0 {
        text(frame, area.x, area.y, area.width, title, bold(MUTED));
    }
    let visible: Vec<_> = lines.into_iter().skip(m.scroll).take(count).rev().collect();
    frame.render_widget(
        Paragraph::new(visible),
        Rect::new(area.x, area.y + heading, area.width, count as u16),
    );
    if m.host && m.view.log.len() == 1 && count >= 5 {
        text(
            frame,
            area.x,
            area.y + 4,
            area.width,
            "F3   Invite a teammate",
            bold(GREEN),
        );
        text(
            frame,
            area.x,
            area.y + 5,
            area.width,
            "/ask   Start a readiness check",
            color(WHITE),
        );
        if count >= 6 {
            text(
                frame,
                area.x,
                area.y + 6,
                area.width,
                "F1   Explore commands",
                color(MUTED),
            );
        }
    }
}

fn panel(frame: &mut Frame, m: &mut Model, admin: Option<&Admin>, area: Rect) {
    let mut rows: Vec<Row> = vec![];
    let width = usize::from(area.width);
    let mut line = |s: &str, style| {
        rows.extend(
            split(s, width)
                .iter()
                .map(|s| Line::styled(s.to_string(), style)),
        );
    };
    match m.page {
        Page::Invite => {
            let Some(admin) = admin else {
                return;
            };
            line("INVITE A TEAMMATE", bold(GREEN));
            line("", color(WHITE));
            line(
                "1   Run this command in their terminal. Choose a unique name.",
                color(MUTED),
            );
            let example_name = if m
                .view
                .state
                .people
                .iter()
                .any(|p| p.name.eq_ignore_ascii_case("Lee"))
            {
                "Sam"
            } else {
                "Lee"
            };
            line(
                &format!("nightwire join {} --name {example_name}", admin.address),
                bold(WHITE),
            );
            line("", color(WHITE));
            line(
                "2   Share the code privately. Paste it at the hidden prompt.",
                color(MUTED),
            );
            if width >= 64 {
                line(&admin.invitation(), bold(AMBER));
            } else {
                line(
                    "Widen this terminal to 68 columns to reveal the code.",
                    bold(AMBER),
                );
            }
            line("", color(WHITE));
            if admin.address.ip().is_loopback() {
                line(
                    "Local only. To reach other devices, host on a LAN or VPN IP.",
                    color(SKY),
                );
            }
            line(
                "Anyone with the code can read up to 100 recent entries.",
                color(WHITE),
            );
            line(
                "/rotate replaces this code without disconnecting current guests.",
                color(WHITE),
            );
        }
        Page::Status => {
            let state = &m.view.state;
            line(
                if m.disconnected.is_some() {
                    "LAST KNOWN TEAM"
                } else {
                    "TEAM STATUS"
                },
                bold(GREEN),
            );
            if let Some(check) = &state.check {
                line(&check.question, bold(WHITE));
                let (s, tint) = summary(state);
                line(&s, bold(tint));
            }
            line("", color(WHITE));
            for (i, p) in state.people.iter().enumerate() {
                let (l, tint) = label(p, state.check.is_some());
                let role = match (i == 0, p.name == m.me) {
                    (true, true) => "host · you",
                    (true, _) => "host",
                    (_, true) => "you",
                    _ => "",
                };
                line(&format!("{l:>5}   {:16}  {role}", p.name), bold(tint));
                if let Vote::Hold(s) = &p.vote {
                    line(&format!("        {s}"), color(WHITE));
                }
            }
        }
        Page::Help => {
            line("NIGHTWIRE    /    KEYBOARD", bold(GREEN));
            line(
                "Enter sends a message. Start with // to send a literal slash.",
                color(WHITE),
            );
            line(
                "Left / Right   Edit text      Home / End   Start / finish",
                color(WHITE),
            );
            line(
                "Ctrl+U   Clear draft      Ctrl+C twice   Leave the room",
                color(WHITE),
            );
            line(
                "PgUp / PgDn   Read back      Esc   Return to live chat",
                color(WHITE),
            );
            line("Ctrl+R   Retry a disconnected guest session", color(WHITE));
            line("", color(WHITE));
            line("EVERYONE", bold(SKY));
            line("/ready         Confirm the current check", color(WHITE));
            line(
                "/hold REASON   Flag a blocker in up to 80 UTF-8 bytes",
                color(WHITE),
            );
            line("/undo          Withdraw your answer", color(WHITE));
            line(
                "/find TEXT     Filter 100 recent entries. Esc clears it.",
                color(WHITE),
            );
            line(
                "/status   F2   See answers, blockers and names",
                color(WHITE),
            );
            line("/exit          Confirm before leaving", color(WHITE));
            if m.host {
                line("", color(WHITE));
                line("HOST", bold(SKY));
                line(
                    "/invite   F3   Show the address and private code",
                    color(WHITE),
                );
                line(
                    "/ask QUESTION  Start a fresh check and clear answers",
                    color(WHITE),
                );
                line(
                    "/end           Record totals and clear the check",
                    color(WHITE),
                );
                line(
                    "/rotate        Replace the code for future joins",
                    color(WHITE),
                );
                line(
                    "/kick NAME     Remove a guest and replace the code",
                    color(WHITE),
                );
            }
        }
        _ => return,
    }
    m.page_size = usize::from(area.height.saturating_sub(1)).max(1);
    let limit = rows.len().saturating_sub(area.height.into());
    // For reference pages, Page Down advances from the first line.
    m.scroll = m.scroll.min(limit);
    frame.render_widget(Paragraph::new(rows).scroll((m.scroll as u16, 0)), area);
}

fn footer(frame: &mut Frame, m: &Model, w: u16, h: u16) {
    let field = h - 4;
    fill(frame, Rect::new(0, field, w, 3), BAND);
    let status = if m.page == Page::Exit {
        if m.host {
            "Close the room for everyone?  Y / Ctrl+C  Confirm    Esc  Stay"
        } else {
            "Leave this room?  Y / Ctrl+C  Confirm    Esc  Stay"
        }
    } else if m.page != Page::Chat {
        "Esc  Back to chat     PgUp / PgDn  Scroll"
    } else if !m.notice.is_empty() {
        &m.notice
    } else if m.joining {
        "Reconnecting…"
    } else if let Some(msg) = &m.disconnected {
        msg
    } else {
        ""
    };
    if status.is_empty() {
        let label = format!("{}  >", m.me);
        text(frame, 2, field + 1, w - 4, &label, bold(GREEN));
        let x = 3 + label.len() as u16;
        let width = w - x - 2;
        let (s, cursor) = m.editor.view(usize::from(width));
        if s.is_empty() && m.editor.text.is_empty() {
            text(
                frame,
                x,
                field + 1,
                width,
                "Type a message or /help",
                color(MUTED),
            );
        } else {
            text(frame, x, field + 1, width, s, color(WHITE));
        }
        frame.set_cursor_position(Position::new(x + cursor as u16, field + 1));
    } else {
        frame.render_widget(
            Paragraph::new(status)
                .style(bold(if m.page == Page::Chat || m.page == Page::Exit {
                    AMBER
                } else {
                    GREEN
                }))
                .wrap(Wrap { trim: true }),
            Rect::new(2, field, w - 4, 3),
        );
    }
    let hint = if m.disconnected.is_some() && !m.host {
        "Ctrl+R  Reconnect    Ctrl+C  Leave"
    } else if m.page == Page::Exit {
        "Closing discards this session."
    } else if w < 72 {
        if m.host {
            "F1 Help  F2 Team  F3 Invite  ^C Exit"
        } else {
            "F1 Help   F2 Team   Ctrl+C Leave"
        }
    } else if m.host {
        "F1  Help    F2  Team    F3  Invite    PgUp  History    Ctrl+C  Close"
    } else {
        "F1  Help    F2  Team    PgUp  History    Ctrl+C  Leave"
    };
    text(frame, 2, h - 1, w - 4, hint, color(MUTED));
}

pub fn draw(frame: &mut Frame, m: &mut Model, admin: Option<&Admin>) {
    let area = frame.area();
    let (w, h) = (area.width, area.height);
    fill(frame, area, INK);
    if w < 42 || h < 14 {
        frame.render_widget(
            Paragraph::new(
                "Nightwire needs 42 columns and 14 rows. Resize or press Ctrl+C twice to exit.",
            )
            .style(color(WHITE))
            .wrap(Wrap { trim: true }),
            area,
        );
        return;
    }
    fill(frame, Rect::new(0, 0, w, 1), BAND);
    fill(frame, Rect::new(0, 0, 13, 1), GREEN);
    text(frame, 2, 0, 10, "NIGHTWIRE", bold(INK));
    let tag = if m.disconnected.is_some() {
        "OFFLINE".into()
    } else if m.host {
        format!("HOST   {} here", m.view.state.people.len())
    } else {
        format!("TLS 1.3   {} here", m.view.state.people.len())
    };
    let tx = w - tag.len() as u16 - 2;
    text(frame, 15, 0, tx - 16, &m.view.title, bold(WHITE));
    text(
        frame,
        tx,
        0,
        w,
        tag,
        bold(if m.disconnected.is_none() {
            GREEN
        } else {
            AMBER
        }),
    );
    let y = if m.page == Page::Chat || m.page == Page::Exit {
        let y = check(frame, m, w);
        if y > 2 && h >= y + 9 { y + 1 } else { y }
    } else {
        2
    };
    let height = (h - 5).saturating_sub(y);
    if height >= 1 {
        let mut content = Rect::new(2, y, w - 4, height);
        if m.page == Page::Chat || m.page == Page::Exit {
            if w >= 88 && height >= 3 {
                roster(frame, m, Rect::new(w - 29, y, 29, height));
                content.width = w - 33;
            }
            chat(frame, m, content);
        } else {
            panel(frame, m, admin, content);
        }
    }
    footer(frame, m, w, h);
}
