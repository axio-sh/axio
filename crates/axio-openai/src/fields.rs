//! Decoding constraints shared by event fields and terminal snapshots.

use std::borrow::Cow;
use std::hash::{DefaultHasher, Hasher};
use std::marker::PhantomData;

use serde::de::value::MapAccessDeserializer;
use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};

// Derived structs also accept positional JSON arrays. Require named fields
// at every record boundary without buffering an intermediate JSON tree.
pub(super) struct Object<T>(pub(super) T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Record<T>(PhantomData<T>);

        impl<'de, T: Deserialize<'de>> Visitor<'de> for Record<T> {
            type Value = Object<T>;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an object")
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                T::deserialize(MapAccessDeserializer::new(map)).map(Object)
            }
        }

        deserializer.deserialize_map(Record(PhantomData))
    }
}

pub(super) fn optional<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Option::<Object<T>>::deserialize(deserializer)?.map(|v| v.0))
}

// At most one opaque reasoning item and one assistant message. Bound
// the collection before deserializing any additional items.
pub(super) fn snapshot<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct Snapshot<T>(PhantomData<T>);

    impl<'de, T: Deserialize<'de>> Visitor<'de> for Snapshot<T> {
        type Value = Vec<T>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a bounded snapshot")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<T>, A::Error> {
            let mut items = Vec::new();
            while items.len() < 2 {
                let Some(Object(item)) = seq.next_element()? else {
                    return Ok(items);
                };
                items.push(item);
            }
            if seq.next_element::<de::IgnoredAny>()?.is_some() {
                return Err(de::Error::custom("unexpected extra item"));
            }
            Ok(items)
        }
    }

    deserializer.deserialize_seq(Snapshot(PhantomData))
}

// Compare repeated snapshots without storing the transcript. This detects
// inconsistencies, not forgery. Feed identical units regardless of delta splits.
#[derive(Default)]
pub(super) struct Text {
    pub(super) bytes: usize,
    digest: DefaultHasher,
}

impl Text {
    pub(super) fn append(&mut self, value: &str) {
        self.bytes += value.len();
        for byte in value.bytes() {
            self.digest.write_u8(byte);
        }
    }
}

impl PartialEq for Text {
    fn eq(&self, other: &Self) -> bool {
        self.bytes == other.bytes && self.digest.finish() == other.digest.finish()
    }
}

impl<'de> Deserialize<'de> for Text {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        struct Borrowed<'a>(#[serde(borrow)] Cow<'a, str>);

        let mut text = Self::default();
        text.append(&Borrowed::deserialize(deserializer)?.0);
        Ok(text)
    }
}
