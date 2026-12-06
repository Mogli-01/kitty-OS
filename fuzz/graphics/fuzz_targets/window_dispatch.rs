#![no_main]
use kitty_compositor::{ClientChannel, MemoryHandle, PresentError, WindowServer};
use kitty_gfx::{
    Point,
    window_input::pointer::PointerSample,
    window_protocol::{
        BufferSlot, DamageRects, Event, KeyState, MAX_MESSAGE_BYTES, Message, Request,
        decode_event, encode_request,
    },
    window_scene::UiChoice,
};
use kitty_syscall::{CHANNEL_KIND, Error, HandleInfo, MEMORY_KIND, Rights};
use libfuzzer_sys::fuzz_target;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
};

// Every acquired handle has one state: owned, mapped, unmapped, closed.
// Resource destructors assert the order independently of the server tables.
type Ledger = Rc<RefCell<Vec<u8>>>;
struct Memory {
    id: usize,
    ledger: Ledger,
    mode: u8,
}
impl Memory {
    fn new(ledger: &Ledger, mode: u8) -> Self {
        let id = ledger.borrow().len();
        ledger.borrow_mut().push(0);
        Self {
            id,
            ledger: ledger.clone(),
            mode,
        }
    }
}
impl Drop for Memory {
    fn drop(&mut self) {
        let mut ledger = self.ledger.borrow_mut();
        assert!(matches!(ledger[self.id], 0 | 2));
        ledger[self.id] = 3;
    }
}
struct Mapping(Memory);
impl Drop for Mapping {
    fn drop(&mut self) {
        let mut l = self.0.ledger.borrow_mut();
        assert_eq!(l[self.0.id], 1);
        l[self.0.id] = 2;
    }
}
impl MemoryHandle for Memory {
    type Mapping = Mapping;
    fn info(&self) -> Result<HandleInfo, Error> {
        match self.mode % 8 {
            1 => Err(Error::BAD_HANDLE),
            2 => Ok(HandleInfo {
                kind: CHANNEL_KIND,
                rights: Rights::READ.union(Rights::MAP),
            }),
            3 => Ok(HandleInfo {
                kind: MEMORY_KIND,
                rights: Rights::READ.union(Rights::MAP).union(Rights::WRITE),
            }),
            _ => Ok(HandleInfo {
                kind: MEMORY_KIND,
                rights: Rights::READ.union(Rights::MAP),
            }),
        }
    }
    fn byte_len(&self) -> Result<u64, Error> {
        match self.mode % 8 {
            4 => Err(Error::IO),
            5 => Ok(8192),
            _ => Ok(4096),
        }
    }
    fn map_read_only(self) -> Result<Mapping, Error> {
        if self.mode % 8 == 6 {
            return Err(Error::NO_MEMORY);
        }
        assert_eq!(self.ledger.borrow()[self.id], 0);
        self.ledger.borrow_mut()[self.id] = 1;
        Ok(Mapping(self))
    }
}
struct Packet {
    bytes: Vec<u8>,
    handles: [Option<Memory>; 8],
    error: Option<Error>,
}
#[derive(Default)]
struct Wire {
    rx: VecDeque<Packet>,
    send_error: Option<Error>,
    windows: Vec<u32>,
    confirmed: Vec<u32>,
    closed: bool,
    sent: usize,
}
struct Channel(Rc<RefCell<Wire>>);
impl Drop for Channel {
    fn drop(&mut self) {
        let mut w = self.0.borrow_mut();
        assert!(!w.closed);
        w.closed = true;
        w.rx.clear();
    }
}
impl ClientChannel for Channel {
    type Handle = Memory;
    fn info(&self) -> Result<HandleInfo, Error> {
        Ok(HandleInfo {
            kind: CHANNEL_KIND,
            rights: Rights::READ.union(Rights::WRITE),
        })
    }
    fn try_receive(
        &mut self,
        out: &mut [u8; MAX_MESSAGE_BYTES],
        handles: &mut [Option<Memory>; 8],
    ) -> Result<usize, Error> {
        let Some(p) = self.0.borrow_mut().rx.pop_front() else {
            return Err(Error::AGAIN);
        };
        out[..p.bytes.len()].copy_from_slice(&p.bytes);
        *handles = p.handles;
        p.error.map_or(Ok(p.bytes.len()), Err)
    }
    fn try_send(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let mut w = self.0.borrow_mut();
        if let Some(e) = w.send_error {
            return Err(e);
        }
        let m = decode_event(bytes, 0).unwrap();
        match m.body {
            Event::Window { window, .. } => {
                if !w.windows.contains(&window) {
                    w.windows.push(window);
                }
            }
            Event::Key { window, .. }
            | Event::Pointer { window, .. }
            | Event::PointerLeave { window }
            | Event::Focus { window, .. } => assert!(w.windows.contains(&window)),
            Event::FrameDone { window, .. } | Event::Release { window, .. } => {
                assert!(w.windows.contains(&window));
                assert!(w.confirmed.contains(&window));
            }
            _ => {}
        }
        w.sent += 1;
        Ok(())
    }
}
fn request(body: Request<'_>, serial: u32) -> Vec<u8> {
    let mut out = [0; MAX_MESSAGE_BYTES];
    let len = encode_request(Message { serial, body }, &mut out).unwrap();
    out[..len].to_vec()
}
fn poll(server: &mut WindowServer<Channel>, now: &Cell<u64>) {
    let _ = server.poll_round(|| {
        now.set(now.get() + 1);
        Ok(now.get())
    });
}
fuzz_target!(|data: &[u8]| {
    let ledger = Ledger::default();
    let now = Cell::new(0);
    let mut server = WindowServer::new(600, 400, 20, 16).unwrap();
    let mut wires = core::array::from_fn::<_, 4, _>(|_| Rc::new(RefCell::new(Wire::default())));
    let mut ids = wires
        .each_ref()
        .map(|w| Some(server.admit("Editor", 32, Channel(w.clone())).unwrap()));
    // Reach dispatch and MEMORY ownership before the fuzzer learns a handshake.
    for w in &wires {
        w.borrow_mut().rx.push_back(Packet {
            bytes: request(Request::Hello, 1),
            handles: core::array::from_fn(|_| None),
            error: None,
        });
    }
    poll(&mut server, &now);
    poll(&mut server, &now);
    for w in &wires {
        w.borrow_mut().rx.push_back(Packet {
            bytes: request(
                Request::CreateWindow {
                    width: 16,
                    height: 16,
                    title: "notes",
                },
                2,
            ),
            handles: core::array::from_fn(|_| None),
            error: None,
        });
    }
    poll(&mut server, &now);
    poll(&mut server, &now);
    server
        .present_with(
            |_| Ok::<_, Error>(()),
            || {
                now.set(now.get() + 1);
                Ok(now.get())
            },
        )
        .unwrap();
    for w in &wires {
        let window = w.borrow().windows[0];
        let mut handles = core::array::from_fn(|_| None);
        handles[0] = Some(Memory::new(&ledger, 0));
        w.borrow_mut().rx.push_back(Packet {
            bytes: request(
                Request::AttachBuffer {
                    window,
                    slot: BufferSlot::First,
                },
                3,
            ),
            handles,
            error: None,
        });
        w.borrow_mut().rx.push_back(Packet {
            bytes: request(
                Request::Commit {
                    window,
                    slot: BufferSlot::First,
                    damage: DamageRects::from_slice(&[]),
                },
                4,
            ),
            handles: core::array::from_fn(|_| None),
            error: None,
        });
    }
    poll(&mut server, &now);
    for c in data.as_chunks::<16>().0.iter().take(512) {
        now.set(now.get() + u64::from(c[15]) * 10_000_000 + 1);
        let i = usize::from(c[1] % 4);
        let w = &wires[i];
        let window = w
            .borrow()
            .windows
            .get(usize::from(c[2] % 4))
            .copied()
            .unwrap_or(u32::from(c[2]));
        let slot = if c[3] & 1 == 0 {
            BufferSlot::First
        } else {
            BufferSlot::Second
        };
        let mut handles = core::array::from_fn(|_| None);
        let mut error = None;
        let body = match c[0] % 17 {
            0 => Some(request(Request::Hello, 3)),
            1 => Some(request(
                Request::CreateWindow {
                    width: u32::from(c[4]),
                    height: u32::from(c[5]),
                    title: "notes",
                },
                3,
            )),
            2 => {
                handles[usize::from(c[6] % 8)] = Some(Memory::new(&ledger, c[7]));
                if c[8] & 1 != 0 {
                    handles[usize::from(c[6].wrapping_add(1) % 8)] =
                        Some(Memory::new(&ledger, c[7]));
                }
                Some(request(Request::AttachBuffer { window, slot }, 3))
            }
            3 => Some(request(
                Request::Commit {
                    window,
                    slot,
                    damage: DamageRects::from_slice(&[]),
                },
                3,
            )),
            4 => Some(request(
                Request::SetTitle {
                    window,
                    title: "new",
                },
                3,
            )),
            5 => Some(request(Request::DestroyWindow { window }, 3)),
            6 => {
                let mut v = c.to_vec();
                v.truncate(usize::from(c[2] % 16));
                Some(v)
            }
            7 => {
                w.borrow_mut().send_error = match c[4] % 4 {
                    0 => Some(Error::AGAIN),
                    1 => Some(Error::NO_MEMORY),
                    2 => Some(Error::CLOSED),
                    _ => None,
                };
                None
            }
            8 => {
                error = Some(if c[4] & 1 == 0 {
                    Error::IO
                } else {
                    Error::NO_MEMORY
                });
                handles[0] = Some(Memory::new(&ledger, 0));
                Some(vec![])
            }
            9 => {
                let _ = server.key(
                    u16::from(c[4] % 90),
                    if c[5] & 1 == 0 {
                        KeyState::Pressed
                    } else {
                        KeyState::Released
                    },
                    now.get().saturating_sub(u64::from(c[6])),
                    || Ok(now.get()),
                );
                None
            }
            10 => {
                let _ = server.pointer(
                    PointerSample {
                        position: Point {
                            x: i32::from(c[4]) * 2,
                            y: i32::from(c[5]),
                        },
                        buttons: u32::from(c[6]),
                        time_ns: now.get(),
                    },
                    || Ok(now.get()),
                );
                None
            }
            11 => {
                let _ = server.lost(|| Ok(now.get()));
                None
            }
            12 => {
                let _ = server.close_trusted_ui(UiChoice::Restore, || Ok(now.get()));
                None
            }
            13 => {
                if let Some(id) = ids[i].take() {
                    let _ = server.disconnect(id, || Ok(now.get()));
                }
                None
            }
            14 => {
                if w.borrow().closed {
                    wires[i] = Rc::new(RefCell::new(Wire::default()));
                    ids[i] = server.admit("Editor", 32, Channel(wires[i].clone())).ok();
                }
                None
            }
            16 => {
                let before: Vec<_> = server
                    .scene()
                    .windows()
                    .map(|w| {
                        let t = w.metadata.target;
                        (
                            t,
                            server.pending_frame(t).map(|f| f.mapping.0.id),
                            server.displayed(t).map(|m| m.0.id),
                        )
                    })
                    .collect();
                let mut selected = Vec::new();
                let result = server.present_with(
                    |frame| {
                        for (n, window) in frame.scene().windows().enumerate() {
                            let target = window.metadata.target;
                            if c[4] & (1 << (n % 8)) != 0 && frame.buffer(target).is_some() {
                                selected.push(target);
                            }
                        }
                        if c[5] & 1 == 0 {
                            Ok(())
                        } else {
                            Err(Error::IO)
                        }
                    },
                    || {
                        now.set(now.get() + 1);
                        Ok(now.get())
                    },
                );
                if let Ok(report) = result {
                    assert_eq!(
                        report.adopted,
                        before
                            .iter()
                            .filter(|(t, pending, _)| pending.is_some() && selected.contains(t))
                            .count()
                    );
                    for (target, pending, displayed) in before {
                        if selected.contains(&target) {
                            assert_eq!(
                                server.displayed(target).map(|m| m.0.id),
                                pending.or(displayed)
                            );
                        } else {
                            assert_eq!(
                                server.pending_frame(target).map(|f| f.mapping.0.id),
                                pending
                            );
                            assert_eq!(server.displayed(target).map(|m| m.0.id), displayed);
                        }
                    }
                    // Sends happen in the following poll, after the mock
                    // presenter has confirmed success independently.
                    for target in selected {
                        if let Some(i) = ids.iter().position(|id| *id == Some(target.client)) {
                            let mut w = wires[i].borrow_mut();
                            if !w.confirmed.contains(&target.window) {
                                w.confirmed.push(target.window);
                            }
                        }
                    }
                } else if matches!(result, Err(PresentError::Backend(_))) {
                    for (target, pending, displayed) in before {
                        assert_eq!(
                            server.pending_frame(target).map(|f| f.mapping.0.id),
                            pending
                        );
                        assert_eq!(server.displayed(target).map(|m| m.0.id), displayed);
                    }
                }
                None
            }
            _ => {
                if c[7] == 255 {
                    let _ = server.poll_round(|| Err(Error::IO));
                }
                None
            }
        };
        if let Some(bytes) = body {
            let w = &wires[i];
            if !w.borrow().closed {
                w.borrow_mut().rx.push_back(Packet {
                    bytes,
                    handles,
                    error,
                });
            }
        }
        poll(&mut server, &now);
        let live = wires.iter().filter(|w| !w.borrow().closed).count();
        assert_eq!(server.client_count(), live);
        assert!(server.scene().windows().count() <= 4 * live);
        assert!(ledger.borrow().iter().filter(|&&s| s == 1).count() <= 4 * live);
    }
    drop(server);
    assert!(
        wires
            .iter()
            .all(|w| w.borrow().closed && w.borrow().rx.is_empty())
    );
    assert!(ledger.borrow().iter().all(|&s| s == 3));
});
