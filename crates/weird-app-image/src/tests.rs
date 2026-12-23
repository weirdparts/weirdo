use super::*;
const POLICY: Policy = Policy {
    part: Part::D121Bav,
    board: [0x53; 32],
};
fn header() -> Header {
    Header {
        part: POLICY.part,
        board: POLICY.board,
        load: APP_MIN,
        file_size: 4,
        memory_size: 64,
        entry: APP_MIN,
        stack_bottom: APP_MIN + 4096,
        stack_top: APP_MIN + 8192,
        global_pointer: APP_MIN + 2048,
        payload_crc: CRC.checksum(&[1, 2, 3, 4]),
    }
}

#[test]
fn persistent_storage_bounds_include_the_header() {
    let layout = header().validate(POLICY).unwrap();
    assert!(layout.check_storage(HEADER_LEN as u32 + 4).is_ok());
    for capacity in [0, 4, HEADER_LEN as u32, HEADER_LEN as u32 + 3] {
        assert_eq!(layout.check_storage(capacity), Err(Error::Length));
    }
    // An absent, erased, truncated or corrupt header never permits a read.
    assert!(Header::decode(&[0xff; HEADER_LEN], POLICY).is_err());
    assert!(Header::decode(&[0; HEADER_LEN], POLICY).is_err());
}

#[test]
fn canonical_header_and_every_single_byte_corruption() {
    let h = header();
    let bytes = h.encode();
    assert_eq!(Header::decode(&bytes, POLICY).unwrap().header(), h);
    assert_eq!(CRC.checksum(b"123456789"), 0xcbf43926);
    for at in 0..HEADER_LEN {
        let mut corrupt = bytes;
        corrupt[at] ^= 0x80;
        assert!(Header::decode(&corrupt, POLICY).is_err(), "offset {at}");
    }
}

#[test]
fn policy_is_not_supplied_by_the_image() {
    let mut h = header();
    h.part = Part::D121Bbv;
    assert_eq!(
        Header::decode(&h.encode(), POLICY).unwrap_err(),
        Error::Identity
    );
    h = header();
    h.board[0] ^= 1;
    assert_eq!(
        Header::decode(&h.encode(), POLICY).unwrap_err(),
        Error::Identity
    );
}

#[test]
fn invalid_bounds_entries_stacks_and_global_pointer() {
    let edits: &[fn(&mut Header)] = &[
        |h| h.load = BASE,
        |h| h.load = u32::MAX - 63,
        |h| h.file_size = 0,
        |h| h.file_size = u32::MAX,
        |h| h.memory_size = 3,
        |h| h.memory_size = u32::MAX,
        |h| h.entry += 1,
        |h| h.entry += h.file_size,
        |h| h.entry -= 2,
        |h| h.stack_bottom = h.load,
        |h| h.stack_top = h.stack_bottom + 4095,
        |h| h.stack_bottom = h.stack_top + 16,
        |h| h.stack_top = BASE + 8 * 1024 * 1024,
        |h| h.global_pointer = 0,
        |h| h.global_pointer = h.stack_bottom,
        |h| h.global_pointer += 1,
    ];
    for edit in edits {
        let mut h = header();
        edit(&mut h);
        assert!(Header::decode(&h.encode(), POLICY).is_err(), "{h:?}");
    }
}

#[test]
fn no_destination_change_until_payload_and_lengths_pass() {
    let layout = header().validate(POLICY).unwrap();
    let mut bytes = [0xaa; 64];
    assert_eq!(
        layout.copy_image(&[1, 2, 3, 5], &mut bytes),
        Err(Error::Checksum)
    );
    assert_eq!(bytes, [0xaa; 64]);
    assert_eq!(
        layout.copy_image(&[1, 2, 3, 4], &mut bytes[..63]),
        Err(Error::Length)
    );
    assert_eq!(bytes, [0xaa; 64]);
    layout.copy_image(&[1, 2, 3, 4], &mut bytes).unwrap();
    assert_eq!(&bytes[..4], &[1, 2, 3, 4]);
    assert!(bytes[4..].iter().all(|&b| b == 0));
    assert_eq!(layout.image_range(), 65536..65600);
    assert_eq!(layout.stack_range(), 69632..73728);
    assert_eq!(layout.free_start(), APP_MIN + 8192);
}
