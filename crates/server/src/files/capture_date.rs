use std::{fs::File, os::unix::fs::FileExt};

use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime};

pub(super) const EXTENSIONS: &[&str] = &[
    "avi", "avif", "heic", "heif", "jpeg", "jpg", "jxl", "m4v", "mkv", "mov", "mp4", "png", "tif",
    "tiff", "webm", "webp",
];

const MAX_READS: usize = 2_048;
const MAX_STRING: usize = 128;
const QUICKTIME_EPOCH: i64 = 2_082_844_800;
const EBML_EPOCH: i64 = 978_307_200;

/// Reads only container headers and capture-date fields, with a fixed record budget. File
/// paths, authorization, and source revision checks are handled by the indexer.
pub(super) fn capture_date(file: &mut File, extension: &str) -> Option<String> {
    let source = Region::new(file.metadata().ok()?.len());
    let mut reader = Reader {
        file,
        reads_left: MAX_READS,
    };
    let date = match extension {
        "jpeg" | "jpg" => jpeg(&mut reader, source),
        "tif" | "tiff" => exif(&mut reader, source),
        "png" => png(&mut reader, source),
        "webp" => webp(&mut reader, source),
        "avi" => avi(&mut reader, source),
        "heic" | "heif" | "avif" => heif(&mut reader, source),
        "jxl" => jxl(&mut reader, source),
        "m4v" | "mov" | "mp4" => movie(&mut reader, source),
        "mkv" | "webm" => matroska(&mut reader, source),
        _ => None,
    }?;
    (1..=9999)
        .contains(&date.year())
        .then(|| format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day()))
}

#[derive(Clone, Copy)]
struct Region {
    start: u64,
    end: u64,
}

impl Region {
    fn new(end: u64) -> Self {
        Self { start: 0, end }
    }

    fn len(self) -> u64 {
        self.end - self.start
    }

    fn slice(self, offset: u64, length: u64) -> Option<Self> {
        let start = self.start.checked_add(offset)?;
        let end = start.checked_add(length)?;
        (end <= self.end).then_some(Self { start, end })
    }

    fn tail(self, offset: u64) -> Option<Self> {
        self.slice(offset, self.len().checked_sub(offset)?)
    }
}

struct Reader<'a> {
    file: &'a File,
    reads_left: usize,
}

impl Reader<'_> {
    fn read(&mut self, source: Region, offset: u64, out: &mut [u8]) -> Option<()> {
        self.reads_left = self.reads_left.checked_sub(1)?;
        let address = source.slice(offset, out.len() as u64)?;
        self.file.read_exact_at(out, address.start).ok()
    }

    fn bytes<const N: usize>(&mut self, source: Region, offset: u64) -> Option<[u8; N]> {
        let mut bytes = [0; N];
        self.read(source, offset, &mut bytes)?;
        Some(bytes)
    }

    fn uint(&mut self, source: Region, offset: u64, width: u8) -> Option<u64> {
        let mut bytes = [0; 8];
        if width != 0 {
            self.read(
                source,
                offset,
                bytes.get_mut(8usize.checked_sub(width.into())?..)?,
            )?;
        }
        Some(u64::from_be_bytes(bytes))
    }

    fn string_date(&mut self, source: Region) -> Option<NaiveDate> {
        let length = usize::try_from(source.len()).ok()?;
        let mut buffer = [0; MAX_STRING];
        let value = buffer.get_mut(..length)?;
        self.read(source, 0, value)?;
        let text = std::str::from_utf8(value)
            .ok()?
            .trim_end_matches('\0')
            .trim();
        calendar_date(text)
    }
}

fn calendar_date(text: &str) -> Option<NaiveDate> {
    match text.as_bytes() {
        // QuickTime creation metadata may include a time and offset. The stored calendar
        // date is already in the capture time zone, so do not convert it to UTC.
        [_, _, _, _, b'-', _, _, b'-', _, _] => NaiveDate::parse_from_str(text, "%Y-%m-%d").ok(),
        [_, _, _, _, b'-', _, _, b'-', _, _, b'T' | b't' | b' ', ..] => {
            DateTime::parse_from_rfc3339(text)
                .ok()
                .or_else(|| {
                    let time = text.replace(['T', 't'], " ");
                    DateTime::parse_from_str(&time, "%Y-%m-%d %H:%M:%S%.f%z").ok()
                })
                .map(|timestamp| timestamp.date_naive())
                .or_else(|| {
                    let time = text.replace(['T', 't'], " ");
                    NaiveDateTime::parse_from_str(&time, "%Y-%m-%d %H:%M:%S%.f")
                        .ok()
                        .map(|timestamp| timestamp.date())
                })
        }
        _ => None,
    }
}

