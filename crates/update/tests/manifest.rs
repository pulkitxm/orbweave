mod common;

use common::{test_keys, vector};
use orbweave_update::manifest::{self, Channel, Kind, Target, VerifyError, canonical, is_canonical, verify};

#[test]
fn a_valid_envelope_verifies_and_parses() {
    let verified = verify(&vector("valid.json"), &test_keys()).unwrap();
    assert_eq!(verified.key_id, "test1");
    let payload = verified.payload;
    assert_eq!(payload.build, 42);
    assert_eq!(payload.channel, Channel::Stable);
    assert_eq!(payload.version, "0.4.2");
    assert_eq!(payload.rollout_percent, 100);
    assert_eq!(payload.min_os.macos.as_deref(), Some("26.0"));
    assert_eq!(payload.artifacts.len(), 7);
    let mac = payload.artifact(Target::MacosUniversal, Kind::AppZip).unwrap();
    assert!(mac.url.starts_with(manifest::ARTIFACT_URL_PREFIX));
    assert_eq!(mac.signer, None);
    assert!(payload.artifact(Target::MacosUniversal, Kind::Msi).is_none());
    assert!(is_canonical(&verified.payload_bytes));
}

#[test]
fn signatures_cover_the_exact_payload_bytes() {
    assert_eq!(verify(&vector("tampered.json"), &test_keys()), Err(VerifyError::BadSignature));
}

#[test]
fn unknown_key_ids_are_ignored() {
    assert_eq!(verify(&vector("unknown-key-only.json"), &test_keys()), Err(VerifyError::BadSignature));
    assert_eq!(verify(&vector("valid.json"), &[]), Err(VerifyError::BadSignature));
}

#[test]
fn one_good_signature_is_enough() {
    assert_eq!(verify(&vector("bad-and-good.json"), &test_keys()).unwrap().payload.build, 42);
}

#[test]
fn malformed_envelopes_are_rejected_before_parsing() {
    assert!(matches!(verify(&vector("bad-base64.json"), &test_keys()), Err(VerifyError::Envelope(_))));
    assert!(matches!(verify(&vector("oversize.json"), &test_keys()), Err(VerifyError::Oversize(_))));
    assert_eq!(verify(&vector("short-signature.json"), &test_keys()), Err(VerifyError::BadSignature));
    assert!(matches!(verify(b"not json", &test_keys()), Err(VerifyError::Envelope(_))));
    assert!(matches!(verify(b"[]", &test_keys()), Err(VerifyError::Envelope(_))));
    assert!(matches!(verify(br#"{"payload":"e30=","signatures":{}}"#, &test_keys()), Err(VerifyError::Envelope(_))));
}

#[test]
fn unknown_envelope_and_signature_fields_are_ignored() {
    assert_eq!(verify(&vector("extra-fields.json"), &test_keys()).unwrap().payload.build, 42);
}

#[test]
fn a_validly_signed_non_canonical_payload_is_accepted() {
    let verified = verify(&vector("noncanonical.json"), &test_keys()).unwrap();
    assert_eq!(verified.payload.build, 42);
    assert!(!is_canonical(&verified.payload_bytes));
}

#[test]
fn an_unknown_schema_is_reported_after_the_signature_passes() {
    let error = verify(&vector("schema-2.json"), &test_keys()).unwrap_err();
    assert!(matches!(error, VerifyError::UnsupportedSchema(_)));
    assert_eq!(error.code(), "unsupported_schema");
}

#[test]
fn the_canonical_form_matches_the_node_serializer() {
    let text = String::from_utf8(vector("canonical.txt")).unwrap();
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(canonical(&value).unwrap(), text);
    let verified = verify(&vector("valid.json"), &test_keys()).unwrap();
    assert_eq!(verified.payload_bytes, text.as_bytes());
}

#[test]
fn every_fixture_carries_only_the_test_key() {
    let keys = test_keys();
    assert_eq!(keys.len(), 1);
    assert_ne!(keys[0].0, orbweave_update::keys::CURRENT_KEY_ID);
    assert!(orbweave_update::keys::KEYS.iter().all(|(_, point)| *point != keys[0].1));
}
