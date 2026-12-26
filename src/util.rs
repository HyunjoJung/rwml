//! Bounds-checked little-endian primitives. Every read returns `None` on
//! out-of-bounds so the parser degrades to an error instead of panicking on
//! malformed input.

#[inline]
pub(crate) fn u16le(b: &[u8], off: usize) -> Option<u16> {
    let s = b.get(off..off + 2)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

#[inline]
pub(crate) fn u32le(b: &[u8], off: usize) -> Option<u32> {
    let s = b.get(off..off + 4)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// The length of a value's `Debug` form: a measure of its size that covers every string,
/// run and layout value inside it, and any field added later.
pub(crate) fn debug_size(value: &impl std::fmt::Debug) -> usize {
    struct Count(usize);
    impl std::fmt::Write for Count {
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            self.0 += text.len();
            Ok(())
        }
    }
    let mut count = Count(0);
    let _ = std::fmt::write(&mut count, format_args!("{value:?}"));
    count.0
}

/// Units of work done on this thread, so tests can check how a reader's cost grows
/// without measuring time.
#[cfg(all(test, feature = "docx"))]
pub(crate) mod work {
    use std::cell::Cell;

    #[derive(Clone, Copy)]
    pub(crate) enum Work {
        /// Table rows whose width was measured while reading tables.
        MeasuredRows,
        /// Cells counted against the table formula limits.
        FormulaCells,
        /// Header and footer parts parsed.
        HeaderFooterParts,
        /// Bytes of pictures copied into the model.
        PictureBytes,
        /// Sectors visited while checking the streams of a compound file.
        ContainerSectors,
        /// Characters read while splitting table formulas into words.
        FormulaCharacters,
    }

    const KINDS: usize = 6;

    thread_local! {
        static DONE: [Cell<usize>; KINDS] = const { [const { Cell::new(0) }; KINDS] };
    }

    pub(crate) fn add(kind: Work, amount: usize) {
        DONE.with(|done| done[kind as usize].set(done[kind as usize].get() + amount));
    }

    /// The amount of `kind` done while running `run`, with its result.
    pub(crate) fn during<T>(kind: Work, run: impl FnOnce() -> T) -> (usize, T) {
        let before = DONE.with(|done| done[kind as usize].get());
        let result = run();
        (DONE.with(|done| done[kind as usize].get()) - before, result)
    }
}
