use super::*;

fn snapshot(header_type: u8) -> [u8; 256] {
    let mut bytes = [0; 256];
    bytes[..4].copy_from_slice(&[0x34, 0x12, 0xcd, 0xab]);
    bytes[0x0e] = header_type;
    bytes
}

fn enable_list(bytes: &mut [u8; 256], offset: u8) {
    bytes[6] = 0x10;
    bytes[0x34] = offset;
}

#[test]
fn decodes_the_multifunction_endpoint_prefix() {
    let mut image = snapshot(0x80);
    image[4..12].copy_from_slice(&[0x07, 0x01, 0x10, 0x08, 0x42, 0x11, 0x22, 0x33]);
    image[16..20].copy_from_slice(&[0x81, 0x45, 0x23, 0x01]);
    image[36..40].copy_from_slice(&[0x00, 0xef, 0xcd, 0xab]);
    image[44..48].copy_from_slice(&[0x33, 0x22, 0x55, 0x44]);
    image[60..62].copy_from_slice(&[0xfd, 1]);
    let config = ConfigSpace::parse(&image[..64]).unwrap();
    assert_eq!(
        *config.header(),
        Header {
            vendor_id: 0x1234,
            device_id: 0xabcd,
            command: 0x0107,
            status: 0x0810,
            revision: 0x42,
            programming_interface: 0x11,
            subclass: 0x22,
            class: 0x33,
            multifunction: true,
            interrupt_line: 0xfd,
            interrupt_pin: 1,
            layout: Layout::Endpoint(Endpoint {
                bars: [0x0123_4581, 0, 0, 0, 0, 0xabcd_ef00],
                subsystem_vendor_id: 0x2233,
                subsystem_id: 0x4455,
            }),
        }
    );
}

#[test]
fn decodes_bridge_bus_numbers_separately_from_bars() {
    let mut image = snapshot(1);
    image[16..27].copy_from_slice(&[0x80, 0x76, 0x54, 0x32, 0x01, 0xef, 0xcd, 0xab, 2, 3, 8]);
    enable_list(&mut image, 0x44);
    image[0x44] = 0x13;

    let config = ConfigSpace::parse(&image).unwrap();
    assert!(!config.header().multifunction);
    assert_eq!(
        config.header().layout,
        Layout::Bridge(Bridge {
            bars: [0x3254_7680, 0xabcd_ef01],
            primary_bus: 2,
            secondary_bus: 3,
            subordinate_bus: 8,
        })
    );
    assert_eq!(
        config.capabilities().next(),
        Some(Ok(Capability {
            offset: 0x44,
            id: 0x13
        }))
    );
}

#[test]
fn rejects_truncated_absent_and_unsupported_headers() {
    let image = snapshot(0);
    for length in 0..64 {
        assert!(matches!(
            ConfigSpace::parse(&image[..length]),
            Err(HeaderError::Truncated)
        ));
    }
    assert!(matches!(
        ConfigSpace::parse(&[0xff; 64]),
        Err(HeaderError::Absent)
    ));
    for kind in [2, 0x55, 0x7f] {
        assert!(
            matches!(ConfigSpace::parse(&snapshot(kind | 0x80)), Err(HeaderError::UnsupportedType(code)) if code == kind)
        );
    }
}

#[test]
fn ignores_unadvertised_capabilities_and_allows_backward_links() {
    let mut image = snapshot(0);
    image[0x34] = 0xff;
    assert_eq!(
        ConfigSpace::parse(&image).unwrap().capabilities().next(),
        None
    );

    enable_list(&mut image, 0x80);
    image[0x80..0x82].copy_from_slice(&[0xc3, 0x40]);
    image[0x40..0x42].copy_from_slice(&[0x05, 0x00]);
    let config = ConfigSpace::parse(&image).unwrap();
    assert!(config.capabilities().eq([
        Ok(Capability {
            offset: 0x80,
            id: 0xc3
        }),
        Ok(Capability {
            offset: 0x40,
            id: 0x05
        }),
    ]));
}