#[derive(Clone, Copy)]
enum Endian {
    Little,
    Big,
}

impl Endian {
    fn u16(self, bytes: [u8; 2]) -> u16 {
        match self {
            Self::Little => u16::from_le_bytes(bytes),
            Self::Big => u16::from_be_bytes(bytes),
        }
    }

    fn u32(self, bytes: [u8; 4]) -> u32 {
        match self {
            Self::Little => u32::from_le_bytes(bytes),
            Self::Big => u32::from_be_bytes(bytes),
        }
    }
}

fn exif(reader: &mut Reader<'_>, source: Region) -> Option<NaiveDate> {
    let [a, b, magic1, magic2, offset @ ..] = reader.bytes::<8>(source, 0)?;
    let order = match [a, b, magic1, magic2] {
        [b'I', b'I', 42, 0] => Endian::Little,
        [b'M', b'M', 0, 42] => Endian::Big,
        _ => return None,
    };
    let main_ifd = order.u32(offset).into();
    let mut exif_ifd = None;
    for directory in 0..2 {
        let address = if directory == 0 { main_ifd } else { exif_ifd? };
        let count = order.u16(reader.bytes(source, address)?);
        for index in 0..u64::from(count) {
            let [tag1, tag2, kind1, kind2, n1, n2, n3, n4, data @ ..] =
                reader.bytes::<12>(source, address + 2 + 12 * index)?;
            let tag = order.u16([tag1, tag2]);
            let kind = order.u16([kind1, kind2]);
            let length = order.u32([n1, n2, n3, n4]);
            let data = u64::from(order.u32(data));
            match (tag, kind, length) {
                (0x8769, 4, 1) if directory == 0 => exif_ifd = Some(data),
                (0x9003, 2, 19 | 20) => {
                    let bytes = reader.bytes::<19>(source, data)?;
                    let value = std::str::from_utf8(&bytes).ok()?;
                    return NaiveDateTime::parse_from_str(value, "%Y:%m:%d %H:%M:%S")
                        .ok()
                        .map(|timestamp| timestamp.date());
                }
                _ => {}
            }
        }
    }
    None
}

fn jpeg(reader: &mut Reader<'_>, source: Region) -> Option<NaiveDate> {
    if reader.bytes::<2>(source, 0)? != [0xff, 0xd8] {
        return None;
    }
    let mut offset = 2;
    loop {
        let [prefix, marker] = reader.bytes(source, offset)?;
        if prefix != 0xff {
            return None;
        }
        match marker {
            0xff => offset += 1,
            0x01 => offset += 2,
            0x00 | 0xd8..=0xda => return None,
            _ => {
                let length = u64::from(u16::from_be_bytes(reader.bytes(source, offset + 2)?));
                let payload = source.slice(offset + 4, length.checked_sub(2)?)?;
                if marker == 0xe1
                    && reader.bytes::<6>(payload, 0) == Some(*b"Exif\0\0")
                    && let Some(date) = exif(reader, payload.tail(6)?)
                {
                    return Some(date);
                }
                offset += 2 + length;
            }
        }
    }
}

fn png(reader: &mut Reader<'_>, source: Region) -> Option<NaiveDate> {
    if reader.bytes::<8>(source, 0)? != *b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let mut offset = 8;
    loop {
        let [n1, n2, n3, n4, kind @ ..] = reader.bytes::<8>(source, offset)?;
        let length = u64::from(u32::from_be_bytes([n1, n2, n3, n4]));
        let payload = source.slice(offset + 8, length)?;
        match &kind {
            b"eXIf" => return exif(reader, payload),
            b"IEND" => return None,
            _ => offset = payload.end.checked_add(4)?,
        }
    }
}

