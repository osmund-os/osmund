//! The modem's message numbers, and which of them may be sent.

pub const CALLS: u16 = 0x0000;
pub const CALL_CHANGED: u16 = 0x0009;
pub const CALL_RING: u16 = 0x000a;

pub const SEND_TEXT: u16 = 0x0100;
pub const TEXT_STORED: u16 = 0x0102;
pub const TEXT_CENTRE: u16 = 0x0108;
pub const ROOM_FOR_TEXTS: u16 = 0x010a;
pub const NEW_TEXT: u16 = 0x010c;
pub const TEXT_REPORT: u16 = 0x010d;

pub const SIM_STATUS: u16 = 0x0200;
/// Uses up a try when it is wrong; see `Service::unlock`
pub const SIM_PIN: u16 = 0x0201;
pub const SIM_FILE: u16 = 0x0208;
pub const SIM_CHANGED: u16 = 0x0210;
pub const SLOTS: u16 = 0x024d;
pub const SLOTS_CHANGED: u16 = 0x024e;

pub const SUBSCRIBER: u16 = 0x0400;

pub const START_DATA: u16 = 0x0600;
pub const STOP_DATA: u16 = 0x0601;
pub const DATA_LIST: u16 = 0x0602;
pub const ATTACH_APN: u16 = 0x0603;
pub const DATA_LIST_CHANGED: u16 = 0x0604;
pub const DATA_PROFILE: u16 = 0x0613;
pub const MOBILE_DATA: u16 = 0x0625;

pub const VOICE_STATE: u16 = 0x0700;
pub const DATA_STATE: u16 = 0x0701;
pub const OPERATOR: u16 = 0x0702;
pub const NETWORK_CHANGED: u16 = 0x070e;
pub const SET_DATA_SERVICE: u16 = 0x0710;
pub const GET_DATA_SERVICE: u16 = 0x0711;
pub const SET_NR_MODE: u16 = 0x0748;
pub const GET_NR_MODE: u16 = 0x0749;
pub const REFUSED_BY_NETWORK: u16 = 0x074a;

pub const SET_RADIO: u16 = 0x0800;
pub const GET_RADIO: u16 = 0x0801;
pub const RADIO_CHANGED: u16 = 0x0802;
pub const MODEM_WANTS_RESET: u16 = 0x0804;

pub const SIGNAL: u16 = 0x0900;
pub const NETWORK_TIME: u16 = 0x0905;
pub const SIGNAL_CHANGED: u16 = 0x0906;
pub const SIM_COUNT: u16 = 0x093f;

pub const CARRIER_PROFILE: u16 = 0x4600;
pub const CARRIER_PROFILE_STATUS: u16 = 0x4601;
pub const CARRIER_PROFILE_WANTED: u16 = 0x4602;

/// Everything this service sends.
const ALLOWED: [u16; 28] = [
    CALLS,
    SEND_TEXT,
    TEXT_STORED,
    TEXT_CENTRE,
    ROOM_FOR_TEXTS,
    SIM_STATUS,
    SIM_PIN,
    SIM_FILE,
    SLOTS,
    SUBSCRIBER,
    START_DATA,
    STOP_DATA,
    DATA_LIST,
    ATTACH_APN,
    DATA_PROFILE,
    MOBILE_DATA,
    VOICE_STATE,
    DATA_STATE,
    OPERATOR,
    SET_DATA_SERVICE,
    GET_DATA_SERVICE,
    SET_NR_MODE,
    GET_NR_MODE,
    SET_RADIO,
    GET_RADIO,
    SIGNAL,
    SIM_COUNT,
    CARRIER_PROFILE,
];

/// What must never leave this service, whatever is added above: it would write the modem's memory, read or
/// change the phone's identity, or use up a try at a lock.
const NEVER: [u16; 44] = [
    0x0103, 0x0104, 0x0109, // texts on the SIM, the text centre
    0x0202, 0x0203, 0x0204, 0x0205, 0x0206, 0x0207, 0x020a, // PUK, PIN2, a new PIN, and locks
    0x020c, 0x020d, 0x020f, 0x0241, 0x0249, 0x024c,
    0x0250, // raw SIM access, SIM power and slots
    0x0401, 0x0402, 0x0403, 0x0404, 0x0406, 0x0413, // IMEI and other identities
    0x050d, 0x0d22, // the barring password
    0x072e, 0x0766, // which networks the phone may use
    0x0907, 0x0908, 0x0910, 0x0911, 0x0922,
    0x0931, // factory reset, engineering, AT forwarding
    0x0937, 0x093a, 0x0940, 0x0942, 0x0947, 0x0948, // the modem's memory and logs
    0x4103, 0x4104, 0x4412, 0x4603, 0x4605, // IMEI software version, SIM lock, PIN
];
/// Remote SIM and satellite messages
const NEVER_FAMILIES: [u16; 2] = [0x0e, 0x13];