#[test]
fn checks_every_possible_initial_pointer_value() {
    let mut image = snapshot(0);
    for offset in 0..=u8::MAX {
        enable_list(&mut image, offset);
        let config = ConfigSpace::parse(&image).unwrap();
        let mut caps = config.capabilities();
        let expected = match offset {
            0 => None,
            position if position >= 64 && position & 3 == 0 => {
                Some(Ok(Capability { offset, id: 0 }))
            }
            position => Some(Err(CapabilityError::InvalidPointer(position))),
        };
        assert_eq!(caps.next(), expected);
        assert_eq!(caps.next(), None);
    }
}

#[test]
fn stops_on_repeated_or_invalid_links() {
    let mut image = snapshot(0);
    enable_list(&mut image, 0x40);
    image[0x41] = 0x44;
    for next in [0x40, 0x44, 0x3c] {
        image[0x45] = next;
        let config = ConfigSpace::parse(&image).unwrap();
        let mut caps = config.capabilities();
        assert_eq!(
            caps.next(),
            Some(Ok(Capability {
                offset: 0x40,
                id: 0
            }))
        );
        assert_eq!(
            caps.next(),
            Some(Ok(Capability {
                offset: 0x44,
                id: 0
            }))
        );
        let error = if next == 0x3c {
            CapabilityError::InvalidPointer(next)
        } else {
            CapabilityError::Cycle(next)
        };
        assert_eq!(caps.next(), Some(Err(error)));
        assert_eq!(caps.next(), None);
    }
}

#[test]
fn truncated_capabilities_need_both_id_and_link_bytes() {
    let mut image = snapshot(0);
    enable_list(&mut image, 0x40);
    image[0x40] = 9;
    for length in [64, 65] {
        let config = ConfigSpace::parse(&image[..length]).unwrap();
        let mut caps = config.capabilities();
        assert_eq!(caps.next(), Some(Err(CapabilityError::Truncated(0x40))));
        assert_eq!(caps.next(), None);
    }
    let config = ConfigSpace::parse(&image[..66]).unwrap();
    assert!(config.capabilities().eq([Ok(Capability {
        offset: 0x40,
        id: 9
    })]));
}

#[test]
fn walks_all_48_aligned_positions_in_conventional_space() {
    let mut image = snapshot(0);
    enable_list(&mut image, 0x40);
    for offset in (0x40_u8..=0xfc).step_by(4) {
        image[usize::from(offset)] = 9;
        image[usize::from(offset) + 1] = offset.checked_add(4).unwrap_or(0);
    }
    let config = ConfigSpace::parse(&image).unwrap();
    let expected = (0x40_u8..=0xfc)
        .step_by(4)
        .map(|offset| Ok(Capability { offset, id: 9 }));
    assert!(config.capabilities().eq(expected));
}

#[test]
fn decodes_io_and_memory_bars_without_reusing_the_upper_word() {
    let mut bytes = snapshot(0);
    for (slot, raw) in [0, 0xc001, 0xabcd0008, 0x1234500c, 0xfeed, 0]
        .into_iter()
        .enumerate()
    {
        let offset = 0x10 + slot * 4;
        bytes[offset..offset + 4].copy_from_slice(&u32::to_le_bytes(raw));
    }
    let cfg = ConfigSpace::parse(&bytes).unwrap();
    let mut bars = cfg.bars();
    assert_eq!(
        bars.next(),
        Some(Ok(Bar {
            slot: 1,
            resource: BarResource::Io { base: 0xc000 }
        }))
    );
    assert_eq!(
        bars.next(),
        Some(Ok(Bar {
            slot: 2,
            resource: BarResource::Memory32 {
                base: 0xabcd0000,
                prefetchable: true
            }
        }))
    );
    assert_eq!(
        bars.next(),
        Some(Ok(Bar {
            slot: 3,
            resource: BarResource::Memory64 {
                base: 0xfeed_12345000,
                prefetchable: true
            }
        }))
    );
    assert_eq!(bars.next(), None);
    assert_eq!(bars.next(), None);
}

#[test]
fn bridge_bus_words_cannot_complete_a_64_bit_bar() {
    let mut bytes = snapshot(1);
    bytes[0x14..0x18].copy_from_slice(&0x1004u32.to_le_bytes());
    bytes[0x18..0x1c].copy_from_slice(&[0x01, 0x02, 0x03, 0x04]);
    let cfg = ConfigSpace::parse(&bytes).unwrap();
    let mut bars = cfg.bars();
    assert_eq!(
        bars.next(),
        Some(Err(BarError::MissingUpperWord { slot: 1 }))
    );
    assert_eq!(bars.next(), None);
}