fn riff(reader: &mut Reader<'_>, source: Region, format: [u8; 4]) -> Option<Region> {
    let [r, i, f1, f2, n1, n2, n3, n4, kind @ ..] = reader.bytes::<12>(source, 0)?;
    if [r, i, f1, f2] != *b"RIFF" || kind != format {
        return None;
    }
    let length = u64::from(u32::from_le_bytes([n1, n2, n3, n4]));
    source.slice(12, length.checked_sub(4)?)
}

fn riff_chunk(reader: &mut Reader<'_>, rest: &mut Region) -> Option<([u8; 4], Region)> {
    let [a, b, c, d, length @ ..] = reader.bytes::<8>(*rest, 0)?;
    let length = u64::from(u32::from_le_bytes(length));
    let payload = rest.slice(8, length)?;
    *rest = rest.tail(8 + length + length % 2)?;
    Some(([a, b, c, d], payload))
}

fn webp(reader: &mut Reader<'_>, source: Region) -> Option<NaiveDate> {
    let mut chunks = riff(reader, source, *b"WEBP")?;
    while let Some((kind, payload)) = riff_chunk(reader, &mut chunks) {
        if &kind == b"EXIF" {
            let tiff = if reader.bytes::<6>(payload, 0) == Some(*b"Exif\0\0") {
                payload.tail(6)?
            } else {
                payload
            };
            return exif(reader, tiff);
        }
    }
    None
}

fn avi(reader: &mut Reader<'_>, source: Region) -> Option<NaiveDate> {
    let mut chunks = riff(reader, source, *b"AVI ")?;
    while let Some((kind, payload)) = riff_chunk(reader, &mut chunks) {
        if &kind == b"LIST" && reader.bytes::<4>(payload, 0) == Some(*b"INFO") {
            let mut list = payload.tail(4)?;
            while let Some((kind, value)) = riff_chunk(reader, &mut list) {
                if &kind == b"ICRD"
                    && let Some(date) = reader.string_date(value)
                {
                    return Some(date);
                }
            }
        }
    }
    None
}

fn box_atom(reader: &mut Reader<'_>, rest: &mut Region) -> Option<([u8; 4], Region)> {
    let [n1, n2, n3, n4, kind @ ..] = reader.bytes::<8>(*rest, 0)?;
    let (length, header) = match u32::from_be_bytes([n1, n2, n3, n4]) {
        0 => (rest.len(), 8),
        1 => (u64::from_be_bytes(reader.bytes(*rest, 8)?), 16),
        length => (length.into(), 8),
    };
    let payload = rest.slice(0, length)?.tail(header)?;
    *rest = rest.tail(length)?;
    Some((kind, payload))
}

fn movie(reader: &mut Reader<'_>, mut source: Region) -> Option<NaiveDate> {
    while let Some((kind, mut payload)) = box_atom(reader, &mut source) {
        if &kind != b"moov" {
            continue;
        }
        let mut creation = None;
        let mut legacy_date = None;
        while let Some((kind, data)) = box_atom(reader, &mut payload) {
            match &kind {
                b"mvhd" => creation = movie_header_date(reader, data),
                b"meta" => {
                    if let Some(date) = movie_metadata_date(reader, data) {
                        return Some(date);
                    }
                }
                b"udta" => {
                    if let Some(date) = movie_user_date(reader, data) {
                        legacy_date = Some(date);
                    }
                }
                _ => {}
            }
        }
        return legacy_date.or(creation);
    }
    None
}

fn movie_header_date(reader: &mut Reader<'_>, data: Region) -> Option<NaiveDate> {
    let [version] = reader.bytes(data, 0)?;
    let raw = match version {
        0 => {
            let seconds = u32::from_be_bytes(reader.bytes(data, 4)?);
            if seconds == u32::MAX {
                return None;
            }
            i64::from(seconds)
        }
        1 => i64::try_from(u64::from_be_bytes(reader.bytes(data, 4)?)).ok()?,
        _ => return None,
    };
    if raw == 0 {
        return None;
    }
    DateTime::from_timestamp(raw.checked_sub(QUICKTIME_EPOCH)?, 0).map(|time| time.date_naive())
}

fn movie_user_date(reader: &mut Reader<'_>, mut data: Region) -> Option<NaiveDate> {
    let mut date = None;
    while let Some((kind, payload)) = box_atom(reader, &mut data) {
        match &kind {
            b"meta" => {
                if let Some(tag) = movie_metadata_date(reader, payload) {
                    return Some(tag);
                }
            }
            b"\xa9day" => {
                let length = u16::from_be_bytes(reader.bytes(payload, 0)?);
                if let Some(value) = payload.slice(4, length.into()) {
                    date = reader.string_date(value);
                }
            }
            _ => {}
        }
    }
    date
}

