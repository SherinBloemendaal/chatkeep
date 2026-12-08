//! The values in the files of a LevelDB folder, read without opening the database.
//!
//! The page's IndexedDB sorts its keys in Chromium's own order, which the database library
//! does not know, so it refuses the folder. Nothing here needs that order: every value of a
//! file is handed out as it comes, and a file that is cut short or damaged gives what could
//! be read before the damage.

use std::borrow::Cow;

use super::varint;

const LOG_BLOCK: usize = 32_768;
const LOG_HEADER: usize = 7;
const TABLE_FOOTER: usize = 48;
const TABLE_MAGIC: u64 = 0xdb47_7524_8b80_fb57;
/// The most bytes one unpacked block of a table may take.
const MAX_BLOCK: usize = 64 * 1024 * 1024;
/// A packed block cannot grow by more than this factor when unpacked.
const MAX_GROWTH: usize = 64;
/// The byte that says the page packed a stored value.
const PAGE_PACKED: u8 = 2;
/// How far into a stored value its header can start: only a number comes before it.
const PAGE_HEADER_WITHIN: usize = 10;

/// Every value a write-ahead log (`*.log`) puts, oldest first.
pub(super) fn log_values(bytes: &[u8], each: &mut impl FnMut(&[u8])) {
    for record in log_records(bytes) {
        batch_values(&record, each);
    }
}

/// The records of a log. A record that does not fit in what is left of a block goes on in
/// the next ones, so its pieces are put together again.
fn log_records(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut records = Vec::new();
    let mut open: Option<Vec<u8>> = None;
    for block in bytes.chunks(LOG_BLOCK) {
        let mut rest = block;
        while rest.len() >= LOG_HEADER {
            let length = usize::from(u16::from_le_bytes([rest[4], rest[5]]));
            let kind = rest[6];
            let Some(data) = rest.get(LOG_HEADER..LOG_HEADER + length) else {
                // The app is still writing this record.
                open = None;
                break;
            };
            rest = &rest[LOG_HEADER + length..];
            match kind {
                1 => {
                    open = None;
                    records.push(data.to_vec());
                }
                2 => open = Some(data.to_vec()),
                3 => {
                    if let Some(record) = &mut open {
                        record.extend_from_slice(data);
                    }
                }
                4 => {
                    if let Some(mut record) = open.take() {
                        record.extend_from_slice(data);
                        records.push(record);
                    }
                }
                // Space the app set aside and has not written yet.
                _ => {
                    open = None;
                    break;
                }
            }
        }
    }
    records
}

/// The values a write batch puts: 8 bytes sequence, 4 bytes count, then one entry per change.
/// What follows an entry that cannot be read is handed out as one value, so nothing in it is
/// missed.
fn batch_values(record: &[u8], each: &mut impl FnMut(&[u8])) {
    let Some(mut rest) = record.get(12..) else {
        return;
    };
    while let Some((&tag, after)) = rest.split_first() {
        let entry = match tag {
            1 => slice(after).and_then(|(_key, after)| slice(after)),
            0 => slice(after).map(|(_key, after)| (&after[..0], after)),
            _ => None,
        };
        let Some((value, after)) = entry else {
            each(rest);
            return;
        };
        if !value.is_empty() {
            each(value);
        }
        rest = after;
    }
}

/// A length and that many bytes.
fn slice(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let (length, after) = varint(bytes)?;
    let length = usize::try_from(length).ok()?;
    (length <= after.len()).then(|| after.split_at(length))
}

/// Every value of a sorted table (`*.ldb`), in file order.
pub(super) fn table_values(bytes: &[u8], each: &mut impl FnMut(&[u8])) {
    let Some(footer) = bytes
        .len()
        .checked_sub(TABLE_FOOTER)
        .and_then(|start| bytes.get(start..))
    else {
        return;
    };
    if footer[TABLE_FOOTER - 8..] != TABLE_MAGIC.to_le_bytes() {
        return;
    }
    // The footer names two blocks: one this reader has no use for, then the index.
    let Some((_, after)) = handle(footer) else {
        return;
    };
    let Some(((offset, size), _)) = handle(after) else {
        return;
    };
    let Some(index) = block(bytes, offset, size) else {
        return;
    };
    block_values(&index, &mut |entry| {
        if let Some(((offset, size), _)) = handle(entry)
            && let Some(data) = block(bytes, offset, size)
        {
            block_values(&data, each);
        }
    });
}

/// Where a block is in the file: its offset and its size.
fn handle(bytes: &[u8]) -> Option<((u64, u64), &[u8])> {
    let (offset, after) = varint(bytes)?;
    let (size, after) = varint(after)?;
    Some(((offset, size), after))
}

/// The bytes of a block, unpacked. A byte after the block says whether it is packed.
fn block(file: &[u8], offset: u64, size: u64) -> Option<Cow<'_, [u8]>> {
    let start = usize::try_from(offset).ok()?;
    let end = start.checked_add(usize::try_from(size).ok()?)?;
    let raw = file.get(start..end)?;
    match *file.get(end)? {
        0 => Some(Cow::Borrowed(raw)),
        1 => unpack(raw).map(Cow::Owned),
        _ => None,
    }
}

