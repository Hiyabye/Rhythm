//! Time-zone rules shared by core (#690).

use jiff::{
    civil::DateTime,
    tz::{AmbiguousOffset, Offset, TimeZone},
    Timestamp,
};

/// Korean time, which has no daylight saving time: a fixed offset, never the
/// `Asia/Seoul` database entry.
pub(crate) const KST: Offset = Offset::constant(9);

/// The first instant `local` names in `zone`, or `None` when the clock skips
/// it. A repeated local time gives its first instant.
pub(crate) fn earliest(zone: &TimeZone, local: DateTime) -> Option<Timestamp> {
    match zone.to_ambiguous_timestamp(local).offset() {
        AmbiguousOffset::Unambiguous { offset } => offset.to_timestamp(local).ok(),
        AmbiguousOffset::Gap { .. } => None,
        AmbiguousOffset::Fold { before, after } => {
            let (before, after) = (before.to_timestamp(local), after.to_timestamp(local));
            before.ok().into_iter().chain(after.ok()).min()
        }
    }
}