fn movie_metadata_date(reader: &mut Reader<'_>, meta: Region) -> Option<NaiveDate> {
    // ISO base media includes a FullBox header. Older QuickTime files begin
    // directly with the child atoms.
    let mut meta = if reader.bytes::<4>(meta, 0)? == [0; 4] {
        meta.tail(4)?
    } else {
        meta
    };
    let mut key = None;
    let mut items = None;
    while let Some((kind, payload)) = box_atom(reader, &mut meta) {
        match &kind {
            b"keys" => key = creation_key(reader, payload),
            b"ilst" => items = Some(payload),
            _ => {}
        }
    }
    let mut items = items?;
    let mut legacy = None;
    while let Some((kind, payload)) = box_atom(reader, &mut items) {
        if key == Some(u32::from_be_bytes(kind)) {
            if let Some(date) = movie_item_date(reader, payload) {
                return Some(date);
            }
        } else if &kind == b"\xa9day" {
            legacy = movie_item_date(reader, payload);
        }
    }
    legacy
}

fn creation_key(reader: &mut Reader<'_>, keys: Region) -> Option<u32> {
    const KEY: &[u8; 32] = b"com.apple.quicktime.creationdate";
    let count = u32::from_be_bytes(reader.bytes(keys, 4)?);
    let mut keys = keys.tail(8)?;
    for index in 1..=count {
        let (namespace, value) = box_atom(reader, &mut keys)?;
        if &namespace == b"mdta"
            && value.len() == KEY.len() as u64
            && reader.bytes::<{ KEY.len() }>(value, 0)? == *KEY
        {
            return Some(index);
        }
    }
    None
}

fn movie_item_date(reader: &mut Reader<'_>, mut item: Region) -> Option<NaiveDate> {
    while let Some((kind, value)) = box_atom(reader, &mut item) {
        if &kind == b"data"
            && reader.bytes::<4>(value, 0)? == [0, 0, 0, 1]
            && let Some(date) = reader.string_date(value.tail(8)?)
        {
            return Some(date);
        }
    }
    None
}

fn matroska(reader: &mut Reader<'_>, mut source: Region) -> Option<NaiveDate> {
    if reader.bytes::<4>(source, 0)? != [0x1a, 0x45, 0xdf, 0xa3] {
        return None;
    }
    while let Some((id, mut segment)) = ebml_element(reader, &mut source, Some(0x1853_8067)) {
        if id != 0x1853_8067 {
            continue;
        }
        let mut creation = None;
        while let Some((id, data)) = ebml_element(reader, &mut segment, None) {
            match id {
                0x1549_a966 => creation = matroska_segment_date(reader, data),
                0x1254_c367 => {
                    if let Some(recorded) = matroska_recording_date(reader, data) {
                        return Some(recorded);
                    }
                }
                _ => {}
            }
        }
        return creation;
    }
    None
}

fn matroska_segment_date(reader: &mut Reader<'_>, mut info: Region) -> Option<NaiveDate> {
    while let Some((id, value)) = ebml_element(reader, &mut info, None) {
        if id == 0x4461 && value.len() == 8 {
            let nanos = i64::from_be_bytes(reader.bytes(value, 0)?);
            return DateTime::from_timestamp(
                EBML_EPOCH.checked_add(nanos.div_euclid(1_000_000_000))?,
                0,
            )
            .map(|time| time.date_naive());
        }
    }
    None
}

fn matroska_recording_date(reader: &mut Reader<'_>, mut tags: Region) -> Option<NaiveDate> {
    const RECORDED: &[u8; 13] = b"DATE_RECORDED";
    while let Some((id, mut tag)) = ebml_element(reader, &mut tags, None) {
        if id != 0x7373 {
            continue;
        }
        while let Some((id, mut fields)) = ebml_element(reader, &mut tag, None) {
            if id != 0x67c8 {
                continue;
            }
            let mut recorded = false;
            let mut value = None;
            while let Some((id, payload)) = ebml_element(reader, &mut fields, None) {
                match id {
                    0x45a3 => {
                        recorded = payload.len() == RECORDED.len() as u64
                            && reader.bytes::<{ RECORDED.len() }>(payload, 0)? == *RECORDED;
                    }
                    0x4487 => value = Some(payload),
                    _ => {}
                }
            }
            if recorded && let Some(date) = value.and_then(|payload| reader.string_date(payload)) {
                return Some(date);
            }
        }
    }
    None
}

