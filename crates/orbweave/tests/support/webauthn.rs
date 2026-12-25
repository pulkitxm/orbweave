use orbweave_sys::base64::{decode, encode_url};
use orbweave_sys::sha256;
use serde_json::{Value, json};

pub type SignatureCheck<'a> = &'a dyn Fn(&[u8; 65], &[u8], &[u8]) -> bool;

#[derive(Debug, Clone, PartialEq)]
enum Item {
    Number(i64),
    Bytes(Vec<u8>),
    Text(String),
    Map(Vec<(Item, Item)>),
}

struct Reader<'a> {
    left: &'a [u8],
}

impl Reader<'_> {
    fn take(&mut self, count: usize) -> Result<Vec<u8>, String> {
        let (head, tail) = self.left.split_at_checked(count).ok_or("the CBOR data ends too soon")?;
        self.left = tail;
        Ok(head.to_vec())
    }

    fn item(&mut self) -> Result<Item, String> {
        let first = self.take(1)?[0];
        let argument = match first & 0x1f {
            small @ 0..=23 => u64::from(small),
            24 => u64::from(self.take(1)?[0]),
            25 => self.take(2)?.iter().fold(0, |sum, byte| sum << 8 | u64::from(*byte)),
            _ => return Err("this CBOR length is not expected here".into()),
        };
        let count = usize::try_from(argument).map_err(|error| error.to_string())?;
        let number = i64::try_from(argument).map_err(|error| error.to_string())?;
        match first >> 5 {
            0 => Ok(Item::Number(number)),
            1 => Ok(Item::Number(-1 - number)),
            2 => self.take(count).map(Item::Bytes),
            3 => String::from_utf8(self.take(count)?).map(Item::Text).map_err(|error| error.to_string()),
            5 => (0..count).map(|_| Ok((self.item()?, self.item()?))).collect::<Result<_, String>>().map(Item::Map),
            kind => Err(format!("CBOR type {kind} is not expected here")),
        }
    }
}

fn whole_item(bytes: &[u8]) -> Result<Item, String> {
    let mut reader = Reader { left: bytes };
    let item = reader.item()?;
    if reader.left.is_empty() { Ok(item) } else { Err("bytes follow the CBOR item".into()) }
}

impl Item {
    fn get(&self, key: &Item) -> Result<&Item, String> {
        let Item::Map(pairs) = self else {
            return Err("not a map".into());
        };
        pairs.iter().find(|(name, _)| name == key).map(|(_, value)| value).ok_or_else(|| format!("{key:?} is missing"))
    }

    fn bytes(&self) -> Result<&[u8], String> {
        if let Item::Bytes(bytes) = self { Ok(bytes) } else { Err("not bytes".into()) }
    }
}

fn text(name: &str) -> Item {
    Item::Text(name.into())
}

fn ensure(ok: bool, message: &str) -> Result<(), String> {
    if ok { Ok(()) } else { Err(message.into()) }
}

pub fn field(value: &Value, name: &str) -> Result<Vec<u8>, String> {
    let raw = value.get(name).and_then(Value::as_str).ok_or_else(|| format!("{name} is missing"))?;
    let bytes = decode(raw).map_err(|error| format!("{name}: {error}"))?;
    ensure(encode_url(&bytes) == raw, "not base64url without padding")?;
    Ok(bytes)
}

pub struct Site<'a> {
    pub rp: &'a str,
    pub origin: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub credential: String,
    pub user: Vec<u8>,
    pub public: [u8; 65],
    pub count: u32,
}

impl Site<'_> {
    fn check_client(&self, bytes: &[u8], kind: &str, challenge: &[u8]) -> Result<(), String> {
        let client: Value = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        let wanted = json!({ "type": kind, "challenge": encode_url(challenge), "origin": self.origin, "crossOrigin": false });
        ensure(client == wanted, "the client data does not match the request")
    }

    fn check_data(&self, data: &[u8], flags: u8) -> Result<u32, String> {
        ensure(data.len() >= 37, "the authenticator data is too short")?;
        ensure(data[..32] == sha256(self.rp.as_bytes()), "the relying party hash is wrong")?;
        ensure(data[32] == flags, "the flags are wrong")?;
        Ok(u32::from_be_bytes([data[33], data[34], data[35], data[36]]))
    }

    pub fn registered(&self, value: &Value, challenge: &[u8], user: &[u8]) -> Result<Account, String> {
        self.check_client(&field(value, "clientDataJSON")?, "webauthn.create", challenge)?;
        let object = whole_item(&field(value, "attestationObject")?)?;
        ensure(object.get(&text("fmt"))? == &text("none"), "the attestation format is not none")?;
        ensure(object.get(&text("attStmt"))? == &Item::Map(Vec::new()), "the attestation statement is not empty")?;
        let data = object.get(&text("authData"))?.bytes()?;
        let count = self.check_data(data, 0x41)?;
        let (device, rest) = data[37..].split_at_checked(16).ok_or("no authenticator id")?;
        ensure(device.iter().all(|byte| *byte == 0), "the authenticator id is not empty")?;
        let (length, rest) = rest.split_at_checked(2).ok_or("no credential length")?;
        let length = usize::from(u16::from_be_bytes([length[0], length[1]]));
        let (credential, key) = rest.split_at_checked(length).ok_or("no credential id")?;
        ensure(encode_url(credential) == value["id"], "the credential id does not match")?;
        let key = whole_item(key)?;
        for (name, wanted) in [(1, 2), (3, -7), (-1, 1)] {
            ensure(key.get(&Item::Number(name))? == &Item::Number(wanted), "the key is not ES256 on P-256")?;
        }
        let mut public = [4u8; 65];
        for (name, place) in [(-2, 1..33), (-3, 33..65)] {
            let part = key.get(&Item::Number(name))?.bytes()?;
            ensure(part.len() == 32, "a coordinate does not have 32 bytes")?;
            public[place].copy_from_slice(part);
        }
        ensure(field(value, "authenticatorData")? == data, "the two copies of the authenticator data differ")?;
        ensure(field(value, "publicKey")?.ends_with(&public), "the two copies of the public key differ")?;
        Ok(Account { credential: encode_url(credential), user: user.to_vec(), public, count })
    }

    pub fn signed_in(&self, value: &Value, challenge: &[u8], account: &mut Account, check: SignatureCheck<'_>) -> Result<(), String> {
        ensure(value["id"] == json!(account.credential), "another credential answered")?;
        ensure(field(value, "userHandle")? == account.user, "another user answered")?;
        let client = field(value, "clientDataJSON")?;
        self.check_client(&client, "webauthn.get", challenge)?;
        let data = field(value, "authenticatorData")?;
        ensure(data.len() == 37, "the authenticator data has extra bytes")?;
        let count = self.check_data(&data, 0x01)?;
        ensure(count > account.count, "the sign counter did not grow")?;
        let mut message = data;
        message.extend_from_slice(&sha256(&client));
        ensure(check(&account.public, &message, &field(value, "signature")?), "the signature is wrong")?;
        account.count = count;
        Ok(())
    }
}
