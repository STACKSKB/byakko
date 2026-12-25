//! Nia87 Bluetooth HID uses one numbered input/output report. Only the
//! enclosed 64 bytes participate in the ordinary keyboard command checksum.

use byakko_core::contract::DeviceChange;

pub const REPORT_ID: u8 = 6;
pub const REPORT_LEN: usize = 66;
pub type Report = [u8; REPORT_LEN];

pub fn command(payload: &[u8; 64]) -> Report {
    output(0x55, payload)
}

/// The stream marker occupies the same HID byte as the command marker.
pub fn host_frame(payload: &[u8; 64]) -> Report {
    output(0x56, payload)
}

fn output(marker: u8, payload: &[u8; 64]) -> Report {
    let mut report = [0; REPORT_LEN];
    report[..2].copy_from_slice(&[REPORT_ID, marker]);
    report[2..].copy_from_slice(payload);
    report
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Input {
    Reply([u8; 64]),
    Event(Option<DeviceChange>),
    Echo([u8; 64]),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidReport,
    UnexpectedReply,
    Asleep,
    Timeout,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::InvalidReport => "Invalid Nia87 Bluetooth report.",
            Self::UnexpectedReply => "Unexpected Nia87 Bluetooth reply. Choose Read / reconnect.",
            Self::Asleep => "The Bluetooth keyboard appears to be asleep. Press a key, then choose Read / reconnect.",
            Self::Timeout => "No Bluetooth keyboard reply. Press a key, then choose Read / reconnect.",
        })
    }
}
impl std::error::Error for Error {}

pub fn decode(report: &Report) -> Result<Input, Error> {
    let [REPORT_ID, marker, payload @ ..] = *report else {
        return Err(Error::InvalidReport);
    };
    match marker {
        0x55 => Ok(Input::Reply(payload)),
        0x66 => Ok(Input::Event(super::notifications::decode(5, &payload[..3]))),
        0x88 => Ok(Input::Echo(payload)),
        _ => Err(Error::InvalidReport),
    }
}

/// Each getter has one outstanding reply. Raw pages have no opcode or header.
pub fn getter_reply(request: &[u8; 64], input: Input) -> Result<Option<[u8; 64]>, Error> {
    match input {
        Input::Event(_) => Ok(None),
        Input::Echo(copy) if copy == *request => Err(Error::Asleep),
        Input::Reply(payload)
            if matches!(request[0], 0x89 | 0x90 | 0x8b | 0x8c) || payload[0] == request[0] =>
        {
            Ok(Some(payload))
        }
        _ => Err(Error::UnexpectedReply),
    }
}

/// Silence after a successful output is transport acceptance. An exact
/// negative echo means the controller declined this command. Any other
/// command input leaves the outcome uncertain.
pub fn setter_result(payload: &[u8; 64], input: Option<Input>) -> Result<(), Error> {
    match input {
        None => Ok(()),
        Some(Input::Echo(copy)) if copy == *payload => Err(Error::Asleep),
        Some(_) => Err(Error::UnexpectedReply),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nia87::{
        protocol::read_request,
        settings::{self, Setting},
    };

    #[test]
    fn setters_accept_silence_and_distinguish_an_exact_negative_echo() {
        let payload = settings::write_report(Setting::Debounce(2)).unwrap();
        assert_eq!(
            &command(&payload)[..10],
            &[6, 0x55, 0x11, 0, 2, 0, 0, 0, 0, 0xec]
        );
        assert_eq!(setter_result(&payload, None), Ok(()));
        assert_eq!(
            setter_result(&payload, Some(Input::Echo(payload))),
            Err(Error::Asleep)
        );
        for input in [Input::Reply(payload), Input::Echo([0; 64])] {
            assert_eq!(
                setter_result(&payload, Some(input)),
                Err(Error::UnexpectedReply)
            );
        }
    }

    #[test]
    fn command_preserves_the_payload_and_rejects_sleep_echo_even_for_profile_zero() {
        let request = read_request(0x85, 0, 0);
        let mut report = command(&request);
        assert_eq!(&report[..10], &[6, 0x55, 0x85, 0, 0, 0, 0, 0, 0, 0x7a]);
        assert_eq!(
            getter_reply(&request, decode(&report).unwrap()),
            Ok(Some(request))
        );
        report[1] = 0x88;
        assert_eq!(
            getter_reply(&request, decode(&report).unwrap()),
            Err(Error::Asleep)
        );
        report[1] = 0x77;
        assert_eq!(decode(&report), Err(Error::InvalidReport));
        report[..2].copy_from_slice(&[5, 0x55]);
        assert_eq!(decode(&report), Err(Error::InvalidReport));
    }

    #[test]
    fn raw_pages_preserve_every_byte_and_scalar_replies_match_the_getter() {
        for op in [0x89, 0x90, 0x8b, 0x8c] {
            let request = read_request(op, 0, 2);
            for page in [[0; 64], [0x66; 64], [0x88; 64], [0xff; 64]] {
                assert_eq!(
                    getter_reply(&request, decode(&command(&page)).unwrap()),
                    Ok(Some(page))
                );
            }
        }
        let request = read_request(0x8f, 0, 0);
        assert_eq!(
            getter_reply(&request, Input::Reply([0; 64])),
            Err(Error::UnexpectedReply)
        );
        assert_eq!(
            getter_reply(&request, Input::Echo([0; 64])),
            Err(Error::UnexpectedReply)
        );
    }

    #[test]
    fn events_are_separate_from_data_and_activity_markers_are_ignored() {
        let mut report = [0; REPORT_LEN];
        report[..5].copy_from_slice(&[6, 0x66, 4, 6, 0]);
        assert_eq!(
            decode(&report),
            Ok(Input::Event(Some(DeviceChange::Lighting)))
        );
        for state in [0, 1] {
            report[2..4].copy_from_slice(&[15, state]);
            assert_eq!(decode(&report), Ok(Input::Event(None)));
        }
    }
}