fn ebml_element(
    reader: &mut Reader<'_>,
    rest: &mut Region,
    unknown_length_id: Option<u64>,
) -> Option<(u64, Region)> {
    let (id, id_bytes) = ebml_integer(reader, *rest, 0, false)?;
    let (length, length_bytes) = ebml_integer(reader, *rest, u64::from(id_bytes), true)?;
    let header = u64::from(id_bytes + length_bytes);
    let unknown = length == (1 << (7 * length_bytes)) - 1;
    let body = if unknown && unknown_length_id == Some(id) {
        rest.tail(header)?
    } else if unknown {
        return None;
    } else {
        rest.slice(header, length)?
    };
    rest.start = body.end;
    Some((id, body))
}

fn ebml_integer(
    reader: &mut Reader<'_>,
    source: Region,
    offset: u64,
    size: bool,
) -> Option<(u64, u8)> {
    let [first] = reader.bytes(source, offset)?;
    let width = first.leading_zeros() as u8 + 1;
    if width > if size { 8 } else { 4 } {
        return None;
    }
    let raw = reader.uint(source, offset, width)?;
    let value = if size {
        raw & ((1 << (width * 7)) - 1)
    } else {
        raw
    };
    Some((value, width))
}

fn exif_item(reader: &mut Reader<'_>, source: Region) -> Option<NaiveDate> {
    let offset = u64::from(u32::from_be_bytes(reader.bytes(source, 0)?));
    exif(reader, source.tail(4 + offset)?)
}

fn jxl(reader: &mut Reader<'_>, mut source: Region) -> Option<NaiveDate> {
    if reader.bytes::<12>(source, 0)? != *b"\x00\x00\x00\x0cJXL \r\n\x87\n" {
        return None;
    }
    while let Some((kind, value)) = box_atom(reader, &mut source) {
        if &kind == b"Exif" {
            return exif_item(reader, value);
        }
    }
    None
}

fn heif(reader: &mut Reader<'_>, mut source: Region) -> Option<NaiveDate> {
    let whole_file = source;
    while let Some((kind, value)) = box_atom(reader, &mut source) {
        if &kind != b"meta" {
            continue;
        }
        let mut meta = value.tail(4)?;
        let mut info = None;
        let mut location = None;
        let mut item_data = None;
        let mut primary = None;
        let mut references = None;
        while let Some((kind, payload)) = box_atom(reader, &mut meta) {
            match &kind {
                b"iinf" => info = Some(payload),
                b"iloc" => location = Some(payload),
                b"idat" => item_data = Some(payload),
                b"pitm" => primary = primary_item(reader, payload),
                b"iref" => references = Some(payload),
                _ => {}
            }
        }
        let item = heif_exif_id(reader, info?, primary.zip(references))?;
        let data = heif_location(reader, location?, item, whole_file, item_data)?;
        return exif_item(reader, data);
    }
    None
}

fn primary_item(reader: &mut Reader<'_>, atom: Region) -> Option<u64> {
    let [version] = reader.bytes(atom, 0)?;
    let width = match version {
        0 => 2,
        1 => 4,
        _ => return None,
    };
    reader.uint(atom, 4, width)
}

fn heif_exif_id(
    reader: &mut Reader<'_>,
    info: Region,
    references: Option<(u64, Region)>,
) -> Option<u64> {
    let [version] = reader.bytes(info, 0)?;
    let width = if version == 0 { 2 } else { 4 };
    let count = reader.uint(info, 4, width)?;
    let mut info = info.tail(4 + u64::from(width))?;
    let referenced = references.and_then(|(primary, atom)| exif_relations(reader, primary, atom));
    let mut candidate = None;
    let mut count_exif = 0;
    for _ in 0..count {
        let (kind, entry) = box_atom(reader, &mut info)?;
        if &kind != b"infe" {
            continue;
        }
        let [version] = reader.bytes(entry, 0)?;
        let width = match version {
            2 => 2,
            3 => 4,
            _ => continue,
        };
        let kind_offset = 6 + u64::from(width);
        if reader.bytes::<4>(entry, kind_offset)? != *b"Exif" {
            continue;
        }
        let item = reader.uint(entry, 4, width)?;
        if referenced.as_ref().is_some_and(|ids| ids.contains(&item)) {
            return Some(item);
        }
        candidate = Some(item);
        count_exif += 1;
    }
    if count_exif == 1 { candidate } else { None }
}

