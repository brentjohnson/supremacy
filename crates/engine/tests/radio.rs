mod common;
use common::*;
use std::cell::RefCell;
use std::rc::Rc;
use supremacy_engine::*;

#[test]
fn broadcast_reaches_teammates_in_range_next_tick() {
    let inbox: Inbox = Rc::new(RefCell::new(vec![]));
    let listener = |inbox: &Inbox| -> Box<dyn Brain> {
        Box::new(Listener {
            inbox: inbox.clone(),
            f: |_: &mut UnitApi| {},
        })
    };
    let talker = brain(|api| {
        if api.tick() == 3 {
            api.broadcast(b"hello").unwrap();
        }
    });
    let mut w = World::new(
        Map::open(1000),
        [
            team(
                "a",
                vec![
                    (UnitKind::Scout, talker),
                    (UnitKind::Scout, listener(&inbox)),
                    (UnitKind::Scout, listener(&inbox)),
                ],
            ),
            team("b", vec![(UnitKind::Scout, listener(&inbox))]),
        ],
        1,
        Config::default(),
    );
    // Ids: 0 talker, 2 near friend, 3 far friend, 1 enemy next to the talker.
    place(&mut w, 0, 100, 500, 0);
    place(&mut w, 2, 390, 500, 0); // 290 m: in range
    place(&mut w, 3, 420, 500, 0); // 320 m: out of range
    place(&mut w, 1, 110, 500, 0); // enemy: never receives team radio
    for _ in 0..6 {
        w.step();
    }
    assert_eq!(
        *inbox.borrow(),
        vec![(4, 2, 0, b"hello".to_vec())],
        "sent on tick 3, delivered on tick 4"
    );
}

#[test]
fn direct_messages_and_limits() {
    let inbox: Inbox = Rc::new(RefCell::new(vec![]));
    let errors = Rc::new(RefCell::new(vec![]));
    let errs = errors.clone();
    let talker = brain(move |api| {
        if api.tick() == 0 {
            let mut e = errs.borrow_mut();
            e.push(api.send(1, b"to enemy"));
            e.push(api.send(0, b"to myself"));
            e.push(api.broadcast(&[0u8; 65]));
            e.push(api.send(3, b"one"));
            e.push(api.send(2, b"two"));
            e.push(api.broadcast(b"three"));
            e.push(api.broadcast(&[7u8; 64]));
            e.push(api.broadcast(b"five"));
        }
    });
    let mut w = World::new(
        Map::open(1000),
        [
            team(
                "a",
                vec![
                    (UnitKind::Scout, talker),
                    (
                        UnitKind::Scout,
                        Box::new(Listener {
                            inbox: inbox.clone(),
                            f: |_: &mut UnitApi| {},
                        }),
                    ),
                    (
                        UnitKind::Scout,
                        Box::new(Listener {
                            inbox: inbox.clone(),
                            f: |_: &mut UnitApi| {},
                        }),
                    ),
                ],
            ),
            team("b", vec![(UnitKind::Scout, idle())]),
        ],
        1,
        Config::default(),
    );
    w.step();
    w.step();
    use RadioError::*;
    assert_eq!(
        *errors.borrow(),
        vec![
            Err(NoSuchTeammate),
            Err(NoSuchTeammate),
            Err(TooLong),
            Ok(()),
            Ok(()),
            Ok(()),
            Ok(()),
            Err(QuotaExceeded)
        ]
    );
    let got: Vec<(u32, Vec<u8>)> = inbox
        .borrow()
        .iter()
        .map(|(_, me, _, d)| (*me, d.clone()))
        .collect();
    assert_eq!(
        got,
        vec![
            (2, b"two".to_vec()),
            (2, b"three".to_vec()),
            (2, vec![7u8; 64]),
            (3, b"one".to_vec()),
            (3, b"three".to_vec()),
            (3, vec![7u8; 64]),
        ]
    );
}