#[test]
fn reserved_encodings_report_their_slots_and_preserve_later_bars() {
    let mut bytes = snapshot(0);
    for (slot, raw) in [0x4003, 0x8002, 0x9006, 0xa001].into_iter().enumerate() {
        let offset = 0x10 + slot * 4;
        bytes[offset..offset + 4].copy_from_slice(&u32::to_le_bytes(raw));
    }
    let cfg = ConfigSpace::parse(&bytes).unwrap();
    let mut bars = cfg.bars();
    assert_eq!(bars.next(), Some(Err(BarError::ReservedIoBit { slot: 0 })));
    assert_eq!(
        bars.next(),
        Some(Err(BarError::UnsupportedMemoryType {
            slot: 1,
            memory_type: 1
        }))
    );
    assert_eq!(
        bars.next(),
        Some(Err(BarError::UnsupportedMemoryType {
            slot: 2,
            memory_type: 3
        }))
    );
    assert_eq!(
        bars.next(),
        Some(Ok(Bar {
            slot: 3,
            resource: BarResource::Io { base: 0xa000 }
        }))
    );
}

#[test]
fn enumeration_follows_bridges_once_and_respects_multifunction_and_retry_status() {
    let addr = |bus, device, function| Address {
        bus,
        device,
        function,
    };
    let mut visits = [None; 6];
    let mut count = 0;
    enumerate(
        |address, bytes| {
            *bytes = [0; 64];
            bytes[0] = 0x34;
            match (address.bus, address.device, address.function) {
                (0, 0, 0) => bytes[0x0e] = 0x82, // Unsupported type, but multifunction.
                (0, 0, 1) | (3, 2, 0) => {}
                (0, 1, 0) | (0, 2, 0) => bridge_header(bytes, 0, 3, 3),
                (0, 3, 0) => bridge_header(bytes, 0, 4, 2), // Invalid bus range.
                (0, 4, 0) => {
                    bytes[0] = 1; // Configuration Request Retry Status.
                    bytes[0x0e] = 0x80;
                }
                (3, 0, 0) => bridge_header(bytes, 3, 0, 3), // Cycle back to root.
                (4, _, _) | (0, 4, 1..=7) | (3, 2, 1..=7) => {
                    panic!("enumeration probed an unreachable function")
                }
                _ => return Ok::<_, ()>(false),
            }
            Ok(true)
        },
        |address, _| {
            visits[count] = Some(address);
            count += 1;
        },
    )
    .unwrap();
    assert_eq!(
        visits,
        [
            Some(addr(0, 0, 1)),
            Some(addr(0, 1, 0)),
            Some(addr(0, 2, 0)),
            Some(addr(0, 3, 0)),
            Some(addr(3, 0, 0)),
            Some(addr(3, 2, 0)),
        ]
    );
}

fn bridge_header(bytes: &mut [u8; 64], primary: u8, secondary: u8, subordinate: u8) {
    bytes[0x0a..0x0c].copy_from_slice(&[4, 6]);
    bytes[0x0e] = 1;
    bytes[0x18..0x1b].copy_from_slice(&[primary, secondary, subordinate]);
}

#[test]
fn pci_enumeration_reports_an_unavailable_reader() {
    assert_eq!(
        enumerate(|_, _| Err("unavailable"), |_, _| panic!("visitor called")),
        Err("unavailable")
    );
}

fn virtio_block_snapshot() -> [u8; 256] {
    let mut bytes = snapshot(0);
    bytes[..4].copy_from_slice(&[0xf4, 0x1a, 0x42, 0x10]);
    enable_list(&mut bytes, 64);
    for (pos, next, len, kind, region_size) in [
        (64, 80, 16, 1, 56u32),
        (80, 100, 20, 2, 4),
        (100, 116, 16, 3, 1),
        (116, 0, 16, 4, 8),
    ] {
        bytes[pos..pos + 5].copy_from_slice(&[0x09, next, len, kind, 4]);
        bytes[pos + 8..pos + 12].copy_from_slice(&(u32::from(kind) * 0x1000).to_le_bytes());
        bytes[pos + 12..pos + 16].copy_from_slice(&region_size.to_le_bytes());
    }
    bytes[96..100].copy_from_slice(&4u32.to_le_bytes());
    bytes
}

