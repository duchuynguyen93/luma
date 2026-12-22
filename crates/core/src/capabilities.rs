//! Parser for the MCCS capabilities string, e.g.
//! `(prot(monitor)type(LCD)model(X)vcp(02 10 60(0F 11 12) D6(01 04))mccs_ver(2.2))`.
//! Monitors get this wrong often, so it never fails: it takes what it can read.

use std::collections::BTreeMap;

use crate::model::{InputSource, vcp};

/// Nesting beyond this is ignored (real strings reach 4).
const MAX_DEPTH: usize = 16;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub protocol: Option<String>,
    pub display_type: Option<String>,
    pub model: Option<String>,
    pub mccs_version: Option<String>,
    /// VCP code to its listed values (empty for continuous controls).
    pub vcp: BTreeMap<u8, Vec<u8>>,
}

impl Capabilities {
    /// The inputs of VCP 0x60, in the order listed, without repeats.
    pub fn inputs(&self) -> Vec<InputSource> {
        let mut out: Vec<InputSource> = Vec::new();
        for &value in self.vcp.get(&vcp::INPUT_SOURCE).into_iter().flatten() {
            if !out.iter().any(|i| i.value == value) {
                out.push(InputSource {
                    value,
                    name: input_name(value),
                });
            }
        }
        out
    }
}

/// Names of the VCP 0x60 values (MCCS 2.2; 0x1B is the common USB-C value).
pub fn input_name(value: u8) -> String {
    let name = match value {
        0x01 => "VGA 1",
        0x02 => "VGA 2",
        0x03 => "DVI 1",
        0x04 => "DVI 2",
        0x0F => "DisplayPort 1",
        0x10 => "DisplayPort 2",
        0x11 => "HDMI 1",
        0x12 => "HDMI 2",
        0x1B => "USB-C",
        _ => return format!("Input 0x{value:02X}"),
    };
    name.to_string()
}

enum Node {
    Word(String),
    Group(Vec<Self>),
}

fn tree(text: &str) -> Vec<Node> {
    let mut stack: Vec<Vec<Node>> = vec![Vec::new()];
    let mut word = String::new();
    let mut too_deep = 0usize;
    fn flush(word: &mut String, stack: &mut [Vec<Node>]) {
        if !word.is_empty()
            && let Some(top) = stack.last_mut()
        {
            top.push(Node::Word(std::mem::take(word)));
        }
    }
    fn close(stack: &mut Vec<Vec<Node>>) {
        if stack.len() > 1
            && let Some(done) = stack.pop()
            && let Some(top) = stack.last_mut()
        {
            top.push(Node::Group(done));
        }
    }
    for c in text.chars() {
        match c {
            '(' => {
                flush(&mut word, &mut stack);
                if stack.len() < MAX_DEPTH {
                    stack.push(Vec::new());
                } else {
                    too_deep += 1;
                }
            }
            ')' => {
                flush(&mut word, &mut stack);
                if too_deep > 0 {
                    too_deep -= 1;
                } else {
                    close(&mut stack);
                }
            }
            c if c.is_whitespace() || c == '\0' => flush(&mut word, &mut stack),
            c => word.push(c),
        }
    }
    flush(&mut word, &mut stack);
    while stack.len() > 1 {
        close(&mut stack);
    }
    stack.pop().unwrap_or_default()
}

/// The group following the word `name`, searched outside in (the outer parentheses of the whole
/// string are often missing or unbalanced).
fn segment<'a>(nodes: &'a [Node], name: &str) -> Option<&'a [Node]> {
    let direct = nodes.windows(2).find_map(|w| match w {
        [Node::Word(n), Node::Group(g)] if n.eq_ignore_ascii_case(name) => Some(g.as_slice()),
        _ => None,
    });
    direct.or_else(|| {
        nodes.iter().find_map(|n| match n {
            Node::Group(g) => segment(g, name),
            Node::Word(_) => None,
        })
    })
}

