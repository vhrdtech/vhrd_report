//! Files of earlier writers, kept as they were written.

use vhrd_report::{pack, read};

use crate::zips::{all_parts, entries_of, report};

/// Saved by `ve_report` of vhrd_egui at 21dd515b, from which this crate comes: [`all_parts`], with `Packed::save`.
const VE_REPORT: &[u8] = include_bytes!("../data/ve_report-21dd515b.zip");

#[test]
fn a_report_saved_by_ve_report_opens() {
    assert_eq!(read(VE_REPORT).expect("it reads"), report(all_parts()));
}

/// Each entry, not the zip as a whole: another version of the compression may pack the same bytes differently.
#[test]
fn the_same_report_is_written_as_ve_report_wrote_it() {
    let packed = pack(&report(all_parts())).expect("it packs");
    let (now, before) = (entries_of(packed.bytes()), entries_of(VE_REPORT));
    assert_eq!(now.len(), before.len(), "as many entries");
    for (now, before) in now.iter().zip(&before) {
        assert_eq!(now.name, before.name);
        assert_eq!(now.packed, before.packed, "{}", now.name);
    }
}
