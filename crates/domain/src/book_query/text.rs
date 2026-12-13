//! Search text folding and collation keys for Library queries (LIB-007,
//! LIB-009). Compatibility decomposition, mark classification and ordering
//! come from the Windows national language support functions, so matching
//! and sorting follow the user's locale without a Unicode table of our own.

use std::ptr;

use windows_sys::Win32::Globalization::{
    C3_ALPHA, C3_DIACRITIC, C3_NONSPACING, CT_CTYPE3, GetStringTypeW, LCMAP_SORTKEY, LCMapStringEx,
    LINGUISTIC_IGNORECASE, LINGUISTIC_IGNOREDIACRITIC, NormalizationKC, NormalizationKD,
    NormalizeString, SORT_DIGITSASNUMBERS,
};

/// Text as search compares it: lowercase, without accents or other marks,
/// apostrophes inside words removed and every other run of punctuation or
/// space a single space. `compact` drops those spaces as well, so "e-book"
/// matches "ebook".
#[derive(Clone, Debug, Default)]
pub(super) struct Folded {
    pub(super) normalized: String,
    pub(super) compact: String,
}

impl Folded {
    pub(super) fn new(value: &str) -> Self {
        let normalized = normalize(value);
        let compact = normalized.replace(' ', "");
        Self {
            normalized,
            compact,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.normalized.is_empty()
    }

    pub(super) fn tokens(&self) -> impl Iterator<Item = &str> {
        self.normalized.split(' ').filter(|token| !token.is_empty())
    }
}

/// Folds `value` for matching. A query and a field fold the same way.
pub(super) fn normalize(value: &str) -> String {
    let base = without_marks(&value.trim().to_lowercase()).replace(['\u{2019}', '\u{2018}'], "'");
    let chars: Vec<char> = base.chars().collect();
    let mut folded = String::with_capacity(base.len());
    let mut gap = false;
    for (at, &char) in chars.iter().enumerate() {
        if char.is_alphanumeric() {
            if gap && !folded.is_empty() {
                folded.push(' ');
            }
            gap = false;
            folded.push(char);
        } else if char == '\''
            && at > 0
            && chars[at - 1].is_alphanumeric()
            && chars.get(at + 1).is_some_and(|next| next.is_alphanumeric())
        {
            // "Don't" matches "dont".
        } else {
            gap = true;
        }
    }
    folded
}

/// Decomposes `value` and removes its accents and other combining or
/// spacing diacritical marks.
fn without_marks(value: &str) -> String {
    if value.is_ascii() {
        // ASCII decomposes to itself; its only diacritical marks are these.
        return value.replace(['^', '`'], "");
    }
    let wide: Vec<u16> = value.encode_utf16().collect();
    let decomposed = normalize_wide(&wide, NormalizationKD).unwrap_or(wide);
    let Ok(length) = i32::try_from(decomposed.len()) else {
        return value.to_owned();
    };
    let mut types = vec![0u16; decomposed.len()];
    // SAFETY: both buffers hold `length` UTF-16 units and outlive the call.
    let classified =
        unsafe { GetStringTypeW(CT_CTYPE3, decomposed.as_ptr(), length, types.as_mut_ptr()) } != 0;
    if !classified {
        return String::from_utf16_lossy(&decomposed);
    }
    // Windows also classes some letters, such as "ø", as nonspacing
    // diacritics; letters stay.
    let mark = |kind: u16| {
        kind & (C3_DIACRITIC | C3_NONSPACING) as u16 != 0 && kind & C3_ALPHA as u16 == 0
    };
    let kept: Vec<u16> = decomposed
        .iter()
        .zip(&types)
        .filter(|(_, kind)| !mark(**kind))
        .map(|(unit, _)| *unit)
        .collect();
    String::from_utf16_lossy(&kept)
}

/// Series identity preserves punctuation and accents, unlike book search.
pub(super) fn series_key(value: &str) -> String {
    if value.is_empty() {
        return String::new();
    }
    let normalized = if value.is_ascii() {
        value.to_owned()
    } else {
        let wide: Vec<u16> = value.encode_utf16().collect();
        normalize_wide(&wide, NormalizationKC)
            .map_or_else(|| value.to_owned(), |wide| String::from_utf16_lossy(&wide))
    };
    normalized
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Normalizes valid UTF-16 through the requested Windows normalization form.
fn normalize_wide(wide: &[u16], form: i32) -> Option<Vec<u16>> {
    let length = i32::try_from(wide.len()).ok()?;
    // SAFETY: the source holds `length` units; a null destination of length
    // zero asks only for the required size.
    let mut estimate = unsafe { NormalizeString(form, wide.as_ptr(), length, ptr::null_mut(), 0) };
    // The estimate can be short; a few attempts settle any realistic text.
    for _ in 0..4 {
        let capacity = usize::try_from(estimate).ok().filter(|size| *size > 0)?;
        let mut decomposed = vec![0u16; capacity];
        // SAFETY: the destination holds `estimate` units and outlives the call.
        let written = unsafe {
            NormalizeString(
                form,
                wide.as_ptr(),
                length,
                decomposed.as_mut_ptr(),
                estimate,
            )
        };
        if written > 0 {
            decomposed.truncate(usize::try_from(written).ok()?);
            return Some(decomposed);
        }
        // A non-positive result carries the negated new estimate when the
        // buffer was too small, and zero or less for any other failure.
        if written == 0 || -written <= estimate {
            return None;
        }
        estimate = -written;
    }
    None
}

/// A key that orders text as the user's locale does, ignoring case and
/// accents and comparing digit runs as numbers, so "Book 2" sorts before
/// "Book 10". Compare keys bytewise.
pub(super) fn sort_key(value: &str) -> Box<[u8]> {
    let wide: Vec<u16> = value.encode_utf16().collect();
    let Ok(length) = i32::try_from(wide.len()) else {
        return ordinal_key(value);
    };
    if length == 0 {
        return Box::default();
    }
    let flags =
        LCMAP_SORTKEY | LINGUISTIC_IGNORECASE | LINGUISTIC_IGNOREDIACRITIC | SORT_DIGITSASNUMBERS;
    // SAFETY: the source holds `length` units; a null destination of length
    // zero asks only for the key's size in bytes.
    let size = unsafe {
        LCMapStringEx(
            ptr::null(),
            flags,
            wide.as_ptr(),
            length,
            ptr::null_mut(),
            0,
            ptr::null(),
            ptr::null(),
            0,
        )
    };
    let Some(capacity) = usize::try_from(size).ok().filter(|size| *size > 0) else {
        return ordinal_key(value);
    };
    let mut key = vec![0u8; capacity];
    // SAFETY: with LCMAP_SORTKEY the destination is a byte buffer of `size`
    // bytes, which `key` holds for the duration of the call.
    let written = unsafe {
        LCMapStringEx(
            ptr::null(),
            flags,
            wide.as_ptr(),
            length,
            key.as_mut_ptr().cast(),
            size,
            ptr::null(),
            ptr::null(),
            0,
        )
    };
    match usize::try_from(written) {
        Ok(written) if written > 0 => {
            key.truncate(written);
            key.into_boxed_slice()
        }
        _ => ordinal_key(value),
    }
}

/// The order used only if Windows cannot produce a key for valid text: still
/// deterministic, though not locale-aware.
fn ordinal_key(value: &str) -> Box<[u8]> {
    value.to_lowercase().into_bytes().into_boxed_slice()
}

/// `epoch_ms`, UTC Unix epoch milliseconds, as a date in the user's time
/// zone and short date format. `None` when Windows cannot convert it.
pub fn local_date(epoch_ms: u64) -> Option<String> {
    use windows_sys::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        Globalization::{DATE_SHORTDATE, GetDateFormatEx},
        System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
    };
    /// 100-nanosecond intervals from 1601 to the Unix epoch.
    const UNIX_EPOCH: u64 = 116_444_736_000_000_000;
    let ticks = epoch_ms.checked_mul(10_000)?.checked_add(UNIX_EPOCH)?;
    let file_time = FILETIME {
        // The low and high halves of the 64-bit tick count.
        #[allow(clippy::cast_possible_truncation)]
        dwLowDateTime: ticks as u32,
        dwHighDateTime: u32::try_from(ticks >> 32).ok()?,
    };
    // SAFETY: Each pointer refers to a live local of the documented type.
    let local = unsafe {
        let mut utc = std::mem::zeroed::<SYSTEMTIME>();
        let mut local = std::mem::zeroed::<SYSTEMTIME>();
        if FileTimeToSystemTime(&file_time, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTime(ptr::null(), &utc, &mut local) == 0
        {
            return None;
        }
        local
    };
    let format = |buffer: *mut u16, length: i32| {
        // SAFETY: `local` is a valid date and `buffer` holds `length` units,
        // or is null with a zero length to ask for the length.
        unsafe {
            GetDateFormatEx(
                ptr::null(),
                DATE_SHORTDATE,
                &local,
                ptr::null(),
                buffer,
                length,
                ptr::null(),
            )
        }
    };
    let length = format(ptr::null_mut(), 0);
    let mut wide = vec![0u16; usize::try_from(length).ok().filter(|&length| length > 0)?];
    let written = usize::try_from(format(wide.as_mut_ptr(), length)).ok()?;
    // The count includes the terminating null.
    wide.truncate(written.checked_sub(1)?);
    String::from_utf16(&wide).ok()
}
