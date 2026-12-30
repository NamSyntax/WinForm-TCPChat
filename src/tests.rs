use crate::{
    net::{self, Admin, Session, Ticket},
    room::*,
};
use tokio::{
    sync::{mpsc, watch},
    time::{Duration, timeout},
};

async fn start() -> (Session, Admin) {
    let (mut host, admin) = net::host(
        "127.0.0.1:0".parse().unwrap(),
        "Release".into(),
        "Nam".into(),
    )
    .await
    .unwrap();
    assert!(matches!(next(&mut host).await, Event::Welcome(_)));
    update(&mut host).await;
    (host, admin)
}
fn code(admin: &Admin) -> Ticket {
    Ticket::parse(admin.address, &admin.invitation()).unwrap()
}
async fn next(session: &mut Session) -> Event {
    timeout(Duration::from_secs(3), session.events.recv())
        .await
        .unwrap()
        .unwrap()
}
async fn update(session: &mut Session) -> (Entry, State) {
    let event = next(session).await;
    let Event::Update(e, s) = event else {
        panic!("expected update, got {event:?}");
    };
    (e, s)
}
async fn guest(admin: &Admin, name: &str) -> Session {
    let mut session = net::join(&code(admin), name).await.unwrap();
    assert!(matches!(next(&mut session).await, Event::Welcome(_)));
    update(&mut session).await;
    session
}
async fn send(session: &Session, cmd: Action) {
    session.commands.send(cmd).await.unwrap();
}

#[tokio::test]
async fn tcp_tls_echo_has_the_same_id_and_order_for_every_guest() {
    let (mut host, admin) = start().await;
    let mut guest1 = guest(&admin, "Min").await;
    let mut guest2 = guest(&admin, "Ren").await;
    update(&mut host).await;
    update(&mut host).await;
    update(&mut guest1).await;
    let messages = ["Xin chào Đà Lạt!", "Test the canary 🦀"];
    send(&guest1, Action::Chat(messages[0].into())).await;
    send(&guest2, Action::Chat(messages[1].into())).await;
    let mut ids = Vec::new();
    for _ in 0..2 {
        let (e, s) = update(&mut host).await;
        assert_eq!(s.people.len(), 3);
        assert!(messages.contains(&e.text.as_str()));
        let sender = if e.text == messages[0] { "Min" } else { "Ren" };
        assert_eq!(e.by.as_deref(), Some(sender));
        for session in [&mut guest1, &mut guest2] {
            let (other, _) = update(session).await;
            assert_eq!((other.id, &other.text), (e.id, &e.text));
        }
        ids.push(e.id);
    }
    assert_eq!(ids[0] + 1, ids[1]);
    drop(host);
    admin.finish().await;
    assert!(matches!(next(&mut guest1).await, Event::Closed(_)));
}

#[tokio::test]
async fn credentials_and_host_permissions_are_enforced_on_the_wire() {
    let (mut host, admin) = start().await;
    let (_, other) = start().await;
    let mut wrong = code(&other);
    wrong.address = admin.address;
    assert!(
        net::join(&wrong, "Lee")
            .await
            .err()
            .unwrap()
            .to_string()
            .contains("does not match")
    );
    let previous = code(&admin);
    let mut lee = guest(&admin, "Lee").await;
    update(&mut host).await;
    assert!(
        net::join(&previous, "lee")
            .await
            .err()
            .unwrap()
            .to_string()
            .contains("Name in use")
    );
    for denied in [
        Action::Ask("Ship?".into()),
        Action::Rotate,
        Action::Kick("Nam".into()),
        Action::End,
    ] {
        send(&lee, denied).await;
        assert!(matches!(next(&mut lee).await,Event::Notice(msg) if msg.contains("host")));
    }
    send(&host, Action::Rotate).await;
    update(&mut host).await;
    update(&mut lee).await;
    assert!(
        net::join(&previous, "Kai")
            .await
            .err()
            .unwrap()
            .to_string()
            .contains("Invalid invitation")
    );
    let after_rotation = code(&admin);
    send(&host, Action::Kick("Lee".into())).await;
    assert!(matches!(next(&mut lee).await,Event::Closed(msg) if msg.contains("removed")));
    assert!(net::join(&after_rotation, "Kai").await.is_err());
    let _ = guest(&admin, "Kai").await;
}

#[tokio::test]
async fn replacing_the_question_prevents_stale_answers_and_departure_cancels_the_check() {
    let (mut host, admin) = start().await;
    let mut lina = guest(&admin, "Lina").await;
    update(&mut host).await;
    send(&host, Action::Ask("Ship?".into())).await;
    let first = update(&mut lina).await.1.check.unwrap().id;
    update(&mut host).await;
    send(&host, Action::Ask("Rollback?".into())).await;
    let second = update(&mut lina).await.1.check.unwrap().id;
    update(&mut host).await;
    send(
        &lina,
        Action::Vote {
            check: first,
            answer: Vote::Ready,
        },
    )
    .await;
    assert!(matches!(next(&mut lina).await,Event::Notice(msg) if msg.contains("changed")));
    send(
        &lina,
        Action::Vote {
            check: second,
            answer: Vote::Hold("Waiting for QA".into()),
        },
    )
    .await;
    assert_eq!(update(&mut host).await.1.counts(), (0, 1));
    send(
        &host,
        Action::Vote {
            check: second,
            answer: Vote::Ready,
        },
    )
    .await;
    assert_eq!(update(&mut host).await.1.counts(), (1, 1));
    drop(lina);
    let (leave, s) = update(&mut host).await;
    assert!(s.check.is_none() && leave.text.contains("cancelled"));
    let mut rejoined = net::join(&code(&admin), "Lina").await.unwrap();
    let Event::Welcome(view) = next(&mut rejoined).await else {
        panic!()
    };
    assert_eq!(view.log.back().unwrap().id, leave.id);
    assert_eq!(view.state.counts(), (0, 0));
}

