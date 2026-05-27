/// Wire protocol for flint.
///
/// All messages are framed:
///   [type: u8][len: u32 LE][payload: len bytes]
///
/// Message types:
///   0x01 PAIR      client→server  payload: token\x00term (UTF-8)
///   0x02 OK        server→client  payload: empty
///   0x03 ERR       server→client  payload: error message (UTF-8)
///   0x04 DATA      both dirs      payload: raw PTY bytes
///   0x05 RESIZE    client→server  payload: cols u16 LE + rows u16 LE
///   0x06 RESUME    client→server  payload: term (UTF-8) — reconnect known device
///   0x07 FILE_SEND    client→server  payload: name_len(2 LE) + name + size(8 LE) + sha256(32)
///   0x08 FILE_OK     server→client  payload: empty
///   0x09 FILE_REQUEST client→server  payload: path (UTF-8)
///   0x0A FILE_HEADER  server→client  payload: name_len(2 LE) + name + size(8 LE) + sha256(32)
use anyhow::{anyhow, Result};
use iroh::endpoint::{RecvStream, SendStream};

pub const MSG_PAIR: u8 = 0x01;
pub const MSG_OK: u8 = 0x02;
pub const MSG_ERR: u8 = 0x03;
pub const MSG_DATA: u8 = 0x04;
pub const MSG_RESIZE: u8 = 0x05;
pub const MSG_RESUME: u8 = 0x06;
pub const MSG_FILE_SEND: u8 = 0x07;
pub const MSG_FILE_OK: u8 = 0x08;
pub const MSG_FILE_REQUEST: u8 = 0x09;
pub const MSG_FILE_HEADER: u8 = 0x0A;

#[derive(Debug)]
pub enum Msg {
    Pair { token: String, term: String },
    Ok,
    Err(String),
    Data(Vec<u8>),
    Resize { cols: u16, rows: u16 },
    Resume { term: String },
    FileSend { name: String, size: u64, sha256: [u8; 32] },
    FileOk,
    FileRequest { path: String },
    FileHeader { name: String, size: u64, sha256: [u8; 32] },
}

impl Msg {
    /// Encode to `(type_byte, payload)`. Public alias so `filetransfer` tests can
    /// inspect the wire layout directly.
    pub fn encode_raw(&self) -> (u8, Vec<u8>) {
        self.encode()
    }

    fn encode(&self) -> (u8, Vec<u8>) {
        match self {
            Msg::Pair { token, term } => {
                let mut buf = token.as_bytes().to_vec();
                buf.push(0x00);
                buf.extend_from_slice(term.as_bytes());
                (MSG_PAIR, buf)
            }
            Msg::Ok => (MSG_OK, vec![]),
            Msg::Err(msg) => (MSG_ERR, msg.as_bytes().to_vec()),
            Msg::Data(bytes) => (MSG_DATA, bytes.clone()),
            Msg::Resize { cols, rows } => {
                let mut buf = Vec::with_capacity(4);
                buf.extend_from_slice(&cols.to_le_bytes());
                buf.extend_from_slice(&rows.to_le_bytes());
                (MSG_RESIZE, buf)
            }
            Msg::Resume { term } => (MSG_RESUME, term.as_bytes().to_vec()),
            Msg::FileSend { name, size, sha256 } => {
                let name_bytes = name.as_bytes();
                let name_len = name_bytes.len() as u16;
                let mut buf = Vec::with_capacity(2 + name_bytes.len() + 8 + 32);
                buf.extend_from_slice(&name_len.to_le_bytes());
                buf.extend_from_slice(name_bytes);
                buf.extend_from_slice(&size.to_le_bytes());
                buf.extend_from_slice(sha256);
                (MSG_FILE_SEND, buf)
            }
            Msg::FileOk => (MSG_FILE_OK, vec![]),
            Msg::FileRequest { path } => (MSG_FILE_REQUEST, path.as_bytes().to_vec()),
            Msg::FileHeader { name, size, sha256 } => {
                let name_bytes = name.as_bytes();
                let name_len = name_bytes.len() as u16;
                let mut buf = Vec::with_capacity(2 + name_bytes.len() + 8 + 32);
                buf.extend_from_slice(&name_len.to_le_bytes());
                buf.extend_from_slice(name_bytes);
                buf.extend_from_slice(&size.to_le_bytes());
                buf.extend_from_slice(sha256);
                (MSG_FILE_HEADER, buf)
            }
        }
    }