#[test]
fn sizes_the_three_modern_split_queue_areas() {
    for (entries, lengths) in [
        (1, [16, 8, 14]),
        (128, [2_048, 262, 1_030]),
        (32_768, [524_288, 65_542, 262_150]),
    ] {
        let layout = VirtioSplitQueueLayout::new(entries).unwrap();
        let areas = [layout.descriptors, layout.available, layout.used];
        assert_eq!(areas.map(|area| area.length), lengths);
        assert_eq!(areas.map(|area| area.alignment), [16, 2, 4]);
    }
}

#[test]
fn accepts_exactly_the_split_queue_sizes_in_the_16_bit_field() {
    let sizes = (0..=u16::MAX).filter(|&size| VirtioSplitQueueLayout::new(size).is_some());
    assert!(sizes.eq([
        1, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048, 4096, 8192, 16_384, 32_768,
    ]));
}

#[test]
fn discovers_virtio_block_regions_and_the_notify_multiplier() {
    let bytes = virtio_block_snapshot();
    let layout = ConfigSpace::parse(&bytes)
        .unwrap()
        .virtio_block_layout()
        .unwrap()
        .unwrap();
    assert_eq!(
        layout.common,
        VirtioRegion {
            bar: 4,
            offset: 0x1000,
            length: 56
        }
    );
    assert_eq!(layout.notify.offset, 0x2000);
    assert_eq!(layout.notify_multiplier, 4);
    assert_eq!(layout.isr.offset, 0x3000);
    assert_eq!(layout.device.length, 8);
    assert_eq!(
        ConfigSpace::parse(&snapshot(0))
            .unwrap()
            .virtio_block_layout(),
        Ok(None)
    );
}

#[test]
fn requires_modern_register_capabilities_for_a_transitional_virtio_block_id() {
    let modern = virtio_block_snapshot();
    let modern_layout = ConfigSpace::parse(&modern).unwrap().virtio_block_layout();
    let mut transitional = modern;
    transitional[2..4].copy_from_slice(&0x1001u16.to_le_bytes());
    assert_eq!(
        ConfigSpace::parse(&transitional)
            .unwrap()
            .virtio_block_layout(),
        modern_layout
    );

    let mut legacy_only = snapshot(0);
    legacy_only[..4].copy_from_slice(&transitional[..4]);
    let config = ConfigSpace::parse(&legacy_only).unwrap();
    assert!(config.header().is_virtio_block());
    assert_eq!(
        config.virtio_block_layout(),
        Err(VirtioLayoutError::MissingKind(1))
    );
}

#[test]
fn rejects_incomplete_ambiguous_and_out_of_bounds_virtio_regions() {
    let decode = |bytes: &[u8]| ConfigSpace::parse(bytes).unwrap().virtio_block_layout();
    let valid = virtio_block_snapshot();
    let mut duplicate = valid;
    duplicate[103] = 1;
    duplicate[112] = 56;
    assert_eq!(decode(&duplicate), Err(VirtioLayoutError::DuplicateKind(1)));
    assert_eq!(
        decode(&valid[..131]),
        Err(VirtioLayoutError::InvalidCapability(116))
    );

    for (offset, byte, error) in [
        (64 + 4, 6, VirtioLayoutError::InvalidCapability(64)),
        (64 + 12, 55, VirtioLayoutError::InvalidCapability(64)),
        (80 + 2, 16, VirtioLayoutError::InvalidCapability(80)),
        (100 + 1, 0, VirtioLayoutError::MissingKind(4)),
        (
            116 + 1,
            64,
            VirtioLayoutError::List(CapabilityError::Cycle(64)),
        ),
    ] {
        let mut image = valid;
        image[offset] = byte;
        assert_eq!(decode(&image), Err(error));
    }
}

