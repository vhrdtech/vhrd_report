//! A text that is taken as a command of the hand-out is one of its three forms, byte for byte.
#![no_main]

use libfuzzer_sys::fuzz_target;
use vhrd_report_inbox::Command;

fuzz_target!(|text: &[u8]| {
    if let Some(command) = Command::parse(text) {
        assert_eq!(command.to_string().as_bytes(), text);
    }
});