fn text_of(nodes: &[Node]) -> Option<String> {
    let words: Vec<&str> = nodes
        .iter()
        .filter_map(|n| match n {
            Node::Word(w) => Some(w.as_str()),
            Node::Group(_) => None,
        })
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// Bare `model X` without parentheses (seen on real monitors).
fn bare_value(nodes: &[Node], name: &str) -> Option<String> {
    let direct = nodes.windows(2).find_map(|w| match w {
        [Node::Word(n), Node::Word(v)] if n.eq_ignore_ascii_case(name) => Some(v.clone()),
        _ => None,
    });
    direct.or_else(|| {
        nodes.iter().find_map(|n| match n {
            Node::Group(g) => bare_value(g, name),
            Node::Word(_) => None,
        })
    })
}

/// Splits `"0203"` into `02 03`. Words that are not hex yield nothing.
fn hex_bytes(word: &str) -> Vec<u8> {
    if !word.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Vec::new();
    }
    let digits: Vec<u32> = word.chars().filter_map(|c| c.to_digit(16)).collect();
    if digits.len() == 1 {
        return vec![digits[0] as u8];
    }
    digits
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[hi, lo]| (hi * 16 + lo) as u8)
        .collect()
}

pub fn parse(text: &str) -> Capabilities {
    let nodes = tree(text);
    let value = |name: &str| {
        segment(&nodes, name)
            .and_then(text_of)
            .or_else(|| bare_value(&nodes, name))
    };
    let mut caps = Capabilities {
        protocol: value("prot"),
        display_type: value("type"),
        model: value("model"),
        mccs_version: value("mccs_ver"),
        vcp: BTreeMap::new(),
    };
    let mut last = None;
    for node in segment(&nodes, "vcp").unwrap_or_default() {
        match node {
            Node::Word(w) => {
                for code in hex_bytes(w) {
                    caps.vcp.entry(code).or_default();
                    last = Some(code);
                }
            }
            Node::Group(values) => {
                if let Some(list) = last.take().and_then(|c| caps.vcp.get_mut(&c)) {
                    list.extend(values.iter().flat_map(|v| match v {
                        Node::Word(w) => hex_bytes(w),
                        Node::Group(_) => Vec::new(),
                    }));
                }
            }
        }
    }
    caps
}

#[cfg(test)]
mod tests {
    use super::*;

    // The next three strings are real monitor dumps, as collected in ddcutil's
    // `src/vcp/parse_capabilities.c` (test_cap_strings), fetched 2026-12-22 from
    // https://github.com/rockowitz/ddcutil/blob/master/src/vcp/parse_capabilities.c

    /// "GSM LG Ultra HD": VCP codes packed without spaces.
    const LG: &str = concat!(
        "(prot(monitor)type(LED)model(25UM65)cmds(01 02 03 0C E33 F3)",
        "vcp(0203(10 00)0405080B0C101214(05 07 08 0B) 16181A5260(3033 04)6C6E70",
        "87ACAEB6C0C6C8C9D6(01 04)DFE4E5E6E7E8E9EAEBED(00 10 20 40)EE(00 01)",
        "FE(01 02 03)FF)mswhql(1)mccs_ver(2.1))",
    );

    /// "Asus PB287": `model` without parentheses.
    const ASUS: &str = concat!(
        "(prot(monitor) type(LCD)model LCDPB287 cmds(01 02 03 07 0C F3) ",
        "vcp(02 04 05 08 0B 0C 10 12 14(05 06 08 0B) 16 18 1A 60(11 12 0F) ",
        "62 6C 6E 70 8D(01 02) A8 AC AE B6 C6 C8 C9 D6(01 04) DF) ",
        "mccs_ver(2.1)asset_eep(32)mpu(01)mswhql(1))",
    );

    /// "LEN-27U_10-26577": odd input values, repeats, deeply nested groups.
    const LENOVO: &str = concat!(
        "(prot(monitor)type(LCD)model(Lenovo Legion 27U-10)cmds(01 02 03 07 0C E3 F3)",
        "vcp(02 04 05 08 10 12 14(01 05 06 08 0B 0F) 16 18 1A 52 60(11 12 0F FF 11 12 0F 31) ",
        "72(05 78 FB 00 50 64 78 8C A0) 86(02 05) A5(00 01 02) AC AE B2 B6 ",
        "C6(03 02 9F 00 E0 85 00 78 00 88 88 00 C8 00 74 00 00 00 00) C8 C9 CA ",
        "CC(02 03 04 05 06 09 0A 0D) D6(01 05) DF E0(00 03 04 05 06) EA(00 01) ",
        "EB(00 01 02) EC(00 01 FF 00 02 03) EF(00 01) F2(00 01) F4(00 01 02) ",
        "F5(00 01 02 FF 00 01 04) F6(07) F7(01(01) 02 09(01 02(00 03 04 05 06) ",
        "03(05 78 FB 50 64 78 8C A0)) 0A(01 02(00 03 04 05 06) ",
        "03(05 78 FB 50 64 78 8C A0)) 0B(00 01) 0D(00 02) 15(00 01 02 03 04) ",
        "1A(00 01) 1D(00 01 02 03 05 06 07) 21(00 01) 28(00 01) 29(00 01 02 03) ",
        "2A(00 01)) F8(01(07) 02 09(01 03(05 78 FB 50 64 78 8C A0)) ",
        "0A(01 03(05 78 FB 50 64 78 8C A0)) 0B(00 01) 0D(00 02) 15(00 01 02 03 04) ",
        "1A(00 01) 1D(00 01 02 03 05 06 07) 21(00 01) 28(00 01) 29(00 01 02 03) ",
        "2A(00 01)) F9(01 02 03 04 05 06 0A) FA(00 10 12 14 86 A5 E0 EA EF(00 01 07 08 09) ",
        "F7(0B 13 15 21) F9) FB FC FD)mswhql(1)asset_eep(40)mccs_ver(2.2))",
    );

