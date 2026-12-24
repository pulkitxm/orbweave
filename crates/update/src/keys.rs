use crate::manifest::Key;

pub const CURRENT_KEY_ID: &str = "2026a";
pub const NEXT_KEY_ID: &str = "2027a";

pub const KEYS: &[Key] = &[];

pub fn embedded() -> &'static [Key] {
    KEYS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_keys_use_the_planned_ids_and_uncompressed_points() {
        for (id, point) in KEYS {
            assert!([CURRENT_KEY_ID, NEXT_KEY_ID].contains(id), "unexpected key id {id}");
            assert_eq!(point[0], 0x04, "{id} is not an uncompressed point");
        }
        let mut ids: Vec<&str> = KEYS.iter().map(|(id, _)| *id).collect();
        ids.dedup();
        assert_eq!(ids.len(), KEYS.len());
    }
}