#[test]
fn enforces_virtio_register_alignment_by_region() {
    let decode = |bytes: &[u8]| ConfigSpace::parse(bytes).unwrap().virtio_block_layout();
    let valid = virtio_block_snapshot();
    for capability in [64, 80, 116] {
        let mut bytes = valid;
        bytes[capability + 8] = 1;
        assert_eq!(
            decode(&bytes),
            Err(VirtioLayoutError::InvalidCapability(capability as u8))
        );
    }

    let mut bytes = valid;
    bytes[80 + 8] = 2;
    bytes[100 + 8] = 1;
    bytes[96..100].copy_from_slice(&2u32.to_le_bytes());
    let mut layout = decode(&bytes).unwrap().unwrap();
    assert_eq!(layout.isr.offset, 0x3001);
    assert_eq!(layout.queue_notify_bar_offset(1), Ok(0x2004));
    let mut lengths = [None; 6];
    lengths[4] = Some(0x4008);
    assert_eq!(layout.validate_bar_lengths(&lengths), Ok(()));
    layout.common.offset += 2;
    assert_eq!(
        layout.validate_bar_lengths(&lengths),
        Err(VirtioBoundsError::MisalignedRegion(4))
    );
}

#[test]
fn requires_zero_or_an_even_power_of_two_as_notification_multiplier() {
    let mut bytes = virtio_block_snapshot();
    let mut lengths = [None; 6];
    lengths[4] = Some(0x4008);
    for multiplier in [0u32, 2, 4, 1 << 31] {
        bytes[96..100].copy_from_slice(&multiplier.to_le_bytes());
        let layout = ConfigSpace::parse(&bytes)
            .unwrap()
            .virtio_block_layout()
            .unwrap()
            .unwrap();
        assert_eq!(layout.notify_multiplier, multiplier);
        assert_eq!(layout.validate_bar_lengths(&lengths), Ok(()));
    }
    let mut layout = ConfigSpace::parse(&bytes)
        .unwrap()
        .virtio_block_layout()
        .unwrap()
        .unwrap();
    for multiplier in [1u32, 3, 6, u32::MAX] {
        bytes[96..100].copy_from_slice(&multiplier.to_le_bytes());
        assert_eq!(
            ConfigSpace::parse(&bytes).unwrap().virtio_block_layout(),
            Err(VirtioLayoutError::InvalidCapability(80))
        );
        layout.notify_multiplier = multiplier;
        assert_eq!(
            layout.validate_bar_lengths(&lengths),
            Err(VirtioBoundsError::InvalidNotificationMultiplier)
        );
        assert_eq!(
            layout.queue_notify_bar_offset(0),
            Err(VirtioBoundsError::InvalidNotificationMultiplier)
        );
    }
}

#[test]
fn bounds_all_virtio_regions_against_granted_memory_bars() {
    let bytes = virtio_block_snapshot();
    let mut layout = ConfigSpace::parse(&bytes)
        .unwrap()
        .virtio_block_layout()
        .unwrap()
        .unwrap();
    let mut lengths = [None; 6];
    lengths[4] = Some(0x4008);
    assert_eq!(layout.validate_bar_lengths(&lengths), Ok(()));
    lengths[4] = Some(0x4007);
    assert_eq!(
        layout.validate_bar_lengths(&lengths),
        Err(VirtioBoundsError::RegionOutsideBar(4))
    );
    layout.isr.bar = 5;
    lengths[4] = Some(0x4008);
    assert_eq!(
        layout.validate_bar_lengths(&lengths),
        Err(VirtioBoundsError::MissingBar(5))
    );
    layout.isr.bar = 4;
    layout.device.length = 7;
    assert_eq!(
        layout.validate_bar_lengths(&lengths),
        Err(VirtioBoundsError::RegionTooShort(4))
    );

    layout.device.offset = u32::MAX - 3;
    layout.device.length = 8;
    lengths[4] = Some(1 << 32);
    assert_eq!(
        layout.validate_bar_lengths(&lengths),
        Err(VirtioBoundsError::RegionOutsideBar(4))
    );
}

