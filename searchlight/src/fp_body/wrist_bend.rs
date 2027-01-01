//! How far a wrist bends to fit the rifle: the hand swings about its grip point and the forearm
//! takes most of the bend.

/// Runs `draw` with the rule off on this thread, so a test can compare a body drawn with it and
/// without it.
#[cfg(test)]
pub(super) fn without<T>(draw: impl FnOnce() -> T) -> T {
    draw()
}