fn exif_relations(reader: &mut Reader<'_>, primary: u64, atom: Region) -> Option<Vec<u64>> {
    let [version] = reader.bytes(atom, 0)?;
    let width = match version {
        0 => 2,
        1 => 4,
        _ => return None,
    };
    let mut atom = atom.tail(4)?;
    let mut from = Vec::new();
    while let Some((kind, entry)) = box_atom(reader, &mut atom) {
        // A content descriptor links a metadata item to the image it describes.
        if &kind != b"cdsc" {
            continue;
        }
        let mut fields = entry;
        let item = consume_uint(reader, &mut fields, width)?;
        let count = consume_uint(reader, &mut fields, 2)?;
        for _ in 0..count {
            if consume_uint(reader, &mut fields, width)? == primary {
                from.push(item);
                break;
            }
        }
    }
    Some(from)
}

fn heif_location(
    reader: &mut Reader<'_>,
    location: Region,
    item: u64,
    whole_file: Region,
    item_data: Option<Region>,
) -> Option<Region> {
    let [version] = reader.bytes(location, 0)?;
    if version > 2 {
        return None;
    }
    let [offset_and_length, base_and_index] = reader.bytes(location, 4)?;
    let offset_width = offset_and_length >> 4;
    let length_width = offset_and_length & 0x0f;
    let base_width = base_and_index >> 4;
    let index_width = if version == 0 {
        0
    } else {
        base_and_index & 0x0f
    };
    // Size fields are byte widths for unsigned integers.
    if [offset_width, length_width, base_width, index_width]
        .into_iter()
        .any(|width| width > 8)
    {
        return None;
    }

    let id_width = if version < 2 { 2 } else { 4 };
    let mut fields = location.tail(6)?;
    let count = consume_uint(reader, &mut fields, id_width)?;
    for _ in 0..count {
        let id = consume_uint(reader, &mut fields, id_width)?;
        let method = if version == 0 {
            0
        } else {
            consume_uint(reader, &mut fields, 2)? & 0x0f
        };
        let data_reference = consume_uint(reader, &mut fields, 2)?;
        let base = consume_uint(reader, &mut fields, base_width)?;
        let extent_count = consume_uint(reader, &mut fields, 2)?;
        if id != item {
            fields =
                fields.tail(extent_count * u64::from(index_width + offset_width + length_width))?;
            continue;
        }
        if data_reference != 0 || extent_count != 1 {
            // External references and non-contiguous metadata are not needed to read the
            // common in-file Exif item. Never open another file from metadata.
            return None;
        }
        fields = fields.tail(index_width.into())?;
        let offset = base.checked_add(consume_uint(reader, &mut fields, offset_width)?)?;
        let length = consume_uint(reader, &mut fields, length_width)?;
        let target = match method {
            0 => whole_file,
            1 => item_data?,
            _ => return None,
        };
        return target.slice(offset, length);
    }
    None
}

fn consume_uint(reader: &mut Reader<'_>, source: &mut Region, width: u8) -> Option<u64> {
    let value = reader.uint(*source, 0, width)?;
    *source = source.tail(width.into())?;
    Some(value)
}

#[cfg(test)]
mod tests {
    use std::io::{Seek, SeekFrom, Write};

    use super::*;

    fn extract(bytes: &[u8], extension: &str) -> Option<String> {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(bytes).unwrap();
        capture_date(&mut file, extension)
    }

    fn tiff(date: &[u8; 20]) -> Vec<u8> {
        let mut bytes = b"II\x2a\x00\x08\x00\x00\x00".to_vec();
        // IFD0 has the pointer to a separate Exif IFD, then DateTimeOriginal.
        bytes.extend(b"\x01\x00\x69\x87\x04\x00\x01\x00\x00\x00\x1a\x00\x00\x00\x00\x00\x00\x00");
        bytes.extend(b"\x01\x00\x03\x90\x02\x00\x14\x00\x00\x00\x2c\x00\x00\x00\x00\x00\x00\x00");
        bytes.extend(date);
        bytes
    }