#[test]
fn bounds_the_16_bit_queue_notification_with_a_checked_offset() {
    let bytes = virtio_block_snapshot();
    let mut layout = ConfigSpace::parse(&bytes)
        .unwrap()
        .virtio_block_layout()
        .unwrap()
        .unwrap();
    layout.notify.length = 6;
    assert_eq!(layout.queue_notify_bar_offset(1), Ok(0x2004));
    layout.notify.length = 5;
    assert_eq!(
        layout.queue_notify_bar_offset(1),
        Err(VirtioBoundsError::InvalidNotificationOffset)
    );
    layout.notify_multiplier = 0;
    assert_eq!(layout.queue_notify_bar_offset(u16::MAX), Ok(0x2000));
    layout.notify.offset += 1;
    assert_eq!(
        layout.queue_notify_bar_offset(0),
        Err(VirtioBoundsError::InvalidNotificationOffset)
    );
    layout.notify.offset -= 1;
    layout.notify.length = u32::MAX;
    layout.notify_multiplier = 1 << 31;
    assert_eq!(
        layout.queue_notify_bar_offset(u16::MAX),
        Err(VirtioBoundsError::InvalidNotificationOffset)
    );
}

struct CommonRegisters {
    bytes: [u8; 24],
    length: usize,
    reads: core::cell::Cell<usize>,
}

impl kitty_hal::RegisterBlock for CommonRegisters {
    fn read8(&self, offset: u64) -> Option<u8> {
        self.reads.set(self.reads.get() + 1);
        let offset = usize::try_from(offset.checked_sub(0x1000)?).ok()?;
        self.bytes.get(..self.length)?.get(offset).copied()
    }

    fn read16(&self, offset: u64) -> Option<u16> {
        self.reads.set(self.reads.get() + 1);
        if !offset.is_multiple_of(2) {
            return None;
        }
        let offset = usize::try_from(offset.checked_sub(0x1000)?).ok()?;
        let bytes = self
            .bytes
            .get(..self.length)?
            .get(offset..offset.checked_add(2)?)?;
        Some(u16::from_le_bytes(bytes.try_into().ok()?))
    }

    fn read32(&self, _: u64) -> Option<u32> {
        panic!("common configuration must use byte and word reads")
    }

    fn read64(&self, _: u64) -> Option<u64> {
        panic!("common configuration must use byte and word reads")
    }

    fn write32(&self, _: u64, _: u32) -> Option<()> {
        panic!("reading common configuration must not write")
    }

    fn write64(&self, _: u64, _: u64) -> Option<()> {
        panic!("reading common configuration must not write")
    }
}

#[test]
fn reads_virtio_common_registers_at_their_native_width() {
    use kitty_hal::RegisterBlock;

    let image = virtio_block_snapshot();
    let layout = ConfigSpace::parse(&image)
        .unwrap()
        .virtio_block_layout()
        .unwrap()
        .unwrap();
    let mut registers = CommonRegisters {
        bytes: [0xA5; 24],
        length: 24,
        reads: core::cell::Cell::new(0),
    };
    registers.bytes[16..18].copy_from_slice(&u16::MAX.to_le_bytes());
    registers.bytes[18..20].copy_from_slice(&257u16.to_le_bytes());
    registers.bytes[20] = 0x0F;
    assert_eq!(
        layout.common_config(&registers),
        Some(VirtioBlockCommon {
            status: 0x0F,
            num_queues: 257,
            msix_config: u16::MAX,
        })
    );
    assert_eq!(registers.reads.get(), 3);
    // A capability that does not provide a write width refuses it.
    assert_eq!(registers.write8(0x1014, 0), None);
    assert_eq!(registers.write16(0x1010, 0), None);

    registers.length = 20;
    assert_eq!(layout.common_config(&registers), None);
}

#[test]
fn refuses_an_invalid_common_region_before_reading_registers() {
    let image = virtio_block_snapshot();
    let mut layout = ConfigSpace::parse(&image)
        .unwrap()
        .virtio_block_layout()
        .unwrap()
        .unwrap();
    let registers = CommonRegisters {
        bytes: [0; 24],
        length: 24,
        reads: core::cell::Cell::new(0),
    };
    layout.common.length = 55;
    assert_eq!(layout.common_config(&registers), None);
    layout.common.length = 56;
    layout.common.offset += 1;
    assert_eq!(layout.common_config(&registers), None);
    assert_eq!(registers.reads.get(), 0);
}

struct NegotiationRegisters {
    offered: u64,
    accepted: core::cell::Cell<u64>,
    device_select: core::cell::Cell<u32>,
    driver_select: core::cell::Cell<u32>,
    status: core::cell::Cell<u8>,
    reset_stuck: bool,
    reject_features: bool,
}

