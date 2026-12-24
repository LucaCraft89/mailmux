//! Reads the parts of a CMS `SignedData` (RFC 5652) that checking a
//! signature needs. Mail programs write it in DER or in looser BER (lengths
//! left open, strings in pieces), so both are read. Nothing is trusted here:
//! this only takes the structure apart.

/// Bytes of the object identifiers (without tag and length).
pub const DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x01];
pub const SIGNED_DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x02];
pub const ENVELOPED_DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x03];
pub const AUTH_ENVELOPED_DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x10, 0x01, 0x17];

const OID: u8 = 0x06;
const OCTETS: u8 = 0x04;
const SEQ: u8 = 0x30;
const SET: u8 = 0x31;
const MAX_DEPTH: usize = 16;

#[derive(Debug, Default, PartialEq)]
pub struct SignedData {
    /// Of the signed content; `DATA` for mail.
    pub content_type: Vec<u8>,
    /// The content, when it travels inside.
    pub content: Option<Vec<u8>>,
    /// Certificates, each in DER.
    pub certificates: Vec<Vec<u8>>,
    pub signers: Vec<Signer>,
}

/// An object identifier and a value in DER.
pub type Attribute = (Vec<u8>, Vec<u8>);

#[derive(Debug, PartialEq)]
pub struct Signer {
    pub id: SignerId,
    pub digest: Vec<u8>,
    /// The signed attributes as they are signed (a DER SET), and each one's
    /// first value in DER, by object identifier.
    pub signed_attrs: Option<(Vec<u8>, Vec<Attribute>)>,
    pub algorithm: Vec<u8>,
    pub signature: Vec<u8>,
}

#[derive(Debug, PartialEq)]
pub enum SignerId {
    /// The issuer's name in DER and the serial number's bytes.
    Issuer(Vec<u8>, Vec<u8>),
    KeyId(Vec<u8>),
}

/// One tag, length and value.
#[derive(Clone, Copy)]
pub struct Tlv<'a> {
    pub tag: u8,
    pub value: &'a [u8],
    pub full: &'a [u8],
}

/// The first value in `b`, and what follows it.
pub fn tlv(b: &[u8]) -> Option<(Tlv<'_>, &[u8])> {
    tlv_at(b, 0)
}

fn tlv_at(b: &[u8], depth: usize) -> Option<(Tlv<'_>, &[u8])> {
    let (&tag, &len) = (b.first()?, b.get(1)?);
    // Tags of more than one byte do not occur here.
    if tag & 0x1f == 0x1f || depth > MAX_DEPTH {
        return None;
    }
    if len == 0x80 {
        // Open length: ends at two zero bytes, after whole values.
        if tag & 0x20 == 0 {
            return None;
        }
        let start = &b[2..];
        let mut rest = start;
        while !rest.starts_with(&[0, 0]) {
            rest = tlv_at(rest, depth + 1)?.1;
        }
        let n = start.len() - rest.len();
        return Some((Tlv { tag, value: &start[..n], full: &b[..n + 4] }, &rest[2..]));
    }
    let (n, head) = if len < 0x80 {
        (len as usize, 2)
    } else {
        let k = (len & 0x7f) as usize;
        if k > 4 {
            return None;
        }
        (b.get(2..2 + k)?.iter().fold(0usize, |a, x| (a << 8) | *x as usize), 2 + k)
    };
    let end = head.checked_add(n)?;
    Some((Tlv { tag, value: b.get(head..end)?, full: &b[..end] }, &b[end..]))
}

/// Takes the values of a sequence one after the other.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn next(&mut self) -> Option<Tlv<'a>> {
        let (t, rest) = tlv(self.0)?;
        self.0 = rest;
        Some(t)
    }

    fn want(&mut self, tag: u8) -> Option<&'a [u8]> {
        self.next().filter(|t| t.tag == tag).map(|t| t.value)
    }

    fn maybe(&mut self, tag: u8) -> Option<&'a [u8]> {
        (self.0.first() == Some(&tag)).then(|| self.next()).flatten().map(|t| t.value)
    }
}

/// An octet string, whole or in pieces.
fn octets(t: Tlv<'_>, depth: usize) -> Option<Vec<u8>> {
    match t.tag {
        OCTETS => Some(t.value.to_vec()),
        0x24 if depth < MAX_DEPTH => {
            let mut out = Vec::new();
            let mut r = Reader(t.value);
            while !r.0.is_empty() {
                out.extend(octets(r.next()?, depth + 1)?);
            }
            Some(out)
        }
        _ => None,
    }
}