/// Where the modem reads its carrier profiles, inside the folder Google's programs see
pub const PROFILE_FOLDER: &[u8] = b"/vendor/firmware/carrierconfig";

/// The one file read from a SIM: the name of its carrier. Nothing else, and no write.
pub fn carrier_name_file(aid: &[u8]) -> Vec<u8> {
    let mut m = vec![0; 560];
    m[0] = 0xb0; // read
    m[1] = 2; // from the SIM's phone application
    m[2..4].copy_from_slice(&0x6f46_u16.to_le_bytes());
    m[4] = 4;
    m[5..9].copy_from_slice(&[0x00, 0x3f, 0xff, 0x7f]);
    m[19] = 17;
    let n = aid.len().min(16);
    m[543] = n as u8;
    m[544..544 + n].copy_from_slice(&aid[..n]);
    m
}

pub fn may_send(id: u16, payload: &[u8]) -> bool {
    if NEVER.contains(&id) || NEVER_FAMILIES.contains(&(id >> 8)) || !ALLOWED.contains(&id) {
        return false;
    }
    match id {
        SIM_FILE => {
            payload.len() == 560
                && payload
                    == carrier_name_file(&payload[544..544 + usize::from(payload[543]).min(16)])
        }
        SIM_PIN => {
            payload.len() == 26
                && (4..=8).contains(&payload[0])
                && payload[1..9].iter().enumerate().all(|(i, b)| {
                    let digit = i < usize::from(payload[0]);
                    b.is_ascii_digit() == digit && (digit || *b == 0)
                })
        }
        CARRIER_PROFILE => {
            payload.len() == 520
                && payload[..4] == (PROFILE_FOLDER.len() as u32).to_le_bytes()
                && payload[4..].starts_with(PROFILE_FOLDER)
        }
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_on_the_never_list_can_be_sent() {
        for id in NEVER {
            assert!(!may_send(id, &[]), "{id:04x}");
            assert!(!ALLOWED.contains(&id), "{id:04x}");
        }
        for id in (0x0e00..=0x0eff).chain(0x1300..=0x13ff) {
            assert!(!may_send(id, &[]));
        }
        assert!(may_send(SIM_STATUS, &[]));
        assert!(!may_send(0xffff, &[]));
        assert!(!may_send(0x0d00, &[]));
        let allowed = (0..=u16::MAX).filter(|id| {
            let with = |p: &[u8]| may_send(*id, p);
            with(&[]) || [SIM_PIN, SIM_FILE, CARRIER_PROFILE].contains(id)
        });
        assert_eq!(allowed.count(), 28);
    }

    #[test]
    fn only_a_proper_pin_is_sent() {
        let good = crate::wire::pin(&[0xa0; 16], "1234").unwrap();
        assert!(may_send(SIM_PIN, &good));
        for bad in ["123", "123456789", "12a4", ""] {
            assert!(crate::wire::pin(&[0xa0; 16], bad).is_none());
        }
        for (at, value) in [(0, 5), (0, 3), (2, b'x'), (6, b'1')] {
            let mut other = good.clone();
            other[at] = value;
            assert!(!may_send(SIM_PIN, &other), "byte {at}");
        }
    }

    #[test]
    fn only_the_carrier_name_is_read_from_the_sim() {
        let good = carrier_name_file(&[0xa0; 16]);
        assert!(may_send(SIM_FILE, &good));
        for (at, value) in [(0, 0xd6), (2, 0x07), (5, 1), (19, 9), (30, 1)] {
            let mut other = good.clone();
            other[at] = value;
            assert!(!may_send(SIM_FILE, &other), "byte {at}");
        }
        assert!(!may_send(CARRIER_PROFILE, &[0; 520]));
    }
}
