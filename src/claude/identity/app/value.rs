//! The account in a stored value of the page.
//!
//! The page stores objects in the form its JavaScript engine writes them: one tag byte per
//! value, then what that kind of value needs. This reader knows the tags a plain data object
//! is made of and gives up on anything else. Every length is checked against what is left of
//! the bytes before it is used.

use super::varint;

/// The key `account`, as a one-byte string of seven characters, with an object after it.
const MARK: &[u8] = b"\"\x07accounto";
/// How deep objects and lists may sit inside each other.
const MAX_DEPTH: usize = 64;
const MAX_EMAIL: usize = 320;
const MAX_NAME: usize = 200;

/// What the page says about one account. Nothing else of a value is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Account {
    pub uuid: String,
    pub email: String,
    pub full_name: Option<String>,
    pub display_name: Option<String>,
    /// The id of each organization the account is a member of, with its name.
    pub organizations: Vec<(String, Option<String>)>,
}

/// Every account described in `bytes`, in the order they are in it.
pub(super) fn accounts(bytes: &[u8], each: &mut impl FnMut(Account)) {
    let mut from = 0;
    while let Some(found) = find(&bytes[from..]) {
        // The object starts at the last byte of the mark.
        let start = from + found + MARK.len() - 1;
        let mut reader = Reader {
            bytes: &bytes[start..],
        };
        if let Some(Value::Object(fields)) = reader.value(0)
            && let Some(account) = account(&fields)
        {
            each(account);
        }
        from = start;
    }
}

fn find(bytes: &[u8]) -> Option<usize> {
    bytes.windows(MARK.len()).position(|window| window == MARK)
}

fn account(fields: &[(String, Value)]) -> Option<Account> {
    let uuid = whole_id(text(fields, "uuid")?)?;
    let email = clean(text(fields, "email_address")?, MAX_EMAIL)
        .filter(|email| email.contains('@') && !email.contains(char::is_whitespace))?;
    let name = |key: &str| text(fields, key).and_then(|name| clean(name, MAX_NAME));
    let mut organizations: Vec<(String, Option<String>)> = Vec::new();
    if let Some(Value::List(memberships)) = field(fields, "memberships") {
        for membership in memberships {
            let Value::Object(membership) = membership else {
                continue;
            };
            let Some(Value::Object(organization)) = field(membership, "organization") else {
                continue;
            };
            let Some(id) = text(organization, "uuid").and_then(whole_id) else {
                continue;
            };
            if organizations.iter().all(|(known, _)| *known != id) {
                let name = text(organization, "name").and_then(|name| clean(name, MAX_NAME));
                organizations.push((id, name));
            }
        }
    }
    Some(Account {
        uuid,
        email,
        full_name: name("full_name"),
        display_name: name("display_name"),
        organizations,
    })
}

fn field<'a>(fields: &'a [(String, Value)], key: &str) -> Option<&'a Value> {
    fields
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value)
}

fn text<'a>(fields: &'a [(String, Value)], key: &str) -> Option<&'a str> {
    match field(fields, key)? {
        Value::Text(text) => Some(text),
        _ => None,
    }
}

/// An id in the usual form of five groups of hex digits, in lowercase.
fn whole_id(text: &str) -> Option<String> {
    let well_formed = text.len() == 36
        && text.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        });
    well_formed.then(|| text.to_ascii_lowercase())
}

/// A text fit to show: not empty, not too long, and without control characters.
fn clean(text: &str, longest: usize) -> Option<String> {
    let text = text.trim();
    let fits =
        !text.is_empty() && text.chars().count() <= longest && !text.chars().any(char::is_control);
    fits.then(|| text.to_string())
}

enum Value {
    Text(String),
    Object(Vec<(String, Value)>),
    List(Vec<Value>),
    /// A number, a date, true, false, nothing: read past, not kept.
    Other,
}

struct Reader<'a> {
    bytes: &'a [u8],
}

