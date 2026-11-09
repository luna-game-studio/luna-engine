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
}

/// Splits `bytes` into logical streams in order of their first page. Pages are not CRC
/// checked; a truncated last page ends the file.
pub fn demux(bytes: &[u8]) -> Vec<Stream> {
    let mut streams: Vec<Stream> = Vec::new();
    let mut at = 0;
    while let Some(page) = bytes
        .get(at..)
        .filter(|b| b.len() >= 27 && b.starts_with(b"OggS"))
    {
        let nsegs = page[26] as usize;
        let Some(lacing) = page.get(27..27 + nsegs) else {
            break;
        };
        let body: usize = lacing.iter().map(|&l| l as usize).sum();
        let Some(mut data) = page.get(27 + nsegs..27 + nsegs + body) else {
            break;
        };
        at += 27 + nsegs + body;
        let continued = page[5] & 1 != 0;
        let granule = i64::from_le_bytes(page[6..14].try_into().unwrap());
        let serial = u32::from_le_bytes(page[14..18].try_into().unwrap());
        let s = match streams.iter().position(|s| s.serial == serial) {
            Some(i) => &mut streams[i],
            None => {
                streams.push(Stream {
                    serial,
                    ..Stream::default()
                });
                streams.last_mut().unwrap()
            }
        };
        let mut packet = s.partial.take().filter(|_| continued).unwrap_or_default();
        let ended = s.packets.len();
        for &l in lacing {
            packet.extend_from_slice(&data[..l as usize]);
            data = &data[l as usize..];
            if l < 255 {
                s.packets.push(std::mem::take(&mut packet));
                s.granules.push(-1);
            }
        }
        if s.packets.len() > ended {
            *s.granules.last_mut().unwrap() = granule;
        }
        if lacing.last() == Some(&255) {
            s.partial = Some(packet);
        }
    }
    streams
}