fn der(tag: u8, value: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    match value.len() {
        n if n < 0x80 => out.push(n as u8),
        n => {
            let bytes = n.to_be_bytes();
            let bytes = &bytes[bytes.iter().position(|b| *b != 0).unwrap_or(0)..];
            out.push(0x80 | bytes.len() as u8);
            out.extend_from_slice(bytes);
        }
    }
    out.extend_from_slice(value);
    out
}

/// What a CMS file holds, as an object identifier.
pub fn content_type(b: &[u8]) -> Option<&[u8]> {
    Reader(tlv(b).filter(|(t, _)| t.tag == SEQ)?.0.value).want(OID)
}

impl SignedData {
    pub fn read(b: &[u8]) -> Option<Self> {
        let mut info = Reader(tlv(b).filter(|(t, _)| t.tag == SEQ)?.0.value);
        if info.want(OID)? != SIGNED_DATA {
            return None;
        }
        let mut data = Reader(Reader(info.want(0xa0)?).want(SEQ)?);
        data.want(0x02)?; // version
        data.want(SET)?; // digest algorithms, repeated at each signer
        let mut inner = Reader(data.want(SEQ)?);
        let content_type = inner.want(OID)?.to_vec();
        let content = match inner.maybe(0xa0) {
            Some(c) => Some(octets(tlv(c)?.0, 0)?),
            None => None,
        };
        let mut out = Self { content_type, content, ..Default::default() };
        if let Some(certs) = data.maybe(0xa0) {
            let mut r = Reader(certs);
            while !r.0.is_empty() {
                let c = r.next()?;
                // The other choices are old formats nobody uses in mail.
                if c.tag == SEQ {
                    out.certificates.push(c.full.to_vec());
                }
            }
        }
        data.maybe(0xa1); // revocation lists
        let mut signers = Reader(data.want(SET)?);
        while !signers.0.is_empty() {
            out.signers.push(signer(signers.want(SEQ)?)?);
        }
        Some(out)
    }
}

fn signer(b: &[u8]) -> Option<Signer> {
    let mut r = Reader(b);
    r.want(0x02)?; // version
    let id = r.next()?;
    let id = match id.tag {
        SEQ => {
            let mut r = Reader(id.value);
            let name = r.next().filter(|t| t.tag == SEQ)?.full.to_vec();
            SignerId::Issuer(name, r.want(0x02)?.to_vec())
        }
        0x80 => SignerId::KeyId(id.value.to_vec()),
        _ => return None,
    };
    let digest = Reader(r.want(SEQ)?).want(OID)?.to_vec();
    let signed_attrs = match r.maybe(0xa0) {
        Some(attrs) => {
            let mut list = Vec::new();
            let mut a = Reader(attrs);
            while !a.0.is_empty() {
                let mut one = Reader(a.want(SEQ)?);
                let oid = one.want(OID)?.to_vec();
                // Said twice, it is not clear what was signed.
                if list.len() > 100 || list.iter().any(|(o, _)| *o == oid) {
                    return None;
                }
                list.push((oid, tlv(one.want(SET)?)?.0.full.to_vec()));
            }
            Some((der(SET, attrs), list))
        }
        None => None,
    };
    let algorithm = Reader(r.want(SEQ)?).want(OID)?.to_vec();
    let signature = octets(r.next()?, 0)?;
    Some(Signer { id, digest, signed_attrs, algorithm, signature })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_lengths_and_strings_in_pieces() {
        // [0] { OCTET STRING (constructed, open) { "ab", "c" } }, open too.
        let b = [0xa0, 0x80, 0x24, 0x80, 0x04, 2, b'a', b'b', 0x04, 1, b'c', 0, 0, 0, 0, 0x05, 0];
        let (t, rest) = tlv(&b).unwrap();
        assert_eq!(rest, [0x05, 0]);
        assert_eq!(octets(tlv(t.value).unwrap().0, 0).unwrap(), b"abc");
    }

    #[test]
    fn nonsense_is_refused() {
        assert!(tlv(&[0x30, 0x84, 0xff, 0xff, 0xff, 0xff]).is_none());
        assert!(tlv(&[0x04, 0x80, 0, 0]).is_none());
        assert!(tlv(&[0x30, 0x80].repeat(1000)).is_none());
        assert!(SignedData::read(b"").is_none() && content_type(b"0").is_none());
    }

    #[test]
    fn lengths_are_written_short() {
        assert_eq!(der(SET, &[1; 3]), [0x31, 3, 1, 1, 1]);
        assert_eq!(der(SET, &[0; 200])[..3], [0x31, 0x81, 200]);
        assert_eq!(der(SET, &[0; 300])[..4], [0x31, 0x82, 1, 44]);
    }
}
