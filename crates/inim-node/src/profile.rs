//! Profiles (spec §5.4; p3-binding §8): a NIP-01 kind-0 event signed by
//! the npub, carried in MLS as a Marmot app event of kind 30078 with tag
//! `["d", "inim.profile.v1"]`. Self-declared: shown marked unverified, with
//! the npub fingerprint, unless the user set a petname.
//!
//! From Phase 4 WP4 patch B1 the text fields follow the one text rule of
//! names and notes (ADR-005 "Text fields", `inim_wire::text`): `name` and
//! `display_name` as names (≤ 64 characters, ≤ 256 bytes, one line),
//! `about` as a note (≤ 256 characters, ≤ 1 024 bytes, line feeds kept).
//! The own core removes refused code points before it signs ([`sign`]); a
//! received profile that still holds one is refused ([`verify`],
//! `profile_field_text`) and so ignored; an empty text counts as absent.

use k256::schnorr::SigningKey;
use nostr::prelude::{Event, Kind, PublicKey, Signature, Timestamp, UnsignedEvent};
use serde_json::{Map, Value};

use inim_wire::text::{self, TextError, TextKind};

use crate::Npub;

/// Kind of INIM's app payloads inside MLS (NIP-78 application data).
pub const INIM_APP_KIND: u64 = 30078;
/// `d` tag of a profile update.
pub const PROFILE_D_TAG: &str = "inim.profile.v1";
/// `d` tag of a message that says nothing to read: it stands where a
/// withdrawn one was, and names it by its transport ids (hex, one a line):
/// whoever has it passes it on to nobody (ADR-021 items 12, 14).
pub const BLANK_D_TAG: &str = "inim.blank.v1";
/// Largest kind-0 event accepted, as JSON bytes.
pub const MAX_PROFILE_EVENT: usize = 2048;
pub const MAX_NAME_CHARS: usize = text::NAME_MAX_CHARS;
pub const MAX_ABOUT_CHARS: usize = text::NOTE_MAX_CHARS;

/// The fields INIM keeps from a kind-0 event; every other field is dropped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileFields {
    pub name: Option<String>,
    pub display_name: Option<String>,
    pub about: Option<String>,
    pub automated: Option<bool>,
}

/// A verified profile: its fields and the signed event as received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub npub: Npub,
    pub created_at: u64,
    pub fields: ProfileFields,
    pub event_json: String,
}

/// Why a kind-0 event was refused (counted; never an error to the sender).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileRefusal {
    TooLarge,
    NotAnEvent,
    WrongKind,
    BadSignature,
    WrongAuthor,
    ContentNotJson,
    FieldType,
    FieldTooLong,
    /// A refused code point (the text rule).
    FieldText,
}

impl ProfileRefusal {
    pub fn as_str(self) -> &'static str {
        match self {
            ProfileRefusal::TooLarge => "profile_too_large",
            ProfileRefusal::NotAnEvent => "profile_not_an_event",
            ProfileRefusal::WrongKind => "profile_wrong_kind",
            ProfileRefusal::BadSignature => "profile_bad_signature",
            ProfileRefusal::WrongAuthor => "profile_wrong_author",
            ProfileRefusal::ContentNotJson => "profile_content_not_json",
            ProfileRefusal::FieldType => "profile_field_type",
            ProfileRefusal::FieldTooLong => "profile_field_too_long",
            ProfileRefusal::FieldText => "profile_field_text",
        }
    }
}

/// One text of a profile under the text rule: refused (`check`) or, when
/// `clean`, cleaned first (the own core before signing).
fn rule(s: &str, kind: TextKind, clean: bool) -> Result<Option<String>, ProfileRefusal> {
    let s = if clean {
        match text::clean(s, kind) {
            Some(c) => c,
            None => return Ok(None),
        }
    } else {
        s.to_owned()
    };
    match text::check(&s, kind) {
        Ok(()) => Ok(Some(s)),
        Err(TextError::Empty) => Ok(None),
        Err(TextError::TooLong) => Err(ProfileRefusal::FieldTooLong),
        Err(TextError::Refused) => Err(ProfileRefusal::FieldText),
    }
}

fn text_field(
    obj: &Map<String, Value>,
    key: &str,
    kind: TextKind,
    clean: bool,
) -> Result<Option<String>, ProfileRefusal> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => rule(s, kind, clean),
        Some(_) => Err(ProfileRefusal::FieldType),
    }
}

/// Parses and verifies a kind-0 event by `author` (the MLS-authenticated
/// sender, or the own npub on import).
pub fn verify(event_json: &str, author: &Npub) -> Result<Profile, ProfileRefusal> {
    verify_with(event_json, author, false)
}

/// [`verify`] with the text fields cleaned instead of refused: for a pasted
/// kind-0 of the own npub, which the core then signs again (ADR-005 "Text
/// fields"). The signature and the author are checked all the same.
pub fn verify_cleaned(event_json: &str, author: &Npub) -> Result<Profile, ProfileRefusal> {
    verify_with(event_json, author, true)
}

