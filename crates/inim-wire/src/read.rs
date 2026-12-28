//! `inim.read.v1`, the read receipt (spec §8.2; Phase 5 patch P5.5): the
//! messages of its receiver that its sender has read. A payload inside MLS
//! like those of the transport (ADR-003), told only in the conversation of
//! the two.

use inim_cbor::{Map, Value};

use crate::contact::{
    CONTACT_VERSION, ContactError, Fields, Result, payload_content, payload_value, put,
};

/// `d` tag of a read receipt.
pub const D_TAG_READ: &str = "inim.read.v1";
/// So many bytes of a message's app event id name it: it is looked for among
/// the receiver's own messages of one group.
pub const READ_ID: usize = 8;
/// The most messages one receipt names.
pub const MAX_READ: usize = 256;
/// The longest group id taken (Marmot's are 16 bytes, MLS allows more).
const MAX_GROUP_ID: usize = 64;

/// `{v, g?, m}`: `g` the group the messages are of, left out for the
/// conversation the receipt is told in; `m` the beginnings of their ids, one
/// after the other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Read {
    pub group: Option<Vec<u8>>,
    pub ids: Vec<[u8; READ_ID]>,
}

impl Read {
    fn to_value(&self) -> Result<Value> {
        self.check()?;
        let mut m = Map::new();
        put(&mut m, "v", Value::Uint(CONTACT_VERSION));
        if let Some(g) = &self.group {
            put(&mut m, "g", Value::Bytes(g.clone()));
        }
        put(&mut m, "m", Value::Bytes(self.ids.concat()));
        Ok(Value::Map(m))
    }

    fn check(&self) -> Result<()> {
        if self.ids.is_empty() || self.ids.len() > MAX_READ {
            return Err(ContactError::Shape("m"));
        }
        if self
            .group
            .as_ref()
            .is_some_and(|g| g.is_empty() || g.len() > MAX_GROUP_ID)
        {
            return Err(ContactError::Shape("g"));
        }
        Ok(())
    }

    /// The content of the Marmot app event: base64url (no padding) of the
    /// CBOR map.
    pub fn to_content(&self) -> Result<String> {
        payload_content(&self.to_value()?)
    }

    pub fn from_content(content: &str) -> Result<Self> {
        let v = payload_value(content)?;
        let f = Fields::new(&v, &["g", "m"], true)?;
        let group = match f.get("g") {
            None => None,
            Some(g) => Some(g.as_bytes().ok_or(ContactError::Shape("g"))?.to_vec()),
        };
        let m = f
            .get("m")
            .and_then(Value::as_bytes)
            .ok_or(ContactError::Shape("m"))?;
        let (ids, rest) = m.as_chunks::<READ_ID>();
        if !rest.is_empty() {
            return Err(ContactError::Shape("m"));
        }
        let r = Read {
            group,
            ids: ids.to_vec(),
        };
        r.check()?;
        Ok(r)
    }
}
