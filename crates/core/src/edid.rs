//! The two things Luma reads from a monitor's EDID (VESA E-EDID 1.4, base block): the image size
//! and the product name. Pure.

const HEADER: [u8; 8] = [0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00];
/// Length of the base block; extensions are ignored.
pub const BLOCK: usize = 128;
/// Offsets of the four 18-byte descriptors.
const DESCRIPTORS: [usize; 4] = [54, 72, 90, 108];
const TAG_NAME: u8 = 0xFC;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Edid {
    /// Width and height in mm (the EDID stores whole cm). `None` when unknown: either byte 0,
    /// which also covers the "aspect ratio only" encoding.
    pub size_mm: Option<(u16, u16)>,
    pub name: Option<String>,
}

/// `None` when `bytes` is not an EDID base block.
pub fn parse(bytes: &[u8]) -> Option<Edid> {
    let block = bytes.get(..BLOCK)?;
    if !block.starts_with(&HEADER) {
        return None;
    }
    let (w, h) = (block[21], block[22]);
    let size_mm = (w != 0 && h != 0).then(|| (u16::from(w) * 10, u16::from(h) * 10));
    let name = DESCRIPTORS
        .iter()
        .map(|&at| &block[at..at + 18])
        // A display descriptor starts with two zero bytes (a timing has a pixel clock there).
        .find(|d| d[..3] == [0, 0, 0] && d[3] == TAG_NAME)
        .and_then(|d| {
            // Up to 13 characters, ended by a line feed and padded with spaces.
            let text = d[5..]
                .split(|&b| b == b'\n' || b == 0)
                .next()
                .unwrap_or_default();
            let name = String::from_utf8_lossy(text).trim().to_string();
            (!name.is_empty()).then_some(name)
        });
    Some(Edid { size_mm, name })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A synthetic base block (not a dump of a real monitor): a timing descriptor at 54 and the
    /// name at 90.
    fn block(width_cm: u8, height_cm: u8, name: &[u8]) -> Vec<u8> {
        let mut b = vec![0u8; BLOCK];
        b[..8].copy_from_slice(&HEADER);
        b[21] = width_cm;
        b[22] = height_cm;
        b[54..57].copy_from_slice(&[0x56, 0x5E, 0x00]);
        b[93] = TAG_NAME;
        let mut text = [b' '; 13];
        text[..name.len()].copy_from_slice(name);
        if name.len() < text.len() {
            text[name.len()] = b'\n';
        }
        b[95..108].copy_from_slice(&text);
        b
    }

    #[test]
    fn reads_size_and_name() {
        let e = parse(&block(60, 34, b"VG27AQ")).unwrap();
        assert_eq!(e.size_mm, Some((600, 340)));
        assert_eq!(e.name.as_deref(), Some("VG27AQ"));
        // All 13 characters, no terminator.
        let e = parse(&block(54, 30, b"ABCDEFGHIJKLM")).unwrap();
        assert_eq!(e.name.as_deref(), Some("ABCDEFGHIJKLM"));
    }

    #[test]
    fn a_zero_size_byte_means_unknown() {
        for (w, h) in [(0, 0), (60, 0), (0, 34)] {
            assert_eq!(parse(&block(w, h, b"X")).unwrap().size_mm, None);
        }
    }

    #[test]
    fn rejects_what_is_not_an_edid() {
        assert_eq!(parse(&[]), None);
        assert_eq!(parse(&block(60, 34, b"X")[..127]), None);
        let mut bad = block(60, 34, b"X");
        bad[0] = 1;
        assert_eq!(parse(&bad), None);
    }

    #[test]
    fn no_name_descriptor_no_name() {
        let mut b = block(60, 34, b"X");
        b[93] = 0xFF;
        assert_eq!(parse(&b).unwrap().name, None);
        assert_eq!(parse(&block(60, 34, b"")).unwrap().name, None);
    }
}
