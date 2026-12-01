extern crate std;

use self::std::vec::Vec;
use super::*;

const HID_RECORD: [u8; 9] = [9, 0x21, 0x11, 0x01, 0, 1, 0x22, 63, 0];
const KEYBOARD: [u8; 9] = [9, 4, 0, 0, 1, 3, 1, 1, 0];
const KEYS_IN: [u8; 7] = [7, 5, 0x81, 3, 8, 0, 10];
const MOUSE: [u8; 9] = [9, 4, 1, 1, 1, 3, 1, 2, 0];
const MOUSE_IN: [u8; 7] = [7, 5, 0x82, 3, 3, 0, 4];

fn configuration(records: &[&[u8]]) -> Vec<u8> {
    let total = (9 + records.iter().map(|record| record.len()).sum::<usize>()) as u16;
    let [low, high] = total.to_le_bytes();
    let mut bytes = [9, 2, low, high, 2, 1, 0, 0x80, 50].to_vec();
    for record in records {
        bytes.extend_from_slice(record);
    }
    bytes
}

#[test]
fn finds_boot_interfaces_and_skips_unrelated_interfaces_and_padding() {
    let vendor = [9, 4, 2, 0, 1, 0xff, 0, 0, 0];
    let vendor_ep = [7, 5, 0x83, 2, 64, 0, 0];
    let mut bytes = configuration(&[
        &vendor,
        &vendor_ep,
        &KEYBOARD,
        &HID_RECORD,
        &KEYS_IN,
        &MOUSE,
        &HID_RECORD,
        &MOUSE_IN,
    ]);
    bytes.extend([0, 0, 0xff]);
    let config = Configuration::parse(&bytes).unwrap();
    assert_eq!(config.value(), 1);
    let mut interfaces = config.boot_interfaces();
    let keyboard = interfaces.next().unwrap().unwrap();
    assert_eq!(
        keyboard,
        BootInterface {
            number: 0,
            alternate_setting: 0,
            protocol: BootProtocol::Keyboard,
            input: InterruptIn {
                address: 0x81,
                max_packet_bytes: 8,
                transactions: 1,
                interval: 10
            },
            report_descriptor_bytes: 63,
        },
    );
    let mouse = interfaces.next().unwrap().unwrap();
    assert_eq!(
        (mouse.number, mouse.alternate_setting, mouse.protocol),
        (1, 1, BootProtocol::Mouse)
    );
    assert_eq!(
        mouse.input,
        InterruptIn {
            address: 0x82,
            max_packet_bytes: 3,
            transactions: 1,
            interval: 4
        }
    );
    assert_eq!(interfaces.next(), None);
}

#[test]
fn never_borrows_a_hid_descriptor_or_endpoint_from_another_interface() {
    let bytes = configuration(&[&KEYBOARD, &HID_RECORD, &MOUSE, &HID_RECORD, &MOUSE_IN]);
    let config = Configuration::parse(&bytes).unwrap();
    let mut interfaces = config.boot_interfaces();
    assert_eq!(
        interfaces.next(),
        Some(Err(ConfigurationError::EndpointCount))
    );
    assert_eq!(interfaces.next().unwrap().unwrap().number, 1);
    assert_eq!(interfaces.next(), None);
}

#[test]
fn rejects_malformed_lengths_before_iteration() {
    for record in [
        &[0, 0][..],
        &[3, 0][..],
        &[2, INTERFACE][..],
        &[2, ENDPOINT][..],
    ] {
        assert!(matches!(
            Configuration::parse(&configuration(&[record])),
            Err(ConfigurationError::Descriptor)
        ));
    }
    let bytes = configuration(&[&KEYBOARD, &HID_RECORD, &KEYS_IN]);
    for size in 0..bytes.len() {
        assert!(Configuration::parse(&bytes[..size]).is_err());
    }
}

#[test]
fn rejects_duplicate_addresses_small_packets_and_invalid_reports() {
    let keyboard = [9, 4, 0, 0, 2, 3, 1, 1, 0];
    let duplicate = configuration(&[&keyboard, &HID_RECORD, &KEYS_IN, &KEYS_IN]);
    let config = Configuration::parse(&duplicate).unwrap();
    assert_eq!(
        config.boot_interfaces().next(),
        Some(Err(ConfigurationError::Endpoint))
    );

    for endpoint in [
        [7, 5, 0x81, 3, 7, 0, 1],
        [7, 5, 0x81, 3, 8, 0x18, 1],
        [7, 5, 0x81, 3, 8, 0, 0],
    ] {
        let bytes = configuration(&[&KEYBOARD, &HID_RECORD, &endpoint]);
        let config = Configuration::parse(&bytes).unwrap();
        assert_eq!(
            config.boot_interfaces().next(),
            Some(Err(ConfigurationError::Endpoint))
        );
    }

    let hid = [9, 0x21, 0x11, 0x01, 0, 1, 0x22, 0, 0];
    let bytes = configuration(&[&KEYBOARD, &hid, &KEYS_IN]);
    let config = Configuration::parse(&bytes).unwrap();
    assert_eq!(
        config.boot_interfaces().next(),
        Some(Err(ConfigurationError::HidDescriptor))
    );
}
