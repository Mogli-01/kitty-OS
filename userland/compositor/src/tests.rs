extern crate std;
mod presentation;
mod render;
mod visibility;
use super::*;
use kitty_gfx::window_protocol::{BufferSlot, DamageRects, Request, decode_event, encode_request};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    vec,
    vec::Vec,
};

type Log = Rc<RefCell<Vec<(u32, &'static str)>>>;
struct Memory {
    id: u32,
    log: Log,
    info: Result<HandleInfo, Error>,
    size: Result<u64, Error>,
    fail_map: bool,
    read_limit: Option<usize>,
    color: Rc<Cell<[u8; 4]>>,
}
impl Drop for Memory {
    fn drop(&mut self) {
        self.log.borrow_mut().push((self.id, "close"));
    }
}
struct Mapped(Memory);
impl Drop for Mapped {
    fn drop(&mut self) {
        self.0.log.borrow_mut().push((self.0.id, "unmap"));
    }
}
impl MemoryHandle for Memory {
    type Mapping = Mapped;
    fn info(&self) -> Result<HandleInfo, Error> {
        self.info
    }
    fn byte_len(&self) -> Result<u64, Error> {
        self.size
    }
    fn map_read_only(self) -> Result<Mapped, Error> {
        self.log.borrow_mut().push((self.id, "map"));
        if self.fail_map {
            Err(Error::NO_MEMORY)
        } else {
            Ok(Mapped(self))
        }
    }
}
struct Packet {
    bytes: Vec<u8>,
    handles: [Option<Memory>; 8],
    result: Option<Result<usize, Error>>,
}
#[derive(Default)]
struct Wire {
    rx: VecDeque<Packet>,
    tx: Vec<Message<Event>>,
    sends: Option<Error>,
    receives: usize,
    closed: bool,
}
struct Channel {
    wire: Rc<RefCell<Wire>>,
    info: Result<HandleInfo, Error>,
}
impl Drop for Channel {
    fn drop(&mut self) {
        let mut w = self.wire.borrow_mut();
        w.closed = true;
        w.rx.clear();
    }
}
impl ClientChannel for Channel {
    type Handle = Memory;
    fn info(&self) -> Result<HandleInfo, Error> {
        self.info
    }
    fn try_send(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let mut w = self.wire.borrow_mut();
        if let Some(e) = w.sends {
            return Err(e);
        }
        w.tx.push(decode_event(bytes, 0).unwrap());
        Ok(())
    }
    fn try_receive(
        &mut self,
        bytes: &mut [u8; MAX_MESSAGE_BYTES],
        handles: &mut [Option<Memory>; 8],
    ) -> Result<usize, Error> {
        let mut w = self.wire.borrow_mut();
        w.receives += 1;
        let Some(p) = w.rx.pop_front() else {
            return Err(Error::AGAIN);
        };
        bytes[..p.bytes.len()].copy_from_slice(&p.bytes);
        *handles = p.handles;
        p.result.unwrap_or(Ok(p.bytes.len()))
    }
}
fn channel() -> (Channel, Rc<RefCell<Wire>>) {
    let wire = Rc::new(RefCell::new(Wire::default()));
    (
        Channel {
            wire: wire.clone(),
            info: Ok(HandleInfo {
                kind: CHANNEL_KIND,
                rights: Rights::READ.union(Rights::WRITE),
            }),
        },
        wire,
    )
}
fn memory(id: u32, log: &Log) -> Memory {
    Memory {
        id,
        log: log.clone(),
        info: Ok(HandleInfo {
            kind: kitty_syscall::MEMORY_KIND,
            rights: Rights::READ.union(Rights::MAP),
        }),
        size: Ok(4096),
        fail_map: false,
        read_limit: None,
        color: Rc::new(Cell::new([0, 0, 0, 255])),
    }
}
fn packet(w: &Rc<RefCell<Wire>>, body: Request<'_>, serial: u32, handles: [Option<Memory>; 8]) {
    let mut bytes = [0; MAX_MESSAGE_BYTES];
    let len = encode_request(Message { serial, body }, &mut bytes).unwrap();
    w.borrow_mut().rx.push_back(Packet {
        bytes: bytes[..len].to_vec(),
        handles,
        result: None,
    });
}
fn request(w: &Rc<RefCell<Wire>>, body: Request<'_>) {
    packet(w, body, 1, core::array::from_fn(|_| None));
}
fn server() -> WindowServer<Channel> {
    WindowServer::new(600, 400, 20, 16).unwrap()
}
fn round(s: &mut WindowServer<Channel>, time: &Cell<u64>) -> RoundReport {
    s.poll_round(|| {
        time.set(time.get() + 1);
        Ok(time.get())
    })
    .unwrap()
}
fn connect(s: &mut WindowServer<Channel>, time: &Cell<u64>) -> (ClientId, Rc<RefCell<Wire>>) {
    let (c, w) = channel();
    let id = s.admit("Editor", 32, c).unwrap();
    request(&w, Request::Hello);
    round(s, time);
    round(s, time);
    (id, w)
}
fn create(
    s: &mut WindowServer<Channel>,
    w: &Rc<RefCell<Wire>>,
    time: &Cell<u64>,
    client: ClientId,
) -> WindowTarget {
    request(
        w,
        Request::CreateWindow {
            width: 16,
            height: 16,
            title: "notes",
        },
    );
    round(s, time);
    round(s, time);
    // Policy fixtures model immediate metadata presentation. Delayed frame
    // tests below construct requests and call present_with explicitly.
    s.present_with(
        |_| Ok::<_, Error>(()),
        || {
            time.set(time.get() + 1);
            Ok(time.get())
        },
    )
    .unwrap();
    let window = w
        .borrow()
        .tx
        .iter()
        .rev()
        .find_map(|m| match m.body {
            Event::Window { window, .. } => Some(window),
            _ => None,
        })
        .unwrap();
    WindowTarget { client, window }
}
fn attach(w: &Rc<RefCell<Wire>>, target: WindowTarget, slot: BufferSlot, memory: Memory) {
    let mut handles = core::array::from_fn(|_| None);
    handles[7] = Some(memory);
    packet(
        w,
        Request::AttachBuffer {
            window: target.window,
            slot,
        },
        55,
        handles,
    );
}
fn commit(w: &Rc<RefCell<Wire>>, target: WindowTarget, slot: BufferSlot) {
    request(
        w,
        Request::Commit {
            window: target.window,
            slot,
            damage: DamageRects::from_slice(&[]),
        },
    );
}

#[test]
fn admission_checks_trusted_labels_exact_rights_and_capacity() {
    let mut s = server();
    for label in [
        "",
        "bad\nname",
        "name\u{202e}",
        "abcdefghijklmnopqrstuvwxyz1234567",
    ] {
        let (c, w) = channel();
        assert_eq!(s.admit(label, 32, c), Err(AdmissionError::InvalidLabel));
        assert!(w.borrow().closed);
    }
    for rights in [
        Rights::READ,
        Rights::READ.union(Rights::WRITE).union(Rights::TRANSFER),
    ] {
        let (mut c, w) = channel();
        c.info.as_mut().unwrap().rights = rights;
        assert_eq!(
            s.admit("Editor", 32, c),
            Err(AdmissionError::InvalidChannel)
        );
        assert!(w.borrow().closed);
    }
    let (mut c, w) = channel();
    c.info.as_mut().unwrap().kind = kitty_syscall::MEMORY_KIND;
    assert_eq!(
        s.admit("Editor", 32, c),
        Err(AdmissionError::InvalidChannel)
    );
    assert!(w.borrow().closed);
    for _ in 0..MAX_CLIENTS {
        s.admit("Editor", 32, channel().0).unwrap();
    }
    let (c, w) = channel();
    assert_eq!(
        s.admit("Editor", 32, c),
        Err(AdmissionError::Service(ServiceError::Scene(
            SceneError::ClientLimit
        )))
    );
    assert!(w.borrow().closed);
}

#[test]
fn replies_block_reads_and_wait_interests_until_sent_in_order() {
    let mut s = server();
    let time = Cell::new(0);
    let (c, w) = channel();
    let id = s.admit("Editor", 32, c).unwrap();
    request(&w, Request::Hello);
    request(
        &w,
        Request::CreateWindow {
            width: 16,
            height: 16,
            title: "notes",
        },
    );
    assert_eq!(round(&mut s, &time).received, 1);
    assert_eq!(s.readable_channels().count(), 0);
    w.borrow_mut().sends = Some(Error::AGAIN);
    for _ in 0..4 {
        let report = round(&mut s, &time);
        assert_eq!(report.received, 0);
        assert!(report.stalled);
    }
    assert_eq!(w.borrow().receives, 1);
    w.borrow_mut().sends = None;
    round(&mut s, &time);
    round(&mut s, &time);
    assert!(matches!(
        w.borrow().tx.as_slice(),
        [
            Message {
                body: Event::Welcome { .. },
                ..
            },
            Message {
                body: Event::Window { .. },
                ..
            },
            Message {
                body: Event::Focus { focused: true, .. },
                ..
            }
        ]
    ));
    assert_eq!(s.trusted_label(id), Some("Editor"));
    assert_eq!(s.readable_channels().count(), 1);
}

#[test]
fn invalid_wire_and_handshake_close_received_handles_and_existing_mappings() {
    for case in 0..8 {
        let log = Log::default();
        let mut s = server();
        let time = Cell::new(0);
        let (id, w) = connect(&mut s, &time);
        let t = create(&mut s, &w, &time, id);
        attach(&w, t, BufferSlot::First, memory(1, &log));
        round(&mut s, &time);
        let mut handles = core::array::from_fn(|_| None);
        handles[0] = Some(memory(2, &log));
        let mut bytes = vec![0; MAX_MESSAGE_BYTES];
        let len = if case == 3 {
            encode_control(
                Message {
                    serial: 1,
                    body: Control::NewClient { label: "Evil" },
                },
                &mut bytes,
            )
            .unwrap()
        } else {
            encode_request(
                Message {
                    serial: 1,
                    body: Request::Hello,
                },
                &mut bytes,
            )
            .unwrap()
        };
        bytes.truncate(len);
        let result = match case {
            0 => {
                bytes.truncate(3);
                None
            }
            1 => {
                bytes[0] ^= 0xff;
                None
            }
            2 => {
                bytes.push(0);
                None
            }
            3 => None,
            4 => {
                handles = core::array::from_fn(|_| None);
                None
            } // Duplicate HELLO.
            5 => Some(Err(Error::IO)),
            7 => Some(Err(Error::NO_MEMORY)),
            _ => Some(Ok(MAX_MESSAGE_BYTES + 1)),
        };
        w.borrow_mut().rx.push_back(Packet {
            bytes,
            handles,
            result,
        });
        assert_eq!(round(&mut s, &time).closed, 1);
        assert!(w.borrow().closed);
        assert_eq!(s.client_count(), 0);
        assert_eq!(s.scene().windows().count(), 0);
        assert!(
            log.borrow()
                .windows(2)
                .any(|p| p == [(1, "unmap"), (1, "close")])
        );
        assert_eq!(
            log.borrow().iter().filter(|e| **e == (2, "close")).count(),
            1
        );
    }
}

#[test]
fn request_before_hello_and_missing_attachment_handle_are_fatal() {
    let mut s = server();
    let time = Cell::new(0);
    let (c, w) = channel();
    s.admit("Editor", 32, c).unwrap();
    request(
        &w,
        Request::CreateWindow {
            width: 16,
            height: 16,
            title: "early",
        },
    );
    assert_eq!(round(&mut s, &time).closed, 1);
    assert!(w.borrow().closed);
    for hello in [false, true] {
        let mut s = server();
        let time = Cell::new(0);
        let (c, w) = channel();
        s.admit("Editor", 32, c).unwrap();
        if hello {
            request(&w, Request::Hello);
            round(&mut s, &time);
            round(&mut s, &time);
        }
        request(
            &w,
            Request::AttachBuffer {
                window: 0,
                slot: BufferSlot::First,
            },
        );
        assert_eq!(round(&mut s, &time).closed, 1);
        assert!(w.borrow().closed);
    }
}

#[test]
fn failure_of_clock_after_receive_closes_transferred_handles() {
    let log = Log::default();
    let mut s = server();
    let time = Cell::new(0);
    let (id, w) = connect(&mut s, &time);
    let t = create(&mut s, &w, &time, id);
    attach(&w, t, BufferSlot::First, memory(1, &log));
    let mut clock = [Ok(100), Err(Error::IO)].into_iter();
    assert_eq!(
        s.poll_round(|| clock.next().unwrap()),
        Err(ServiceError::Clock(Error::IO))
    );
    assert!(w.borrow().closed);
    assert_eq!(*log.borrow(), [(1, "close")]);
}

#[test]
fn background_title_change_does_not_quarantine_the_focused_clients_input() {
    let mut s = server();
    let time = Cell::new(0);
    let (a, aw) = connect(&mut s, &time);
    let (b, bw) = connect(&mut s, &time);
    create(&mut s, &aw, &time, a);
    let bt = create(&mut s, &bw, &time, b);
    request(
        &bw,
        Request::SetTitle {
            window: bt.window,
            title: "background",
        },
    );
    let mut clock = [100, 101].into_iter();
    s.poll_round(|| Ok(clock.next().unwrap())).unwrap();
    s.key(0, KeyState::Pressed, 50, || Ok(102)).unwrap();
    time.set(102);
    round(&mut s, &time);
    assert!(
        aw.borrow()
            .tx
            .iter()
            .any(|m| matches!(m.body, Event::Key { time_ns: 50, .. }))
    );
    assert!(
        !bw.borrow()
            .tx
            .iter()
            .any(|m| matches!(m.body, Event::Key { .. }))
    );
}

#[test]
fn duplicate_attachment_handles_are_all_closed_before_mapping() {
    let log = Log::default();
    let mut s = server();
    let time = Cell::new(0);
    let (id, w) = connect(&mut s, &time);
    let t = create(&mut s, &w, &time, id);
    let mut handles = core::array::from_fn(|_| None);
    handles[0] = Some(memory(1, &log));
    handles[7] = Some(memory(2, &log));
    packet(
        &w,
        Request::AttachBuffer {
            window: t.window,
            slot: BufferSlot::First,
        },
        55,
        handles,
    );
    assert_eq!(round(&mut s, &time).closed, 1);
    assert_eq!(*log.borrow(), [(1, "close"), (2, "close")]);
}

#[test]
fn attachment_validates_kernel_metadata_without_mapping_rejected_handles() {
    let log = Log::default();
    let mut s = server();
    let time = Cell::new(0);
    let (id, w) = connect(&mut s, &time);
    let t = create(&mut s, &w, &time, id);
    for case in 0..6 {
        let mut m = memory(case, &log);
        match case {
            0 => m.info.as_mut().unwrap().kind = CHANNEL_KIND,
            1 => {
                m.info.as_mut().unwrap().rights =
                    Rights::READ.union(Rights::MAP).union(Rights::WRITE)
            }
            2 => m.info = Err(Error::BAD_HANDLE),
            3 => m.size = Ok(8192),
            4 => m.size = Err(Error::BAD_HANDLE),
            _ => m.info.as_mut().unwrap().rights = Rights::MAP,
        }
        attach(&w, t, BufferSlot::First, m);
        round(&mut s, &time);
        round(&mut s, &time);
    }
    assert_eq!(s.client_count(), 1);
    assert!(log.borrow().iter().all(|(_, action)| *action == "close"));
    assert_eq!(log.borrow().len(), 6);
    assert_eq!(
        w.borrow()
            .tx
            .iter()
            .filter(|e| e.body
                == Event::Error {
                    code: Rejection::InvalidBuffer
                })
            .count(),
        6
    );
}

#[test]
fn replacement_releases_old_mapping_before_attempting_new_one_and_commit_locks_it() {
    let log = Log::default();
    let mut s = server();
    let time = Cell::new(0);
    let (id, w) = connect(&mut s, &time);
    let t = create(&mut s, &w, &time, id);
    attach(&w, t, BufferSlot::First, memory(1, &log));
    round(&mut s, &time);
    let mut failing = memory(2, &log);
    failing.fail_map = true;
    attach(&w, t, BufferSlot::First, failing);
    round(&mut s, &time);
    round(&mut s, &time);
    assert_eq!(
        *log.borrow(),
        [
            (1, "map"),
            (1, "unmap"),
            (1, "close"),
            (2, "map"),
            (2, "close")
        ]
    );
    commit(&w, t, BufferSlot::First);
    round(&mut s, &time);
    round(&mut s, &time);
    assert!(!s.has_pending_frames());
    attach(&w, t, BufferSlot::First, memory(3, &log));
    commit(&w, t, BufferSlot::First);
    round(&mut s, &time);
    attach(&w, t, BufferSlot::First, memory(4, &log));
    round(&mut s, &time);
    round(&mut s, &time);
    assert_eq!(s.pending_frame(t).unwrap().mapping.0.id, 3);
    assert_eq!(s.displayed(t).map(|m| m.0.id), None);
    assert!(!log.borrow().contains(&(3, "unmap")));
    assert!(!log.borrow().contains(&(4, "map")));
    assert!(log.borrow().contains(&(4, "close")));
    assert!(
        !w.borrow()
            .tx
            .iter()
            .any(|e| matches!(e.body, Event::FrameDone { .. } | Event::Release { .. }))
    );
    drop(s);
    assert!(log.borrow().ends_with(&[(3, "unmap"), (3, "close")]));
}

#[test]
fn per_client_buffer_limit_and_window_generations_do_not_alias_other_clients() {
    let log = Log::default();
    let mut s = server();
    let time = Cell::new(0);
    let (a, aw) = connect(&mut s, &time);
    let (b, bw) = connect(&mut s, &time);
    let a0 = create(&mut s, &aw, &time, a);
    let a1 = create(&mut s, &aw, &time, a);
    let a2 = create(&mut s, &aw, &time, a);
    let b0 = create(&mut s, &bw, &time, b);
    for (n, t, slot) in [
        (0, a0, BufferSlot::First),
        (1, a0, BufferSlot::Second),
        (2, a1, BufferSlot::First),
        (3, a1, BufferSlot::Second),
        (4, a2, BufferSlot::First),
    ] {
        attach(&aw, t, slot, memory(n, &log));
        round(&mut s, &time);
        round(&mut s, &time);
    }
    assert!(!log.borrow().contains(&(4, "map")));
    assert!(aw.borrow().tx.iter().any(|e| e.body
        == Event::Error {
            code: Rejection::LimitReached
        }));
    attach(&bw, b0, BufferSlot::First, memory(5, &log));
    round(&mut s, &time);
    request(&aw, Request::DestroyWindow { window: a0.window });
    round(&mut s, &time);
    let replacement = create(&mut s, &aw, &time, a);
    assert_ne!(replacement.window, a0.window);
    assert_eq!(replacement.window as u16, a0.window as u16);
    attach(&aw, a0, BufferSlot::First, memory(6, &log));
    request(
        &aw,
        Request::SetTitle {
            window: a0.window,
            title: "stale",
        },
    );
    round(&mut s, &time);
    round(&mut s, &time);
    round(&mut s, &time);
    assert_eq!(s.title(a0), None);
    assert_eq!(s.title(replacement), Some("notes"));
    assert_eq!(s.title(b0), Some("notes"));
    assert!(!log.borrow().contains(&(6, "map")));
    assert!(!log.borrow().contains(&(5, "unmap")));
}

#[test]
fn round_budget_prevents_a_busy_client_starving_its_neighbor() {
    let mut s = server();
    let time = Cell::new(0);
    let (a, aw) = connect(&mut s, &time);
    let (b, bw) = connect(&mut s, &time);
    let at = create(&mut s, &aw, &time, a);
    let bt = create(&mut s, &bw, &time, b);
    for _ in 0..100 {
        request(
            &aw,
            Request::SetTitle {
                window: at.window,
                title: "busy",
            },
        );
    }
    request(
        &bw,
        Request::SetTitle {
            window: bt.window,
            title: "neighbor",
        },
    );
    let report = round(&mut s, &time);
    assert_eq!(report.received, ROUND_BUDGET + 1);
    assert!(report.budget_exhausted);
    assert_eq!(aw.borrow().rx.len(), 84);
    assert_eq!(s.title(bt), Some("neighbor"));
}

#[test]
fn send_budget_leaves_work_pending_and_signals_a_round_before_sleep() {
    let mut s = server();
    let time = Cell::new(0);
    let (a, aw) = connect(&mut s, &time);
    let (b, bw) = connect(&mut s, &time);
    create(&mut s, &aw, &time, a);
    let bt = create(&mut s, &bw, &time, b);
    let before = aw.borrow().tx.len();
    for t in 100..132 {
        s.key(
            0,
            if t % 2 == 0 {
                KeyState::Pressed
            } else {
                KeyState::Released
            },
            t,
            || Ok(t),
        )
        .unwrap();
    }
    request(
        &bw,
        Request::SetTitle {
            window: bt.window,
            title: "neighbor",
        },
    );
    time.set(132);
    let report = round(&mut s, &time);
    assert_eq!(report.sent, ROUND_BUDGET);
    assert!(report.budget_exhausted);
    assert_eq!(aw.borrow().tx.len(), before + ROUND_BUDGET);
    assert_eq!(s.title(bt), Some("neighbor"));
    assert_eq!(round(&mut s, &time).sent, ROUND_BUDGET);
    let report = round(&mut s, &time);
    assert_eq!(report.sent, 0);
    assert!(!report.budget_exhausted);
}

#[test]
fn no_memory_stalls_only_the_affected_channel_and_fatal_sends_close_it() {
    let mut s = server();
    let time = Cell::new(0);
    let (a, aw) = connect(&mut s, &time);
    let (_, bw) = connect(&mut s, &time);
    let t = create(&mut s, &aw, &time, a);
    request(
        &aw,
        Request::SetTitle {
            window: u32::MAX,
            title: "bad",
        },
    );
    round(&mut s, &time);
    aw.borrow_mut().sends = Some(Error::NO_MEMORY);
    request(
        &bw,
        Request::CreateWindow {
            width: 1,
            height: 1,
            title: "ok",
        },
    );
    let r = round(&mut s, &time);
    assert!(r.stalled);
    assert_eq!(r.received, 1);
    assert_eq!(s.client_count(), 2);
    aw.borrow_mut().sends = Some(Error::CLOSED);
    assert_eq!(round(&mut s, &time).closed, 1);
    assert!(aw.borrow().closed);
    assert!(s.scene().window(t).is_none());
    assert!(!bw.borrow().closed);
}

#[test]
fn clock_failure_or_regression_poison_and_release_all_resources() {
    for backwards in [false, true] {
        let log = Log::default();
        let mut s = server();
        let time = Cell::new(0);
        let (id, w) = connect(&mut s, &time);
        let t = create(&mut s, &w, &time, id);
        attach(&w, t, BufferSlot::First, memory(1, &log));
        round(&mut s, &time);
        let error = if backwards {
            ServiceError::ClockWentBackwards
        } else {
            ServiceError::Clock(Error::IO)
        };
        assert_eq!(
            s.poll_round(|| if backwards { Ok(0) } else { Err(Error::IO) }),
            Err(error)
        );
        assert!(s.poisoned());
        assert_eq!(s.client_count(), 0);
        assert!(w.borrow().closed);
        assert!(log.borrow().ends_with(&[(1, "unmap"), (1, "close")]));
        assert_eq!(
            s.admit("Editor", 32, channel().0),
            Err(AdmissionError::Service(ServiceError::Poisoned))
        );
        assert_eq!(s.poll_round(|| Ok(100)), Err(ServiceError::Poisoned));
    }
}

#[test]
fn presentation_fence_quarantines_keys_pressed_during_scheduler_delay() {
    let mut s = server();
    let time = Cell::new(0);
    let (id, w) = connect(&mut s, &time);
    request(
        &w,
        Request::CreateWindow {
            width: 16,
            height: 16,
            title: "notes",
        },
    );
    let mut clock = [10, 11, 100].into_iter();
    s.poll_round(|| Ok(clock.next().unwrap())).unwrap();
    let t = s.scene().focused().unwrap();
    assert_eq!(t.client, id);
    s.key(0, KeyState::Pressed, 50, || Ok(101)).unwrap();
    let mut clock = [102, 200].into_iter();
    s.present_with(|_| Ok::<_, Error>(()), || Ok(clock.next().unwrap()))
        .unwrap();
    s.key(0, KeyState::Repeated, 201, || Ok(201)).unwrap();
    s.key(0, KeyState::Released, 202, || Ok(202)).unwrap();
    s.key(0, KeyState::Pressed, 203, || Ok(203)).unwrap();
    time.set(203);
    round(&mut s, &time);
    let keys: Vec<_> = w
        .borrow()
        .tx
        .iter()
        .filter_map(|m| match m.body {
            Event::Key { time_ns, .. } => Some(time_ns),
            _ => None,
        })
        .collect();
    assert_eq!(keys, [203]);
}

#[test]
fn outgoing_overflow_disconnects_only_recipient_and_never_redirects_keys() {
    let mut s = server();
    let time = Cell::new(0);
    let (a, aw) = connect(&mut s, &time);
    let (b, bw) = connect(&mut s, &time);
    create(&mut s, &aw, &time, a);
    create(&mut s, &bw, &time, b);
    let mut interrupted = false;
    for t in 100..140 {
        interrupted |= s
            .key(
                0,
                if t % 2 == 0 {
                    KeyState::Pressed
                } else {
                    KeyState::Released
                },
                t,
                || Ok(t),
            )
            .unwrap()
            .interrupted;
    }
    assert!(interrupted);
    assert!(aw.borrow().closed);
    assert!(!bw.borrow().closed);
    assert_eq!(s.scene().focused(), None);
    assert_eq!(s.client_count(), 1);
    time.set(140);
    round(&mut s, &time);
    assert!(
        !bw.borrow()
            .tx
            .iter()
            .any(|m| matches!(m.body, Event::Key { .. }))
    );
}

#[test]
fn failed_leave_delivery_still_delivers_the_live_new_focus_marker() {
    let mut s = server();
    let time = Cell::new(0);
    let (a, aw) = connect(&mut s, &time);
    let (b, bw) = connect(&mut s, &time);
    let at = create(&mut s, &aw, &time, a);
    let bt = create(&mut s, &bw, &time, b);
    // A captures; fill its queue without overflowing yet.
    let ap = s
        .scene()
        .window(at)
        .unwrap()
        .metadata
        .geometry
        .content()
        .origin;
    let bp = s
        .scene()
        .window(bt)
        .unwrap()
        .metadata
        .geometry
        .content()
        .origin;
    s.pointer(
        PointerSample {
            position: ap,
            buttons: 1,
            time_ns: 1_000_000_000,
        },
        || Ok(1_000_000_000),
    )
    .unwrap();
    s.pointer(
        PointerSample {
            position: ap,
            buttons: 0,
            time_ns: 1_000_000_001,
        },
        || Ok(1_000_000_001),
    )
    .unwrap();
    for n in 0..30 {
        let t = 1_000_000_002 + n;
        s.key(
            0,
            if n % 2 == 0 {
                KeyState::Pressed
            } else {
                KeyState::Released
            },
            t,
            || Ok(t),
        )
        .unwrap();
    }
    let out = s
        .pointer(
            PointerSample {
                position: bp,
                buttons: 1,
                time_ns: 2_000_000_000,
            },
            || Ok(2_000_000_000),
        )
        .unwrap();
    assert!(out.interrupted);
    assert!(aw.borrow().closed);
    assert_eq!(s.scene().focused(), Some(bt));
    time.set(2_000_000_000);
    round(&mut s, &time);
    assert!(bw.borrow().tx.iter().any(|m| m.body
        == Event::Focus {
            window: bt.window,
            focused: true
        }));
    assert!(
        !bw.borrow()
            .tx
            .iter()
            .any(|m| matches!(m.body, Event::Pointer { .. } | Event::Key { .. }))
    );
}