impl Reader<'_> {
    fn byte(&mut self) -> Option<u8> {
        let (&byte, rest) = self.bytes.split_first()?;
        self.bytes = rest;
        Some(byte)
    }

    fn take(&mut self, length: usize) -> Option<&[u8]> {
        if length > self.bytes.len() {
            return None;
        }
        let (taken, rest) = self.bytes.split_at(length);
        self.bytes = rest;
        Some(taken)
    }

    fn number(&mut self) -> Option<u64> {
        let (value, rest) = varint(self.bytes)?;
        self.bytes = rest;
        Some(value)
    }

    fn length(&mut self) -> Option<usize> {
        usize::try_from(self.number()?).ok()
    }

    /// The next tag. Zero bytes before it only line the value up.
    fn tag(&mut self) -> Option<u8> {
        loop {
            let tag = self.byte()?;
            if tag != 0 {
                return Some(tag);
            }
        }
    }

    fn value(&mut self, depth: usize) -> Option<Value> {
        let tag = self.tag()?;
        self.tagged(tag, depth)
    }

    fn tagged(&mut self, tag: u8, depth: usize) -> Option<Value> {
        if depth > MAX_DEPTH {
            return None;
        }
        Some(match tag {
            b'o' => Value::Object(self.pairs(b'{', depth)?),
            b'A' => {
                let length = self.number()?;
                let mut items = Vec::new();
                for _ in 0..length {
                    items.push(self.value(depth + 1)?);
                }
                // A list can carry named values after its items; they are read past.
                self.pairs(b'$', depth)?;
                self.number()?;
                Value::List(items)
            }
            b'a' => {
                self.number()?;
                let items = self.pairs(b'@', depth)?;
                self.number()?;
                Value::List(items.into_iter().map(|(_, value)| value).collect())
            }
            b'"' => {
                let length = self.length()?;
                Value::Text(self.take(length)?.iter().copied().map(char::from).collect())
            }
            b'c' => {
                let length = self.length()?;
                let bytes = self.take(length)?;
                if bytes.len() % 2 != 0 {
                    return None;
                }
                let units: Vec<u16> = bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| u16::from_le_bytes(*pair))
                    .collect();
                Value::Text(String::from_utf16_lossy(&units))
            }
            b'S' => {
                let length = self.length()?;
                Value::Text(String::from_utf8_lossy(self.take(length)?).into_owned())
            }
            b'I' | b'U' | b'^' => {
                self.number()?;
                Value::Other
            }
            b'N' | b'D' => {
                self.take(8)?;
                Value::Other
            }
            b'T' | b'F' | b'_' | b'0' | b'-' => Value::Other,
            _ => return None,
        })
    }

    /// Keys with their values up to the tag `end`, and the count that follows it.
    fn pairs(&mut self, end: u8, depth: usize) -> Option<Vec<(String, Value)>> {
        let mut pairs = Vec::new();
        loop {
            let tag = self.tag()?;
            if tag == end {
                self.number()?;
                return Some(pairs);
            }
            let key = match self.tagged(tag, depth + 1)? {
                Value::Text(key) => key,
                // A number as key: a place in a list.
                Value::Other => String::new(),
                Value::Object(_) | Value::List(_) => return None,
            };
            pairs.push((key, self.value(depth + 1)?));
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::files::tests::put_varint;
    use super::*;

    pub fn one_byte(text: &str, out: &mut Vec<u8>) {
        out.push(b'"');
        put_varint(text.len() as u64, out);
        out.extend_from_slice(text.as_bytes());
    }

    fn two_byte(text: &str, out: &mut Vec<u8>) {
        let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        // The engine lines a two-byte string up on an even offset.
        out.push(0);
        out.push(b'c');
        put_varint(units.len() as u64, out);
        out.extend_from_slice(&units);
    }

    fn pair(key: &str, value: &str, out: &mut Vec<u8>) {
        one_byte(key, out);
        one_byte(value, out);
    }

    fn end_object(count: u64, out: &mut Vec<u8>) {
        out.push(b'{');
        put_varint(count, out);
    }

    /// A stored value as the page writes it: a header, then an object with an `account` in
    /// it, with more around it than the reader needs.
    pub fn stored(
        uuid: &str,
        email: &str,
        full_name: &str,
        organizations: &[(&str, &str)],
    ) -> Vec<u8> {
        let mut out = vec![0xff, 0x11, 0xff, 0x0f, b'o'];
        one_byte("account", &mut out);
        out.push(b'o');
        pair("tagged_id", "user_01", &mut out);
        pair("uuid", uuid, &mut out);
        pair("email_address", email, &mut out);
        one_byte("full_name", &mut out);
        two_byte(full_name, &mut out);
        pair("display_name", "Sam", &mut out);
        one_byte("is_verified", &mut out);
        out.push(b'T');
        one_byte("created_at", &mut out);
        out.push(b'D');
        out.extend_from_slice(&1.5f64.to_le_bytes());
        one_byte("memberships", &mut out);
        out.push(b'A');
        put_varint(organizations.len() as u64, &mut out);
        for (id, name) in organizations {
            out.push(b'o');
            one_byte("organization", &mut out);
            out.push(b'o');
            one_byte("id", &mut out);
            out.extend_from_slice(&[b'I', 0x92, 0x03]);
            pair("uuid", id, &mut out);
            pair("name", name, &mut out);
            one_byte("settings", &mut out);
            out.push(b'o');
            one_byte("seats", &mut out);
            out.extend_from_slice(&[b'U', 5]);
            one_byte("parent", &mut out);
            out.push(b'0');
            end_object(2, &mut out);
            end_object(4, &mut out);
            pair("role", "admin", &mut out);
            end_object(2, &mut out);
        }
        out.push(b'$');
        put_varint(0, &mut out);
        put_varint(organizations.len() as u64, &mut out);
        end_object(8, &mut out);
        end_object(1, &mut out);
        out
    }

    const A: &str = "4ae0810a-55d1-4e5e-bd6a-3be83c7fd641";
    const ORG: &str = "697ca3f8-0000-4000-8000-000000000001";
    const ORG_2: &str = "3ab1ac9b-0000-4000-8000-000000000002";

    fn found(bytes: &[u8]) -> Vec<Account> {
        let mut found = Vec::new();
        accounts(bytes, &mut |account| found.push(account));
        found
    }

    #[test]
    fn an_account_is_read_with_its_names_and_organizations() {
        let bytes = stored(
            A,
            "me@work.test",
            "Sam Exämple \u{1F600}",
            &[(ORG, "Work Org"), (ORG_2, "Home")],
        );
        assert_eq!(
            found(&bytes),
            vec![Account {
                uuid: A.to_string(),
                email: "me@work.test".to_string(),
                full_name: Some("Sam Exämple \u{1F600}".to_string()),
                display_name: Some("Sam".to_string()),
                organizations: vec![
                    (ORG.to_string(), Some("Work Org".to_string())),
                    (ORG_2.to_string(), Some("Home".to_string())),
                ],
            }]
        );
    }

    #[test]
    fn a_one_byte_name_is_latin_1() {
        let mut out = Vec::new();
        one_byte("account", &mut out);
        out.push(b'o');
        pair("uuid", A, &mut out);
        pair("email_address", "me@work.test", &mut out);
        one_byte("full_name", &mut out);
        out.extend_from_slice(&[b'"', 4, b'Z', b'o', 0xeb, b'!']);
        end_object(3, &mut out);
        let account = found(&out).remove(0);
        assert_eq!(account.full_name.as_deref(), Some("Zoë!"));
        assert_eq!(account.display_name, None);
        assert!(account.organizations.is_empty());
    }

    #[test]
    fn an_account_without_a_whole_id_or_an_address_is_not_one() {
        assert!(found(&stored("4ae0810a", "me@work.test", "Sam", &[])).is_empty());
        assert!(found(&stored(A, "no address", "Sam", &[])).is_empty());
        assert!(found(&stored(A, "me-at-work.test", "Sam", &[])).is_empty());
        // An organization without a whole id is left out; the account stays.
        let account = found(&stored(A, "me@work.test", "Sam", &[("org-1", "Work")])).remove(0);
        assert!(account.organizations.is_empty());
    }

    #[test]
    fn an_unknown_tag_ends_that_account_and_the_next_one_is_still_found() {
        let mut bytes = Vec::new();
        one_byte("account", &mut bytes);
        bytes.push(b'o');
        pair("uuid", A, &mut bytes);
        one_byte("odd", &mut bytes);
        bytes.push(b'~');
        pair("email_address", "lost@work.test", &mut bytes);
        end_object(3, &mut bytes);
        bytes.extend_from_slice(&stored(A, "me@work.test", "Sam", &[]));
        let found = found(&bytes);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].email, "me@work.test");
    }

    #[test]
    fn a_value_that_is_cut_short_gives_nothing_and_does_not_panic() {
        let bytes = stored(A, "me@work.test", "Sam Example", &[(ORG, "Work Org")]);
        // The last two bytes close the object around the account.
        for cut in 0..bytes.len() - 2 {
            assert!(found(&bytes[..cut]).is_empty(), "cut at {cut}");
        }
    }

    #[test]
    fn a_length_larger_than_what_is_left_gives_nothing() {
        for tag in *b"\"cSAa" {
            let mut bytes = Vec::new();
            one_byte("account", &mut bytes);
            bytes.push(b'o');
            pair("uuid", A, &mut bytes);
            one_byte("email_address", &mut bytes);
            bytes.push(tag);
            put_varint(u64::MAX, &mut bytes);
            bytes.extend_from_slice(b"me@work.test");
            assert!(found(&bytes).is_empty(), "tag {}", tag as char);
        }
    }

    #[test]
    fn objects_that_sit_too_deep_are_given_up() {
        let mut bytes = Vec::new();
        one_byte("account", &mut bytes);
        for _ in 0..10_000 {
            bytes.push(b'o');
            one_byte("a", &mut bytes);
        }
        assert!(found(&bytes).is_empty());
    }

    #[test]
    fn a_name_with_control_characters_is_left_out() {
        let account = found(&stored(A, "me@work.test", "Sam\u{1b}[31m", &[])).remove(0);
        assert_eq!(account.full_name, None);
    }
}
