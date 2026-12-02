use super::*;

#[test]
fn decodes_queue_capacity_and_admin_and_io_doorbells() {
    let caps = ControllerCapabilities::from_cap(NVM_COMMAND_SET | 1023).unwrap();
    assert_eq!(caps.max_io_queue_entries(), 1024);
    for (queue_id, submission_tail) in [(0, 0x1000), (1, 0x1008), (2, 0x1010)] {
        assert_eq!(
            caps.doorbells(queue_id, submission_tail + 8),
            Ok(QueueDoorbells {
                submission_tail,
                completion_head: submission_tail + 4,
            })
        );
        assert_eq!(
            caps.doorbells(queue_id, submission_tail + 7),
            Err(ControllerError::WindowTooSmall)
        );
    }
}

#[test]
fn preserves_sparse_registers_and_the_full_unsigned_ranges() {
    let caps = ControllerCapabilities::from_cap(NVM_COMMAND_SET | (15 << 32) | 0xffff).unwrap();
    assert_eq!(caps.max_io_queue_entries(), 65_536);
    assert_eq!(caps.required_register_bytes(0), 0x2_1004);
    let bytes = caps.required_register_bytes(u16::MAX);
    assert_eq!(bytes, 0x3_fffe_1004);
    assert_eq!(
        caps.doorbells(u16::MAX, bytes),
        Ok(QueueDoorbells {
            submission_tail: bytes - 0x2_0004,
            completion_head: bytes - 4,
        })
    );
    assert_eq!(
        caps.doorbells(u16::MAX, bytes - 1),
        Err(ControllerError::WindowTooSmall)
    );
}

#[test]
fn rejects_unavailable_and_unsupported_controller_capabilities() {
    for (cap, error) in [
        (u64::MAX, ControllerError::RegisterUnavailable),
        (NVM_COMMAND_SET, ControllerError::IoQueueCapacity),
        (1, ControllerError::CommandSet),
        (NVM_COMMAND_SET | (1 << 48) | 1, ControllerError::PageSize),
    ] {
        assert_eq!(ControllerCapabilities::from_cap(cap), Err(error));
    }
}
