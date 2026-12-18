//! The connection against a pretend TriCaster, over real sockets.

mod mock;

use std::time::Duration;

use mock::Mock;
use tricaster_control::tricaster::{
    Channel, Connection, Endpoint, Event, Link, Player, PlayerCommand, Shortcut, Status, video, vu,
};

const PATIENCE: Duration = Duration::from_secs(5);

async fn start(mock: &Mock) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    tokio::spawn(mock.clone().serve(listener));
    address
}

async fn until<T>(events: &async_channel::Receiver<Event>, mut pick: impl FnMut(Event) -> Option<T>) -> T {
    tokio::time::timeout(PATIENCE, async {
        loop {
            if let Some(found) = pick(events.recv().await.unwrap()) {
                return found;
            }
        }
    })
    .await
    .expect("the expected event never came")
}

async fn until_true(what: &str, mut check: impl FnMut() -> bool) {
    tokio::time::timeout(PATIENCE, async {
        while !check() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out: {what}"));
}

fn connected(e: Event) -> Option<()> {
    matches!(e, Event::Link(l) if l.status() == Status::Connected).then_some(())
}

fn state(name: &'static str, value: &'static str) -> impl FnMut(Event) -> Option<()> {
    move |e| match e {
        Event::States(s) => s.iter().any(|(n, v)| n == name && v == value).then_some(()),
        _ => None,
    }
}

#[tokio::test]
async fn sends_over_the_socket_and_hears_changes() {
    let mock = Mock::new(true, None, false);
    let address = start(&mock).await;
    let (c, events) = Connection::open(Endpoint::new(&address, None).unwrap());
    until(&events, connected).await;

    c.send(&Shortcut::Volume(Channel::new("input1"), -12.5));
    until(&events, state("input1_volume", "-12.5")).await;
    assert_eq!(
        mock.log(),
        [("ws", "input1_volume".to_string(), Some("-12.5".to_string()))]
    );

    mock.set("input2_mute", "true");
    until(&events, state("input2_mute", "true")).await;

    c.send(&Shortcut::Player(
        Player::Ddr1,
        PlayerCommand::PlayFile(r"D:\R&B <1>.mov".into()),
    ));
    until(&events, |e| {
        matches!(e, Event::Changed(d) if d == "ddr_playlist").then_some(())
    })
    .await;
    assert_eq!(mock.log()[1].0, "xml");
    assert_eq!(mock.clip_names("ddr1").last().unwrap(), "R&B <1>");
}

#[tokio::test]
async fn falls_back_to_http_in_order() {
    let mock = Mock::new(false, None, false);
    let address = start(&mock).await;
    let (c, events) = Connection::open(Endpoint::new(&address, None).unwrap());
    until(&events, |e| {
        matches!(
            e,
            Event::Link(Link {
                reading: Some(true),
                ..
            })
        )
        .then_some(())
    })
    .await;

    for i in 0..50 {
        c.send(&Shortcut::Volume(Channel::new("input1"), -(i as f64)));
    }
    c.send(&Shortcut::Mute(Channel::new("input1"), true));
    until_true("the mute arrives", || {
        mock.value("input1_mute").as_deref() == Some("true")
    })
    .await;
    assert_eq!(mock.value("input1_volume").as_deref(), Some("-49"));
    let log = mock.log();
    assert!(log.iter().all(|(via, ..)| *via == "http"));
    assert!(log.len() < 51, "old levels should have been skipped");

    // Nothing announces this one, so it has to be found by polling.
    mock.set("input3_mute", "true");
    until(&events, state("input3_mute", "true")).await;
}

#[tokio::test]
async fn logs_in_and_reports_refusals() {
    // "admin:secret"
    let mock = Mock::new(true, Some("Basic YWRtaW46c2VjcmV0"), false);
    let address = start(&mock).await;
    let (_c, events) = Connection::open(Endpoint::new(&address, Some(("admin", "secret"))).unwrap());
    until(&events, connected).await;

    let (_c, events) = Connection::open(Endpoint::new(&address, None).unwrap());
    let error = until(&events, |e| match e {
        Event::Error(text) if text.starts_with("State read") => Some(text),
        _ => None,
    })
    .await;
    assert!(error.contains("401"), "{error}");
}

#[tokio::test]
async fn offline_then_back_without_replaying_old_commands() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let (c, events) = Connection::open(Endpoint::new(&address.to_string(), None).unwrap());
    until(&events, |e| {
        matches!(e, Event::Link(l) if l.status() == Status::Offline).then_some(())
    })
    .await;
    c.send(&Shortcut::Mute(Channel::new("input1"), true));
    until(&events, |e| {
        matches!(e, Event::Error(t) if t.contains("input1_mute")).then_some(())
    })
    .await;

    let mock = Mock::new(true, None, false);
    let listener = tokio::net::TcpListener::bind(address).await.unwrap();
    tokio::spawn(mock.clone().serve(listener));
    until(&events, connected).await;
    assert!(mock.log().is_empty());
    c.send(&Shortcut::Solo(Channel::new("input1"), true));
    until(&events, state("input1_solo", "true")).await;
    assert_eq!(mock.log().len(), 1);
}

#[tokio::test]
async fn meters_and_video_arrive() {
    let mock = Mock::new(true, None, false);
    let endpoint = Endpoint::new(&start(&mock).await, None).unwrap();
    let (_guard, records) = vu::watch(endpoint.clone());
    let records = tokio::time::timeout(PATIENCE, records.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(records.len(), 44);

    let request = video::Request {
        source: "ddr1".into(),
        fps: 5,
        size: (320, 180),
    };
    let (_guard, updates) = video::watch(endpoint, request.clone());
    let first = tokio::time::timeout(PATIENCE, updates.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(first, video::Update::Live));
    let frame = tokio::time::timeout(PATIENCE, updates.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(frame, video::Update::Frame(f) if f.dimensions() == (320, 180)));

    let stills = Mock::new(false, None, false);
    let endpoint = Endpoint::new(&start(&stills).await, None).unwrap();
    let (_guard, updates) = video::watch(endpoint, request);
    let first = tokio::time::timeout(PATIENCE, updates.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(first, video::Update::Stills));
}