impl NegotiationRegisters {
    fn new(offered: u64) -> Self {
        Self {
            offered,
            accepted: core::cell::Cell::new(0),
            device_select: core::cell::Cell::new(0),
            driver_select: core::cell::Cell::new(0),
            status: core::cell::Cell::new(4),
            reset_stuck: false,
            reject_features: false,
        }
    }
}

impl kitty_hal::RegisterBlock for NegotiationRegisters {
    fn read8(&self, offset: u64) -> Option<u8> {
        (offset == 0x1014).then(|| self.status.get())
    }

    fn write8(&self, offset: u64, value: u8) -> Option<()> {
        if offset != 0x1014 {
            return None;
        }
        if value == 0 && self.reset_stuck {
            return Some(());
        }
        let value = if self.reject_features {
            value & !8
        } else {
            value
        };
        self.status.set(value);
        Some(())
    }

    fn read32(&self, offset: u64) -> Option<u32> {
        if offset != 0x1004 || self.device_select.get() > 1 {
            return None;
        }
        Some((self.offered >> (32 * self.device_select.get())) as u32)
    }

    fn write32(&self, offset: u64, value: u32) -> Option<()> {
        match offset {
            0x1000 => self.device_select.set(value),
            0x1008 => self.driver_select.set(value),
            0x100C => {
                let shift = 32u32.checked_mul(self.driver_select.get())?;
                if shift >= 64 {
                    return None;
                }
                let mask = u64::from(u32::MAX) << shift;
                self.accepted
                    .set((self.accepted.get() & !mask) | (u64::from(value) << shift));
            }
            _ => return None,
        }
        Some(())
    }

    fn read64(&self, _: u64) -> Option<u64> {
        panic!("feature negotiation uses separate 32-bit feature banks")
    }

    fn write64(&self, _: u64, _: u64) -> Option<()> {
        panic!("feature negotiation uses separate 32-bit feature banks")
    }
}

#[test]
fn negotiates_only_version_one_and_read_only_before_starting_a_queue() {
    let image = virtio_block_snapshot();
    let layout = ConfigSpace::parse(&image)
        .unwrap()
        .virtio_block_layout()
        .unwrap()
        .unwrap();
    for (offered, accepted) in [(1 << 32, 1 << 32), (u64::MAX, (1 << 32) | (1 << 5))] {
        let registers = NegotiationRegisters::new(offered);
        assert_eq!(layout.negotiate_read_only(&registers, 3), Ok(accepted));
        assert_eq!(registers.accepted.get(), accepted);
        assert_eq!(registers.status.get(), 11); // DRIVER_OK is still clear.
    }
}

#[test]
fn fails_closed_when_reset_or_modern_feature_negotiation_is_refused() {
    use VirtioTransportError::*;

    let image = virtio_block_snapshot();
    let layout = ConfigSpace::parse(&image)
        .unwrap()
        .virtio_block_layout()
        .unwrap()
        .unwrap();
    let mut stuck = NegotiationRegisters::new(1 << 32);
    stuck.reset_stuck = true;
    assert_eq!(layout.negotiate_read_only(&stuck, 3), Err(ResetTimeout));
    assert_ne!(stuck.status.get() & 128, 0);
    assert_eq!(stuck.accepted.get(), 0);

    let legacy = NegotiationRegisters::new(u32::MAX.into());
    assert_eq!(
        layout.negotiate_read_only(&legacy, 3),
        Err(VersionOneMissing)
    );
    assert_eq!(legacy.status.get(), 3 | 128);
    assert_eq!(legacy.accepted.get(), 0);

    let mut refused = NegotiationRegisters::new(1 << 32);
    refused.reject_features = true;
    assert_eq!(
        layout.negotiate_read_only(&refused, 3),
        Err(FeaturesRejected)
    );
    assert_eq!(refused.status.get(), 3 | 128);

    let inaccessible = CommonRegisters {
        bytes: [0; 24],
        length: 24,
        reads: core::cell::Cell::new(0),
    };
    assert_eq!(layout.negotiate_read_only(&inaccessible, 3), Err(Registers));
}