    pub fn decode(type_byte: u8, payload: Vec<u8>) -> Result<Msg> {
        match type_byte {
            MSG_PAIR => {
                let sep = payload
                    .iter()
                    .position(|&b| b == 0x00)
                    .ok_or_else(|| anyhow!("PAIR payload missing separator"))?;
                let token = String::from_utf8(payload[..sep].to_vec())?;
                let term = String::from_utf8(payload[sep + 1..].to_vec())?;
                Ok(Msg::Pair { token, term })
            }
            MSG_OK => Ok(Msg::Ok),
            MSG_ERR => Ok(Msg::Err(String::from_utf8(payload)?)),
            MSG_DATA => Ok(Msg::Data(payload)),
            MSG_RESIZE => {
                if payload.len() < 4 {
                    return Err(anyhow!("RESIZE payload too short"));
                }
                let cols = u16::from_le_bytes(payload[..2].try_into().unwrap());
                let rows = u16::from_le_bytes(payload[2..4].try_into().unwrap());
                Ok(Msg::Resize { cols, rows })
            }
            MSG_RESUME => Ok(Msg::Resume {
                term: String::from_utf8(payload)?,
            }),
            MSG_FILE_SEND => {
                if payload.len() < 2 {
                    return Err(anyhow!("FILE_SEND payload too short"));
                }
                let name_len = u16::from_le_bytes(payload[..2].try_into().unwrap()) as usize;
                if payload.len() < 2 + name_len + 8 + 32 {
                    return Err(anyhow!("FILE_SEND payload truncated"));
                }
                let name = String::from_utf8(payload[2..2 + name_len].to_vec())?;
                let size = u64::from_le_bytes(
                    payload[2 + name_len..2 + name_len + 8].try_into().unwrap(),
                );
                let sha256: [u8; 32] = payload[2 + name_len + 8..2 + name_len + 8 + 32]
                    .try_into()
                    .unwrap();
                Ok(Msg::FileSend { name, size, sha256 })
            }
            MSG_FILE_OK => Ok(Msg::FileOk),
            MSG_FILE_REQUEST => Ok(Msg::FileRequest {
                path: String::from_utf8(payload)?,
            }),
            MSG_FILE_HEADER => {
                if payload.len() < 2 {
                    return Err(anyhow!("FILE_HEADER payload too short"));
                }
                let name_len = u16::from_le_bytes(payload[..2].try_into().unwrap()) as usize;
                if payload.len() < 2 + name_len + 8 + 32 {
                    return Err(anyhow!("FILE_HEADER payload truncated"));
                }
                let name = String::from_utf8(payload[2..2 + name_len].to_vec())?;
                let size = u64::from_le_bytes(
                    payload[2 + name_len..2 + name_len + 8].try_into().unwrap(),
                );
                let sha256: [u8; 32] = payload[2 + name_len + 8..2 + name_len + 8 + 32]
                    .try_into()
                    .unwrap();
                Ok(Msg::FileHeader { name, size, sha256 })
            }
            _ => Err(anyhow!("unknown message type {type_byte:#04x}")),
        }
    }
}

pub async fn send(stream: &mut SendStream, msg: &Msg) -> Result<()> {
    let (type_byte, payload) = msg.encode();
    let len = payload.len() as u32;
    // Write 5-byte header: [type(1)] [len(4 LE)]
    let mut header = [0u8; 5];
    header[0] = type_byte;
    header[1..5].copy_from_slice(&len.to_le_bytes());
    stream.write_all(&header).await?;
    if !payload.is_empty() {
        stream.write_all(&payload).await?;
    }
    Ok(())
}

