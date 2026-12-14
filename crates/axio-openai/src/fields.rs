//! Decoding constraints shared by event fields and terminal snapshots.

use std::borrow::Cow;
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

/// The most output items in one reply, and the most summary parts in one
/// reasoning item.
pub(super) const ITEM_LIMIT: usize = 64;

pub(super) fn outputs<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    bounded::<ITEM_LIMIT, _, _>(deserializer)
}

// A message has one content part. Two leave room to reject the second
// after it is read.
pub(super) fn content<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    bounded::<2, _, _>(deserializer)
}

/// A list of at most `N` records, where null means none.
pub(super) fn nullable<'de, const N: usize, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct List<const M: usize, U>(Vec<U>);

    impl<'de, const M: usize, U: Deserialize<'de>> Deserialize<'de> for List<M, U> {
        fn deserialize<E: Deserializer<'de>>(deserializer: E) -> Result<Self, E::Error> {
            bounded::<M, _, _>(deserializer).map(List)
        }
    }

    Ok(Option::<List<N, T>>::deserialize(deserializer)?.map_or_else(Vec::new, |list| list.0))
}

// Bound the collection before deserializing any additional items.
fn bounded<'de, const N: usize, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct Snapshot<const N: usize, T>(PhantomData<T>);

    impl<'de, const N: usize, T: Deserialize<'de>> Visitor<'de> for Snapshot<N, T> {
        type Value = Vec<T>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a bounded snapshot")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<T>, A::Error> {
            let mut items = Vec::new();
            while items.len() < N {
                let Some(Object(item)) = seq.next_element()? else {
                    return Ok(items);
                };
                // Most snapshots hold one item; grow normally after that.
                if items.capacity() == 0 {
                    items.reserve_exact(1);
                }
                items.push(item);
            }
            if seq.next_element::<de::IgnoredAny>()?.is_some() {
                return Err(de::Error::custom("unexpected extra item"));
            }
            Ok(items)
        }
    }

    deserializer.deserialize_seq(Snapshot::<N, T>(PhantomData))
}

// Compare repeated snapshots without storing the transcript. This detects
// inconsistencies, not forgery. Feed identical units regardless of delta
// splits. A 64-bit FNV-1a digest keeps every snapshot record small.
#[derive(PartialEq)]
pub(super) struct Text {
    pub(super) bytes: usize,
    digest: u64,
}

impl Default for Text {
    fn default() -> Self {
        Self {
            bytes: 0,
            digest: 0xcbf2_9ce4_8422_2325,
        }
    }
}

impl Text {
    pub(super) fn append(&mut self, value: &str) {
        self.bytes += value.len();
        for byte in value.bytes() {
            self.digest = (self.digest ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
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

/// A string field that borrows from the frame unless it has escapes.
#[derive(serde::Deserialize)]
pub(super) struct Str<'a>(#[serde(borrow)] pub(super) Cow<'a, str>);