/// Packed bytes, unpacked. Bytes that claim to unpack to more than they can hold are left.
fn unpack(raw: &[u8]) -> Option<Vec<u8>> {
    let length = snap::raw::decompress_len(raw).ok()?;
    if length > MAX_BLOCK || length > raw.len().saturating_mul(MAX_GROWTH) {
        return None;
    }
    snap::raw::Decoder::new().decompress_vec(raw).ok()
}

/// A stored value as the page wrote it. The page packs a large value: a number, the byte
/// `0xff`, the version of its format and the byte [`PAGE_PACKED`] come first, then the value
/// packed. A value that is not packed, or cannot be unpacked, is given as it is.
pub(super) fn page_value(stored: &[u8]) -> Cow<'_, [u8]> {
    stored
        .windows(3)
        .take(PAGE_HEADER_WITHIN)
        .enumerate()
        .filter(|(_, start)| start[0] == 0xff && start[2] == PAGE_PACKED)
        .find_map(|(at, _)| unpack(&stored[at + 3..]))
        .map_or(Cow::Borrowed(stored), Cow::Owned)
}

/// The values of the entries in a block. Each entry is three lengths (the part of the key it
/// shares with the entry before, the rest of the key, the value), the rest of the key and the
/// value. The block ends with a list of offsets and how many there are.
fn block_values(block: &[u8], each: &mut impl FnMut(&[u8])) {
    let Some(count_at) = block.len().checked_sub(4) else {
        return;
    };
    let restarts = u32::from_le_bytes([
        block[count_at],
        block[count_at + 1],
        block[count_at + 2],
        block[count_at + 3],
    ]);
    let Some(end) = usize::try_from(restarts)
        .ok()
        .and_then(|restarts| restarts.checked_mul(4))
        .and_then(|bytes| count_at.checked_sub(bytes))
    else {
        return;
    };
    let mut rest = &block[..end];
    while !rest.is_empty() {
        let entry = varint(rest).and_then(|(_shared, after)| {
            let (key, after) = varint(after)?;
            let (value, after) = varint(after)?;
            let key = usize::try_from(key).ok()?;
            let value = usize::try_from(value).ok()?;
            let after = after.get(key..)?;
            (value <= after.len()).then(|| after.split_at(value))
        });
        let Some((value, after)) = entry else {
            return;
        };
        if !value.is_empty() {
            each(value);
        }
        rest = after;
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub fn put_varint(mut value: u64, out: &mut Vec<u8>) {
        while value >= 0x80 {
            out.push((value as u8) | 0x80);
            value >>= 7;
        }
        out.push(value as u8);
    }

    /// A write batch that puts each of `values` under a key.
    pub fn batch(values: &[&[u8]]) -> Vec<u8> {
        let mut out = vec![0; 8];
        out.extend_from_slice(&(values.len() as u32).to_le_bytes());
        for (index, value) in values.iter().enumerate() {
            let key = format!("key-{index}");
            out.push(1);
            put_varint(key.len() as u64, &mut out);
            out.extend_from_slice(key.as_bytes());
            put_varint(value.len() as u64, &mut out);
            out.extend_from_slice(value);
        }
        out
    }

    /// A log that holds `records`, cut into pieces at the block borders as LevelDB does.
    pub fn log(records: &[Vec<u8>]) -> Vec<u8> {
        let mut out = Vec::new();
        for record in records {
            let mut rest = record.as_slice();
            let mut first = true;
            loop {
                let mut room = LOG_BLOCK - out.len() % LOG_BLOCK;
                if room < LOG_HEADER {
                    out.resize(out.len() + room, 0);
                    room = LOG_BLOCK;
                }
                let take = rest.len().min(room - LOG_HEADER);
                let last = take == rest.len();
                let kind = match (first, last) {
                    (true, true) => 1,
                    (true, false) => 2,
                    (false, false) => 3,
                    (false, true) => 4,
                };
                out.extend_from_slice(&[0; 4]);
                out.extend_from_slice(&(take as u16).to_le_bytes());
                out.push(kind);
                out.extend_from_slice(&rest[..take]);
                rest = &rest[take..];
                first = false;
                if last {
                    break;
                }
            }
        }
        out
    }

    /// A block of a table: one entry per value, then the list of offsets.
    fn table_block(values: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        for (index, value) in values.iter().enumerate() {
            let key = format!("k{index}");
            put_varint(0, &mut out);
            put_varint(key.len() as u64, &mut out);
            put_varint(value.len() as u64, &mut out);
            out.extend_from_slice(key.as_bytes());
            out.extend_from_slice(value);
        }
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        out
    }

    /// A table with one data block per item of `blocks`, each packed or not.
    pub fn table(blocks: &[(&[&[u8]], bool)]) -> Vec<u8> {
        let mut out = Vec::new();
        let add = |out: &mut Vec<u8>, block: Vec<u8>, packed: bool| {
            let body = if packed {
                snap::raw::Encoder::new().compress_vec(&block).unwrap()
            } else {
                block
            };
            let mut handle = Vec::new();
            put_varint(out.len() as u64, &mut handle);
            put_varint(body.len() as u64, &mut handle);
            out.extend_from_slice(&body);
            out.push(u8::from(packed));
            out.extend_from_slice(&[0; 4]);
            handle
        };
        let handles: Vec<Vec<u8>> = blocks
            .iter()
            .map(|(values, packed)| add(&mut out, table_block(values), *packed))
            .collect();
        let entries: Vec<&[u8]> = handles.iter().map(Vec::as_slice).collect();
        let meta = add(&mut out, table_block(&[]), false);
        let index = add(&mut out, table_block(&entries), false);
        let mut footer = [meta, index].concat();
        footer.resize(TABLE_FOOTER - 8, 0);
        footer.extend_from_slice(&TABLE_MAGIC.to_le_bytes());
        out.extend_from_slice(&footer);
        out
    }

    fn collect(read: impl Fn(&mut dyn FnMut(&[u8]))) -> Vec<Vec<u8>> {
        let mut found = Vec::new();
        read(&mut |value| found.push(value.to_vec()));
        found
    }

    #[test]
    fn a_record_split_over_two_blocks_is_put_together() {
        let long: Vec<u8> = (0..40_000u32).map(|index| (index % 251) as u8).collect();
        let bytes = log(&[batch(&[b"first"]), batch(&[&long, b"after"])]);
        assert!(bytes.len() > LOG_BLOCK);
        let found = collect(|each| log_values(&bytes, &mut |value| each(value)));
        assert_eq!(found, vec![b"first".to_vec(), long, b"after".to_vec()]);
    }

    #[test]
    fn a_log_that_is_cut_short_gives_what_came_before() {
        let long = vec![7u8; 40_000];
        let bytes = log(&[batch(&[b"whole"]), batch(&[&long])]);
        let found = collect(|each| log_values(&bytes[..LOG_BLOCK + 100], &mut |value| each(value)));
        assert_eq!(found, vec![b"whole".to_vec()]);
        assert!(collect(|each| log_values(&[1, 2, 3], &mut |value| each(value))).is_empty());
    }

    #[test]
    fn a_table_gives_the_values_of_plain_and_packed_blocks() {
        let repeated = vec![b'x'; 5_000];
        let bytes = table(&[
            (&[b"one".as_slice(), b"two".as_slice()], false),
            (&[repeated.as_slice(), b"three".as_slice()], true),
        ]);
        let found = collect(|each| table_values(&bytes, &mut |value| each(value)));
        assert_eq!(
            found,
            vec![
                b"one".to_vec(),
                b"two".to_vec(),
                repeated,
                b"three".to_vec()
            ]
        );
    }

    /// A stored value the page packed, with the number that comes before it in the database.
    pub fn packed(value: &[u8], number: Option<u64>) -> Vec<u8> {
        let mut out = Vec::new();
        if let Some(number) = number {
            put_varint(number, &mut out);
        }
        out.extend_from_slice(&[0xff, 0x11, PAGE_PACKED]);
        out.extend_from_slice(&snap::raw::Encoder::new().compress_vec(value).unwrap());
        out
    }

    #[test]
    fn a_value_the_page_packed_is_unpacked() {
        let value: Vec<u8> = b"account account account ".repeat(50);
        assert_eq!(page_value(&packed(&value, Some(3))).as_ref(), value);
        assert_eq!(page_value(&packed(&value, Some(70_000))).as_ref(), value);
        assert_eq!(page_value(&packed(&value, None)).as_ref(), value);
    }

    #[test]
    fn a_value_that_is_not_packed_or_is_damaged_is_given_as_it_is() {
        let plain = [0xff, 0x11, 0xff, 0x0f, b'o'];
        assert_eq!(page_value(&plain).as_ref(), plain);
        assert_eq!(page_value(&[]).as_ref(), [0u8; 0]);
        let value: Vec<u8> = b"account account account ".repeat(50);
        let whole = packed(&value, Some(3));
        for cut in 0..whole.len() {
            assert_eq!(page_value(&whole[..cut]).as_ref(), &whole[..cut]);
        }
    }

    #[test]
    fn a_damaged_table_gives_nothing_and_does_not_panic() {
        let bytes = table(&[(&[b"one".as_slice()], true)]);
        for cut in 0..bytes.len() {
            table_values(&bytes[..cut], &mut |_| {});
        }
        let mut wrong = bytes.clone();
        let last = wrong.len() - 1;
        wrong[last] ^= 0xff;
        assert!(collect(|each| table_values(&wrong, &mut |value| each(value))).is_empty());
        // A block that claims to unpack to far more than it can hold is not unpacked.
        let mut huge = Vec::new();
        put_varint(u64::from(u32::MAX), &mut huge);
        let mut file = huge.clone();
        file.push(1);
        assert!(block(&file, 0, huge.len() as u64).is_none());
    }
}