pub async fn recv(stream: &mut RecvStream) -> Result<Msg> {
    let mut header = [0u8; 5];
    stream.read_exact(&mut header).await?;
    let type_byte = header[0];
    let len = u32::from_le_bytes(header[1..5].try_into().unwrap()) as usize;
    let payload = if len > 0 {
        let mut buf = vec![0u8; len];
        stream.read_exact(&mut buf).await?;
        buf
    } else {
        vec![]
    };
    Msg::decode(type_byte, payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── helper ───────────────────────────────────────────────────────────────

    fn round_trip(msg: &Msg) -> Msg {
        let (type_byte, payload) = msg.encode();
        Msg::decode(type_byte, payload).expect("decode failed")
    }

    // ── encode / decode ──────────────────────────────────────────────────────

    #[test]
    fn pair_round_trips() {
        let out = round_trip(&Msg::Pair {
            token: "deadbeef01234567".to_string(),
            term: "xterm-256color".to_string(),
        });
        assert!(
            matches!(out, Msg::Pair { ref token, ref term }
                if token == "deadbeef01234567" && term == "xterm-256color")
        );
    }

    #[test]
    fn pair_missing_separator_is_error() {
        let err = Msg::decode(MSG_PAIR, b"deadbeef01234567".to_vec());
        assert!(err.is_err());
        assert!(err.unwrap_err().to_string().contains("separator"));
    }

    #[test]
    fn pair_empty_term_is_valid() {
        let out = round_trip(&Msg::Pair {
            token: "deadbeef01234567".to_string(),
            term: String::new(),
        });
        assert!(matches!(out, Msg::Pair { ref term, .. } if term.is_empty()));
    }

    #[test]
    fn ok_round_trips() {
        assert!(matches!(round_trip(&Msg::Ok), Msg::Ok));
    }

    #[test]
    fn err_round_trips() {
        let out = round_trip(&Msg::Err("something went wrong".to_string()));
        assert!(matches!(out, Msg::Err(ref s) if s == "something went wrong"));
    }

    #[test]
    fn data_round_trips() {
        let payload = b"\x1b[2J\x1b[H$ ls\r\n".to_vec();
        let out = round_trip(&Msg::Data(payload.clone()));
        assert!(matches!(out, Msg::Data(ref b) if *b == payload));
    }

    #[test]
    fn data_empty_round_trips() {
        let out = round_trip(&Msg::Data(vec![]));
        assert!(matches!(out, Msg::Data(ref b) if b.is_empty()));
    }

    #[test]
    fn data_large_payload() {
        let payload = vec![0xABu8; 64 * 1024]; // 64 KB
        let out = round_trip(&Msg::Data(payload.clone()));
        assert!(matches!(out, Msg::Data(ref b) if *b == payload));
    }

    #[test]
    fn resize_round_trips() {
        let out = round_trip(&Msg::Resize { cols: 220, rows: 50 });
        assert!(matches!(out, Msg::Resize { cols: 220, rows: 50 }));
    }

    #[test]
    fn resize_edge_values() {
        for (cols, rows) in [(0u16, 0u16), (u16::MAX, u16::MAX), (80, 24)] {
            let out = round_trip(&Msg::Resize { cols, rows });
            assert!(matches!(out, Msg::Resize { cols: c, rows: r } if c == cols && r == rows));
        }
    }

    #[test]
    fn resume_round_trips() {
        let out = round_trip(&Msg::Resume {
            term: "xterm-256color".to_string(),
        });
        assert!(matches!(out, Msg::Resume { ref term } if term == "xterm-256color"));
    }

    #[test]
    fn resume_empty_term_is_valid() {
        let out = round_trip(&Msg::Resume { term: String::new() });
        assert!(matches!(out, Msg::Resume { ref term } if term.is_empty()));
    }

    #[test]
    fn unknown_type_byte_is_error() {
        let err = Msg::decode(0xFF, vec![]).unwrap_err();
        assert!(err.to_string().contains("0xff"));
    }

    #[test]
    fn resize_short_payload_is_error() {
        assert!(Msg::decode(MSG_RESIZE, vec![0x01, 0x02, 0x03]).is_err());
    }

    // ── framing layout ───────────────────────────────────────────────────────

    #[test]
    fn ok_encodes_to_empty_payload() {
        let (type_byte, payload) = Msg::Ok.encode();
        assert_eq!(type_byte, MSG_OK);
        assert!(payload.is_empty());
    }

    #[test]
    fn resize_encodes_to_four_bytes_le() {
        let (type_byte, payload) = Msg::Resize { cols: 0x0102, rows: 0x0304 }.encode();
        assert_eq!(type_byte, MSG_RESIZE);
        assert_eq!(payload, [0x02, 0x01, 0x04, 0x03]);
    }

    #[test]
    fn type_constants_are_distinct() {
        let types = [MSG_PAIR, MSG_OK, MSG_ERR, MSG_DATA, MSG_RESIZE, MSG_RESUME,
                     MSG_FILE_SEND, MSG_FILE_OK, MSG_FILE_REQUEST, MSG_FILE_HEADER];
        let unique: std::collections::HashSet<_> = types.iter().collect();
        assert_eq!(unique.len(), types.len());
    }
}
