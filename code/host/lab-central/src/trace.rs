//! What the link carried: every ATT PDU in order, with notes a test adds
//! between them, printed so that a person can follow the conversation.

use std::fmt;

/// Who sent a PDU.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sender {
    Central,
    Peripheral,
}

/// One line of a trace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    /// A note from the test, about what comes next.
    Note(String),
    /// An ATT PDU: its opcode, then its parameters.
    Pdu { sender: Sender, bytes: Vec<u8> },
}

/// The name the Core Specification gives an ATT opcode.
#[must_use]
pub fn opcode_name(opcode: u8) -> Option<&'static str> {
    Some(match opcode {
        0x01 => "Error Response",
        0x02 => "Exchange MTU Request",
        0x03 => "Exchange MTU Response",
        0x04 => "Find Information Request",
        0x05 => "Find Information Response",
        0x06 => "Find By Type Value Request",
        0x07 => "Find By Type Value Response",
        0x08 => "Read By Type Request",
        0x09 => "Read By Type Response",
        0x0a => "Read Request",
        0x0b => "Read Response",
        0x10 => "Read By Group Type Request",
        0x11 => "Read By Group Type Response",
        0x12 => "Write Request",
        0x13 => "Write Response",
        0x1b => "Handle Value Notification",
        0x1d => "Handle Value Indication",
        0x1e => "Handle Value Confirmation",
        0x52 => "Write Command",
        _ => return None,
    })
}

/// The width of the name column, and the bytes printed on one line.
const NAME: usize = 28;
const PER_LINE: usize = 16;

/// A note as `# note`; a PDU as an arrow (`>` from the central, `<` from the
/// peripheral), the opcode's name and the PDU's bytes in hex, sixteen to a
/// line.
impl fmt::Display for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (sender, bytes) = match self {
            Self::Note(note) => return write!(f, "# {note}"),
            Self::Pdu { sender, bytes } => (sender, bytes),
        };
        let arrow = match sender {
            Sender::Central => '>',
            Sender::Peripheral => '<',
        };
        let name = bytes
            .first()
            .and_then(|opcode| opcode_name(*opcode))
            .unwrap_or("(unknown opcode)");
        write!(f, "{arrow} {name:<NAME$}")?;
        for (n, line) in bytes.chunks(PER_LINE).enumerate() {
            if n > 0 {
                write!(f, "\n  {:<NAME$}", "")?;
            }
            for (i, byte) in line.iter().enumerate() {
                let gap = if i == 0 { "" } else { " " };
                write!(f, "{gap}{byte:02x}")?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pdu_prints_its_name_and_its_bytes() {
        let read = Entry::Pdu {
            sender: Sender::Central,
            bytes: vec![0x0a, 0x0b, 0x00],
        };
        assert_eq!(
            read.to_string(),
            format!("> {:<28}0a 0b 00", "Read Request")
        );
        let long = Entry::Pdu {
            sender: Sender::Peripheral,
            bytes: (0..18).collect(),
        };
        let text = long.to_string();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("< (unknown opcode)"));
        assert_eq!(lines[1].trim(), "10 11");
    }
}