    fn atom(kind: &[u8; 4], bytes: &[u8]) -> Vec<u8> {
        let mut result = ((bytes.len() + 8) as u32).to_be_bytes().to_vec();
        result.extend(kind);
        result.extend(bytes);
        result
    }

    fn riff_box(kind: &[u8; 4], bytes: &[u8]) -> Vec<u8> {
        let mut result = kind.to_vec();
        result.extend((bytes.len() as u32).to_le_bytes());
        result.extend(bytes);
        if bytes.len() % 2 == 1 {
            result.push(0);
        }
        result
    }

    fn ebml(id: &[u8], bytes: &[u8]) -> Vec<u8> {
        assert!(bytes.len() < 127);
        [id, &[0x80 | bytes.len() as u8], bytes].concat()
    }

    #[test]
    fn reads_exif_original_day_from_image_containers() {
        let exif = tiff(b"2024:02:29 23:59:58\0");
        let mut jpeg = b"\xff\xd8\xff\xe1".to_vec();
        jpeg.extend(((exif.len() + 8) as u16).to_be_bytes());
        jpeg.extend(b"Exif\0\0");
        jpeg.extend(&exif);
        jpeg.extend([0xff, 0xd9]);

        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend((exif.len() as u32).to_be_bytes());
        png.extend(b"eXIf");
        png.extend(&exif);
        png.extend([0; 4]);

        let webp = riff_box(
            b"RIFF",
            &[b"WEBP", riff_box(b"EXIF", &exif).as_slice()].concat(),
        );
        let prefixed_exif = [vec![0, 0, 0, 6], b"Exif\0\0".to_vec(), exif.clone()].concat();
        let jxl = [atom(b"JXL ", b"\r\n\x87\n"), atom(b"Exif", &prefixed_exif)].concat();

        for (extension, file) in [
            ("jpeg", jpeg),
            ("tiff", exif),
            ("png", png),
            ("webp", webp),
            ("jxl", jxl),
        ] {
            assert_eq!(extract(&file, extension).as_deref(), Some("2024-02-29"));
        }
    }

    #[test]
    fn rejects_missing_invalid_and_out_of_bounds_exif() {
        let invalid = tiff(b"2023:02:29 23:59:58\0");
        assert_eq!(extract(&invalid, "tif"), None);
        let mut changed = tiff(b"2024:02:29 23:59:58\0");
        changed[26 + 2..26 + 4].copy_from_slice(&0x0132u16.to_le_bytes()); // TIFF modification time
        assert_eq!(extract(&changed, "tif"), None);
        let mut out_of_bounds = tiff(b"2024:02:29 23:59:58\0");
        out_of_bounds[26 + 10..26 + 14].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(extract(&out_of_bounds, "tif"), None);
        assert_eq!(extract(&[0xff, 0xd8, 0xff, 0xe1, 0xff, 0xff], "jpg"), None);
        assert_eq!(extract(b"II\x2a\x00", "tiff"), None);
    }

    fn movie_dates(tag: &str) -> Vec<u8> {
        let seconds = (QUICKTIME_EPOCH + 1_704_067_200) as u32; // 2024-01-01 UTC
        let header = atom(
            b"mvhd",
            &[&[0; 4], seconds.to_be_bytes().as_slice()].concat(),
        );
        let key = atom(b"mdta", b"com.apple.quicktime.creationdate");
        let keys = atom(
            b"keys",
            &[&[0, 0, 0, 0, 0, 0, 0, 1], key.as_slice()].concat(),
        );
        let data = atom(
            b"data",
            &[&[0, 0, 0, 1, 0, 0, 0, 0], tag.as_bytes()].concat(),
        );
        let items = atom(b"ilst", &atom(&1u32.to_be_bytes(), &data));
        let meta = atom(b"meta", &[vec![0; 4], keys, items].concat());
        atom(b"moov", &[header, meta].concat())
    }