fn verify_with(event_json: &str, author: &Npub, clean: bool) -> Result<Profile, ProfileRefusal> {
    if event_json.len() > MAX_PROFILE_EVENT {
        return Err(ProfileRefusal::TooLarge);
    }
    let event = Event::from_json(event_json).map_err(|_| ProfileRefusal::NotAnEvent)?;
    if event.kind != Kind::Metadata {
        return Err(ProfileRefusal::WrongKind);
    }
    if event.verify().is_err() {
        return Err(ProfileRefusal::BadSignature);
    }
    if event.pubkey.to_bytes() != *author {
        return Err(ProfileRefusal::WrongAuthor);
    }
    let fields = parse_content_with(&event.content, clean)?;
    Ok(Profile {
        npub: *author,
        created_at: event.created_at.as_secs(),
        fields,
        event_json: event_json.to_owned(),
    })
}

pub fn parse_content(content: &str) -> Result<ProfileFields, ProfileRefusal> {
    parse_content_with(content, false)
}

fn parse_content_with(content: &str, clean: bool) -> Result<ProfileFields, ProfileRefusal> {
    let v: Value = serde_json::from_str(content).map_err(|_| ProfileRefusal::ContentNotJson)?;
    let Value::Object(obj) = v else {
        return Err(ProfileRefusal::ContentNotJson);
    };
    let automated = match obj.get("automated") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(_) => return Err(ProfileRefusal::FieldType),
    };
    Ok(ProfileFields {
        name: text_field(&obj, "name", TextKind::Name, clean)?,
        display_name: text_field(&obj, "display_name", TextKind::Name, clean)?,
        about: text_field(&obj, "about", TextKind::Note, clean)?,
        automated,
    })
}

/// Content JSON of the fields (only the set ones), each cleaned by the text
/// rule (a field left empty is dropped; one still too long is refused).
pub fn content_of(f: &ProfileFields) -> Result<String, ProfileRefusal> {
    let mut obj = Map::new();
    let mut put = |k: &str, v: &Option<String>, kind: TextKind| -> Result<(), ProfileRefusal> {
        if let Some(s) = v
            && let Some(c) = rule(s, kind, true)?
        {
            obj.insert(k.into(), Value::String(c));
        }
        Ok(())
    };
    put("name", &f.name, TextKind::Name)?;
    put("display_name", &f.display_name, TextKind::Name)?;
    put("about", &f.about, TextKind::Note)?;
    if let Some(b) = f.automated {
        obj.insert("automated".into(), Value::Bool(b));
    }
    Ok(Value::Object(obj).to_string())
}

/// Signs a kind-0 event of `key` with `fields` at `created_at` (seconds):
/// BIP-340 over the NIP-01 event id with the auxiliary randomness `aux`,
/// with the same k256 code that signs account identity proofs (X1).
pub fn sign(
    key: &SigningKey,
    fields: &ProfileFields,
    created_at: u64,
    aux: &[u8; 32],
) -> Result<String, ProfileRefusal> {
    let content = content_of(fields)?;
    let pubkey = PublicKey::from_slice(&key.verifying_key().to_bytes())
        .map_err(|_| ProfileRefusal::BadSignature)?;
    let unsigned = UnsignedEvent::new(
        pubkey,
        Timestamp::from_secs(created_at),
        Kind::Metadata,
        [],
        content,
    );
    let id = unsigned.compute_id();
    let sig = key
        .sign_raw(id.as_bytes(), aux)
        .map_err(|_| ProfileRefusal::BadSignature)?;
    let sig = Signature::from_slice(&sig.to_bytes()).map_err(|_| ProfileRefusal::BadSignature)?;
    let event = unsigned
        .add_signature(sig)
        .map_err(|_| ProfileRefusal::BadSignature)?;
    let json = event
        .try_as_json()
        .map_err(|_| ProfileRefusal::NotAnEvent)?;
    if json.len() > MAX_PROFILE_EVENT {
        return Err(ProfileRefusal::TooLarge);
    }
    Ok(json)
}

/// The npub fingerprint shown next to self-declared names: the first 8 hex
/// digits of the x-only key, grouped 4+4.
pub fn fingerprint(npub: &Npub) -> String {
    let h = hex::encode(&npub[..4]);
    format!("{} {}", &h[..4], &h[4..])
}

/// Where a contact's shown name comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelSource {
    Petname,
    SelfDeclared,
    None,
}

/// A contact's label (p3-binding §8 "Display").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactLabel {
    pub source: LabelSource,
    pub name: Option<String>,
    pub fingerprint: String,
}

impl ContactLabel {
    pub fn render(&self) -> String {
        match (self.source, &self.name) {
            (LabelSource::Petname, Some(n)) => n.clone(),
            (LabelSource::SelfDeclared, Some(n)) => {
                format!("{n} (unverified) [{}]", self.fingerprint)
            }
            _ => format!("[{}]", self.fingerprint),
        }
    }
}

/// `npub` as a nostr public key.
pub fn public_key(npub: &Npub) -> Option<PublicKey> {
    PublicKey::from_slice(npub).ok()
}