    fn values(caps: &Capabilities) -> Vec<u8> {
        caps.inputs().iter().map(|i| i.value).collect()
    }

    #[test]
    fn real_lg_with_packed_codes() {
        let c = parse(LG);
        assert_eq!(c.model.as_deref(), Some("25UM65"));
        assert_eq!(c.mccs_version.as_deref(), Some("2.1"));
        for code in [0x02, 0x03, 0x10, 0x12, 0x60, 0xD6, 0xFF] {
            assert!(c.vcp.contains_key(&code), "{code:02X}");
        }
        assert_eq!(c.vcp[&0x03], vec![0x10, 0x00]);
        assert_eq!(c.vcp[&0xD6], vec![0x01, 0x04]);
        // This dump lists `60(3033 04)`: the values are taken as written.
        assert_eq!(values(&c), vec![0x30, 0x33, 0x04]);
    }

    #[test]
    fn real_asus_with_bare_model() {
        let c = parse(ASUS);
        assert_eq!(c.protocol.as_deref(), Some("monitor"));
        assert_eq!(c.display_type.as_deref(), Some("LCD"));
        assert_eq!(c.model.as_deref(), Some("LCDPB287"));
        assert_eq!(c.vcp[&0x10], Vec::<u8>::new());
        let names: Vec<String> = c.inputs().into_iter().map(|i| i.name).collect();
        assert_eq!(names, ["HDMI 1", "HDMI 2", "DisplayPort 1"]);
    }

    #[test]
    fn real_lenovo_with_repeated_inputs_and_nested_values() {
        let c = parse(LENOVO);
        assert_eq!(c.model.as_deref(), Some("Lenovo Legion 27U-10"));
        assert_eq!(values(&c), vec![0x11, 0x12, 0x0F, 0xFF, 0x31]);
        assert!(c.vcp[&0xF7].starts_with(&[0x01, 0x02, 0x09]));
        assert!(
            !c.vcp[&0xF7].contains(&0x78),
            "deeper levels are not values"
        );
        assert!(c.vcp.contains_key(&0xFD));
        assert_eq!(c.mccs_version.as_deref(), Some("2.2"));
    }

    #[test]
    fn broken_strings_do_not_panic_and_keep_what_is_readable() {
        // Truncated in the middle of the input list.
        let c = parse("(prot(monitor)type(LCD)vcp(10 12 60(0F 11");
        assert_eq!(values(&c), vec![0x0F, 0x11]);
        assert!(c.vcp.contains_key(&0x10));
        // Outer parentheses missing.
        let c = parse("prot(monitor)vcp(10 60(0F))mccs_ver(2.0)");
        assert_eq!(c.mccs_version.as_deref(), Some("2.0"));
        assert_eq!(values(&c), vec![0x0F]);
        // Extra closing parentheses.
        let c = parse("))(vcp(10)))) 12)");
        assert_eq!(c.vcp.keys().copied().collect::<Vec<_>>(), vec![0x10]);
        // Value list of 60 never closed: codes before it survive.
        let c = parse("(vcp(10 60(0F 11 D6(01 04)) model(X))");
        assert!(c.vcp.contains_key(&0x10) && c.vcp.contains_key(&0x60));
        // Garbage.
        for junk in [
            "",
            "((((",
            "))))",
            "vcp",
            "vcp(",
            "vcp(zz (",
            "\u{0}\u{0}",
            "é(ü)",
        ] {
            assert!(parse(junk).vcp.is_empty(), "{junk:?}");
        }
        assert!(parse(&"(".repeat(100_000)).vcp.is_empty());
    }
}