    #[test]
    fn prefers_capture_zone_date_to_movie_header_and_skips_media_bytes() {
        let mut file = tempfile::tempfile().unwrap();
        let media_size: u64 = 128 * 1024 * 1024;
        file.write_all(&[0, 0, 0, 1, b'm', b'd', b'a', b't'])
            .unwrap();
        file.write_all(&media_size.to_be_bytes()).unwrap();
        file.seek(SeekFrom::Start(media_size)).unwrap();
        file.write_all(&movie_dates("2023-12-31T23:11:12-0100"))
            .unwrap();
        assert_eq!(
            capture_date(&mut file, "mov").as_deref(),
            Some("2023-12-31")
        );
        assert_eq!(
            extract(&movie_dates("2023-12-31T23:11:12 bad-value"), "mp4").as_deref(),
            Some("2024-01-01")
        );
        assert_eq!(
            extract(&atom(b"moov", &atom(b"mvhd", &[0; 8])), "mp4"),
            None
        );
    }

    #[test]
    fn reads_the_camera_exif_item_linked_to_the_primary_heif_image() {
        let image_id = 1u16.to_be_bytes();
        let thumbnail_id = 2u16.to_be_bytes();
        let th_exif = [vec![0; 4], tiff(b"2025:07:04 12:45:15\0")].concat();
        let photo_exif = [vec![0; 4], tiff(b"2021:07:04 12:45:15\0")].concat();
        let info = |id: u16| {
            atom(
                b"infe",
                &[&[2, 0, 0, 0], id.to_be_bytes().as_slice(), b"\0\0Exif\0"].concat(),
            )
        };
        let iinf = atom(
            b"iinf",
            &[vec![0, 0, 0, 0, 0, 2], info(3), info(4)].concat(),
        );
        let idat = atom(
            b"idat",
            &[th_exif.as_slice(), photo_exif.as_slice()].concat(),
        );
        let iloc_entry = |id: u16, offset: usize, length: usize| {
            [
                id.to_be_bytes().as_slice(),
                &[0, 1, 0, 0, 0, 1], // method 1, local data reference, one extent
                (offset as u32).to_be_bytes().as_slice(),
                (length as u32).to_be_bytes().as_slice(),
            ]
            .concat()
        };
        let iloc = atom(
            b"iloc",
            &[
                vec![1, 0, 0, 0, 0x44, 0, 0, 2],
                iloc_entry(3, 0, th_exif.len()),
                iloc_entry(4, th_exif.len(), photo_exif.len()),
            ]
            .concat(),
        );
        let pitm = atom(b"pitm", &[&[0; 4], image_id.as_slice()].concat());
        let iref = atom(
            b"iref",
            &[
                vec![0; 4],
                atom(b"cdsc", &[&[0, 3, 0, 1], thumbnail_id.as_slice()].concat()),
                atom(b"cdsc", &[&[0, 4, 0, 1], image_id.as_slice()].concat()),
            ]
            .concat(),
        );
        let heic = atom(
            b"meta",
            &[vec![0; 4], iinf, idat, iloc, pitm, iref].concat(),
        );
        assert_eq!(extract(&heic, "heic").as_deref(), Some("2021-07-04"));
    }

    #[test]
    fn supports_matroska_date_and_avi_creation_metadata() {
        let info = ebml(
            &[0x15, 0x49, 0xa9, 0x66],
            &ebml(&[0x44, 0x61], &(-100_i64).to_be_bytes()),
        );
        let webm = [
            b"\x1a\x45\xdf\xa3\x80\x18\x53\x80\x67\xff".as_slice(),
            &info,
        ]
        .concat();
        assert_eq!(extract(&webm, "webm").as_deref(), Some("2000-12-31"));
        let fields = [
            ebml(&[0x45, 0xa3], b"DATE_RECORDED"),
            ebml(&[0x44, 0x87], b"1999-02-13 12:34:56.123"),
        ]
        .concat();
        let tags = ebml(
            &[0x12, 0x54, 0xc3, 0x67],
            &ebml(&[0x73, 0x73], &ebml(&[0x67, 0xc8], &fields)),
        );
        assert_eq!(
            extract(&[webm, tags].concat(), "mkv").as_deref(),
            Some("1999-02-13")
        );

        let info = riff_box(
            b"LIST",
            &[b"INFO", riff_box(b"ICRD", b"1984-05-06\0").as_slice()].concat(),
        );
        let avi = riff_box(b"RIFF", &[b"AVI ", info.as_slice()].concat());
        assert_eq!(extract(&avi, "avi").as_deref(), Some("1984-05-06"));
    }
}
