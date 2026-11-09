//! Ogg demuxing (RFC 3533): the packets of each logical stream, in order.

/// A logical stream: its serial number and packets. `granules[i]` is the granule position of
/// the page packet `i` ends on when it is the last packet ending there, else -1.
#[derive(Default)]
pub struct Stream {
    pub serial: u32,
    pub packets: Vec<Vec<u8>>,
    pub granules: Vec<i64>,
    /// A packet started on an earlier page and not yet ended.
    partial: Option<Vec<u8>>,
    /// The sequence number the stream's next page should have.
    next_page: u32,
}

/// The Ogg CRC-32 (polynomial 0x04c11db7, not reflected) by byte value.
const CRC: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = (i as u32) << 24;
        let mut k = 0;
        while k < 8 {
            c = if c & 0x8000_0000 != 0 {
                (c << 1) ^ 0x04c1_1db7
            } else {
                c << 1
            };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

/// The page's checksum, computed with its checksum field as zeros.
fn crc(page: &[u8]) -> u32 {
    page.iter().enumerate().fold(0, |c, (i, &b)| {
        let b = if (22..26).contains(&i) { 0 } else { b };
        (c << 8) ^ CRC[((c >> 24) as u8 ^ b) as usize]
    })
}

/// Splits `bytes` into logical streams in order of their first page. A page that is cut short
/// or fails its checksum is skipped (reading resumes at the next capture pattern), and a packet
/// that spans a missing page is dropped.
pub fn demux(bytes: &[u8]) -> Vec<Stream> {
    let mut streams: Vec<Stream> = Vec::new();
    let mut at = 0;
    while let Some(off) = bytes
        .get(at..)
        .and_then(|b| b.windows(4).position(|w| w == b"OggS"))
    {
        at += off;
        let Some(page) = page_at(&bytes[at..]) else {
            at += 1;
            continue;
        };
        at += page.len();
        let nsegs = page[26] as usize;
        let lacing = &page[27..27 + nsegs];
        let mut data = &page[27 + nsegs..];
        let continued = page[5] & 1 != 0;
        let granule = i64::from_le_bytes(page[6..14].try_into().unwrap());
        let serial = u32::from_le_bytes(page[14..18].try_into().unwrap());
        let seq = u32::from_le_bytes(page[18..22].try_into().unwrap());
        let s = match streams.iter().position(|s| s.serial == serial) {
            Some(i) => &mut streams[i],
            None => {
                streams.push(Stream {
                    serial,
                    next_page: seq,
                    ..Stream::default()
                });
                streams.last_mut().unwrap()
            }
        };
        let gap = seq != s.next_page;
        s.next_page = seq.wrapping_add(1);
        // A continued packet whose start was lost is skipped up to its end.
        let mut lost = continued && (gap || s.partial.is_none());
        let mut packet = s
            .partial
            .take()
            .filter(|_| continued && !gap)
            .unwrap_or_default();
        let ended = s.packets.len();
        for &l in lacing {
            packet.extend_from_slice(&data[..l as usize]);
            data = &data[l as usize..];
            if l < 255 {
                let p = std::mem::take(&mut packet);
                if !std::mem::replace(&mut lost, false) {
                    s.packets.push(p);
                    s.granules.push(-1);
                }
            }
        }
        if s.packets.len() > ended {
            *s.granules.last_mut().unwrap() = granule;
        }
        if lacing.last() == Some(&255) && !lost {
            s.partial = Some(packet);
        }
    }
    streams
}

/// The whole page at the start of `bytes` when it is complete and its checksum matches.
fn page_at(bytes: &[u8]) -> Option<&[u8]> {
    let nsegs = *bytes.get(26)? as usize;
    let body: usize = bytes.get(27..27 + nsegs)?.iter().map(|&l| l as usize).sum();
    let page = bytes.get(..27 + nsegs + body)?;
    let stored = u32::from_le_bytes(page[22..26].try_into().unwrap());
    (crc(page) == stored).then_some(page)
}