#[tokio::test]
async fn late_join_is_pending_and_every_answer_can_change() {
    let (mut host, admin) = start().await;
    send(&host, Action::Ask("Done?".into())).await;
    let check = update(&mut host).await.1.check.unwrap().id;
    send(
        &host,
        Action::Vote {
            check,
            answer: Vote::Ready,
        },
    )
    .await;
    update(&mut host).await;
    let jo = guest(&admin, "Jo").await;
    let s = update(&mut host).await.1;
    assert_eq!(s.people.len(), 2);
    assert_eq!(s.counts(), (1, 0));
    for (answer, counts) in [
        (Vote::Ready, (2, 0)),
        (Vote::Pending, (1, 0)),
        (Vote::Hold("CI".into()), (1, 1)),
    ] {
        send(&jo, Action::Vote { check, answer }).await;
        assert_eq!(update(&mut host).await.1.counts(), counts);
    }
    send(&host, Action::End).await;
    let (entry, state) = update(&mut host).await;
    assert!(entry.text.contains("1/2 ready, 1 on hold"));
    assert!(state.check.is_none());
}

#[tokio::test]
async fn room_caps_members_and_replays_only_the_latest_hundred_entries() {
    let (mut host, admin) = start().await;
    for i in 0..115 {
        send(&host, Action::Chat(format!("entry {i}"))).await;
        update(&mut host).await;
    }
    let mut peers = Vec::new();
    for n in 1..CAPACITY {
        let mut peer = net::join(&code(&admin), &format!("member{n}"))
            .await
            .unwrap();
        let Event::Welcome(view) = next(&mut peer).await else {
            panic!()
        };
        assert_eq!(view.log.len(), HISTORY);
        if n == 1 {
            assert_eq!(view.log.front().unwrap().text, "entry 15");
        }
        peers.push(peer);
        update(&mut host).await;
    }
    assert!(
        net::join(&code(&admin), "Extra")
            .await
            .err()
            .unwrap()
            .to_string()
            .contains("full")
    );
}

#[test]
fn stalled_peer_does_not_block_the_host() {
    let (feed, mut host) = mpsc::channel(QUEUE);
    let (secret, _) = watch::channel([0; 16]);
    let mut room = Room::new("Room".into(), "Nam".into(), feed, secret);
    let (feed, _stalled) = mpsc::channel(2);
    room.process(Input::Join {
        id: 1,
        name: "Lee".into(),
        key: [0; 16],
        feed,
    });
    room.process(Input::Do(HOST, Action::Ask("Ship?".into())));
    let mut last = None;
    while let Ok(e) = host.try_recv() {
        last = Some(e);
    }
    assert!(
        matches!(last,Some(Event::Update(e,s)) if s.people.len()==1 && s.check.is_none() && e.text.contains("cancelled"))
    );
}

#[test]
fn protocol_text_rejects_escape_sequences_bidi_overrides_and_control_characters() {
    for s in [
        "\x1b]52;download",
        "\u{202e}host",
        "\n",
        "\u{009b}",
        "   ",
        "\u{2068}",
    ] {
        assert!(!safe(s, MESSAGE));
        assert!(Event::Notice(s.into()).validate().is_err());
    }
    assert!(safe("Đà Lạt", 20));
    assert!(!safe("ươ", 3));
    for name in ["a b", "đ", "-abc", "Alex\n", "12345678901234567"] {
        assert!(!valid_name(name));
    }
    assert!(valid_name("a-1_23.b"));
}

/// Run the optimized test with --nocapture to inspect one established loopback room.
#[tokio::test]
async fn tcp_delivery_time() {
    let (mut host, admin) = start().await;
    let mut first = guest(&admin, "Lee").await;
    let mut second = guest(&admin, "Jo").await;
    update(&mut host).await;
    update(&mut host).await;
    update(&mut first).await;
    let mut samples = Vec::new();
    for n in 0..20 {
        let text = format!("{n:0128}");
        let start = std::time::Instant::now();
        send(&first, Action::Chat(text.clone())).await;
        let (a, b, c) = tokio::join!(update(&mut host), update(&mut first), update(&mut second));
        samples.push(start.elapsed().as_micros());
        for received in [a, b, c] {
            assert_eq!(received.0.text, text);
        }
    }
    samples.sort_unstable();
    println!(
        "20 messages, 128 bytes, two guests and host. Median {:.1} us, max {} us",
        (samples[9] + samples[10]) as f64 / 2.0,
        samples[19]
    );
}
