//! A compiled scene as bytes, and back (`scenes::scene_cache` keeps them on disk).
//!
//! Every type a `Scene` is made of derives serde's `Serialize`/`Deserialize`, so a field added to
//! one is written and read without anyone remembering to: the format below is the only code of
//! its own. It is compact and not self-describing: integers as LEB128 (zig-zag for the signed),
//! floats by their bits (a NaN comes back the same NaN), a length before each list and text, an
//! enum's variant by its number, a struct's fields in order with nothing between them.
//!
//! What is shared in memory comes back shared: an expression node held by many (`Kid`) and an
//! `Arc` written with `shared` are written once, the first time they are met (after what they hold,
//! so the reader makes them in the same order), and by their number after that. A name the scene
//! keeps as `&'static str` comes back interned (`scene::intern`), as the compiler leaves it.
//! A map is written in the order of its keys' bytes: the same scene gives the same bytes.

use serde::de::{self, DeserializeSeed, IntoDeserializer, Visitor};
use serde::ser::{self, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Debug)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}
impl ser::Error for Error {
    fn custom<T: std::fmt::Display>(m: T) -> Self {
        Error(m.to_string())
    }
}
impl de::Error for Error {
    fn custom<T: std::fmt::Display>(m: T) -> Self {
        Error(m.to_string())
    }
}

type R<T> = Result<T, Error>;

// ── what is shared ─────────────────────────────────────────────

/// While a scene is written: each shared thing met, by its address, and its number. While one is
/// read: each made, by its number.
#[derive(Default)]
struct Tables {
    out: HashMap<usize, u32>,
    out_next: u32,
    kids_in: Vec<crate::scene::Kid>,
    arcs_in: Vec<Box<dyn std::any::Any>>,
}

thread_local! {
    static TABLES: RefCell<Option<Tables>> = const { RefCell::new(None) };
}

fn with_tables<T>(f: impl FnOnce(&mut Tables) -> T) -> T {
    TABLES.with(|t| f(t.borrow_mut().as_mut().expect("a scene is being written or read (scene_disk)")))
}

/// Runs `f` with fresh tables, and lets them go after (also if it fails).
fn tabled<T>(f: impl FnOnce() -> T) -> T {
    struct Gone;
    impl Drop for Gone {
        fn drop(&mut self) {
            TABLES.with(|t| *t.borrow_mut() = None);
        }
    }
    TABLES.with(|t| *t.borrow_mut() = Some(Tables::default()));
    let _gone = Gone;
    f()
}

// ── paths apart from their folder ───────────────────────────────

/// While a scene is written or read apart from its folder (`scene_cache`: one scene kept for every
/// folder it is read in): the folder's names, each written as a mark in its place (`\u{1}N\u{1}`,
/// `N` its place in the list); while it is read, what each mark is now. And whether a text written
/// already held a mark of its own: then the bytes cannot be read back as they were.
struct Folders {
    names: Vec<String>,
    marked: bool,
}

thread_local! {
    static FOLDERS: RefCell<Option<Folders>> = const { RefCell::new(None) };
}

const MARK: char = '\u{1}';

/// Runs `f` (`to_bytes` or `from_bytes`) with every text naming one of `folders` (at most ten:
/// absolute paths, a path ending where one does) written as a mark, or the marks read back as
/// `folders`. Says whether every text could be written so (none held a mark of its own already).
pub fn apart<T>(folders: &[String], f: impl FnOnce() -> T) -> (T, bool) {
    struct Gone(Option<Folders>);
    impl Drop for Gone {
        fn drop(&mut self) {
            let outer = self.0.take();
            FOLDERS.with(|t| *t.borrow_mut() = outer);
        }
    }
    let names = folders.iter().take(10).cloned().collect();
    let gone = Gone(FOLDERS.with(|t| t.borrow_mut().replace(Folders { names, marked: false })));
    let r = f();
    let marked = FOLDERS.with(|t| t.borrow().as_ref().is_some_and(|f| f.marked));
    drop(gone);
    (r, !marked)
}

/// A letter that goes on a file's or a folder's name: a folder's name followed by one is another
/// folder (`/a/app` is not in `/a/app2`).
fn in_name(c: char) -> bool {
    c.is_alphanumeric() || "._-+~@#%/\\".contains(c)
}

/// `s` with the folders written as marks, if any is in it (longest first: a folder inside another).
fn to_marks(s: &str) -> Option<String> {
    FOLDERS.with(|t| {
        let mut t = t.borrow_mut();
        let f = t.as_mut()?;
        if s.contains(MARK) {
            f.marked = true;
            return None;
        }
        let mut order: Vec<usize> = (0..f.names.len()).filter(|&i| !f.names[i].is_empty() && s.contains(f.names[i].as_str())).collect();
        if order.is_empty() {
            return None;
        }
        order.sort_by_key(|&i| std::cmp::Reverse(f.names[i].len()));
        let mut out = s.to_owned();
        for i in order {
            let name = &f.names[i];
            let mut done = String::with_capacity(out.len());
            let mut rest = out.as_str();
            while let Some(at) = rest.find(name.as_str()) {
                let before = if at > 0 { rest[..at].chars().last() } else { done.chars().last() };
                let after = rest[at + name.len()..].chars().next();
                done.push_str(&rest[..at]);
                if before.is_some_and(in_name) || after.is_some_and(|c| c != '/' && c != '\\' && in_name(c)) {
                    done.push_str(name);
                } else {
                    done.push(MARK);
                    done.push((b'0' + i as u8) as char);
                    done.push(MARK);
                }
                rest = &rest[at + name.len()..];
            }
            done.push_str(rest);
            out = done;
        }
        Some(out)
    })
}

/// `s` with its marks read back as the folders they are now.
fn from_marks(s: &str) -> Option<String> {
    if !s.contains(MARK) {
        return None;
    }
    FOLDERS.with(|t| {
        let t = t.borrow();
        let f = t.as_ref()?;
        let mut out = String::with_capacity(s.len() + 64);
        let mut rest = s;
        while let Some(at) = rest.find(MARK) {
            out.push_str(&rest[..at]);
            let b = rest.as_bytes();
            match (b.get(at + 1), b.get(at + 2)) {
                (Some(d @ b'0'..=b'9'), Some(&m)) if m == MARK as u8 && f.names.get((d - b'0') as usize).is_some() => {
                    out.push_str(&f.names[(d - b'0') as usize]);
                    rest = &rest[at + 3..];
                }
                _ => {
                    out.push(MARK);
                    rest = &rest[at + 1..];
                }
            }
        }
        out.push_str(rest);
        Some(out)
    })
}

/// For `Kid`: whether the node at `address` was already written, and its number.
pub(crate) fn kid_written(address: usize) -> Option<u32> {
    with_tables(|t| t.out.get(&address).copied())
}
/// The node at `address` was just written (after its children): it takes the next number.
pub(crate) fn kid_now_written(address: usize) {
    with_tables(|t| {
        let n = t.out_next;
        t.out_next += 1;
        t.out.insert(address, n);
    })
}
pub(crate) fn kid_read(k: &crate::scene::Kid) {
    with_tables(|t| t.kids_in.push(k.clone()))
}
pub(crate) fn kid_numbered(n: u32) -> Option<crate::scene::Kid> {
    with_tables(|t| t.kids_in.get(n as usize).cloned())
}

/// `#[serde(with = "crate::scene_disk::shared")]` on an `Arc<T>`: written once, given back shared.
pub mod shared {
    use super::*;
    use serde::{Deserialize, Deserializer, Serializer};
    use std::sync::Arc;

    #[derive(serde::Serialize)]
    enum Out<'a, T> {
        New(&'a T),
        Again(u32),
    }
    #[derive(serde::Deserialize)]
    enum In<T> {
        New(T),
        Again(u32),
    }

    pub fn serialize<T: Serialize, S: Serializer>(v: &Arc<T>, s: S) -> Result<S::Ok, S::Error> {
        // Numbered apart from the nodes: addresses of other kinds never meet (a node is not an Arc).
        let address = Arc::as_ptr(v) as *const u8 as usize;
        let key = address | 1 << 63;
        match with_tables(|t| t.out.get(&key).copied()) {
            Some(n) => Out::<T>::Again(n).serialize(s),
            None => {
                let r = Out::New(&**v).serialize(s)?;
                // Arcs have their own count: `arcs_in`'s length while writing too.
                with_tables(|t| {
                    let n = t.arcs_in.len() as u32;
                    t.arcs_in.push(Box::new(()));
                    t.out.insert(key, n);
                });
                Ok(r)
            }
        }
    }

    pub fn deserialize<'de, T: Deserialize<'de> + 'static, D: Deserializer<'de>>(d: D) -> Result<Arc<T>, D::Error> {
        match In::<T>::deserialize(d)? {
            In::New(v) => {
                let a = Arc::new(v);
                with_tables(|t| t.arcs_in.push(Box::new(a.clone())));
                Ok(a)
            }
            In::Again(n) => with_tables(|t| t.arcs_in.get(n as usize).and_then(|b| b.downcast_ref::<Arc<T>>()).cloned()).ok_or_else(|| de::Error::custom("a shared value numbered before it was read")),
        }
    }
}

/// `shared`, for a list of `Arc<T>`.
pub mod shared_each {
    use super::*;
    use serde::{Deserialize, Deserializer, Serializer};
    use std::sync::Arc;

    #[derive(serde::Serialize)]
    struct Out<'a, T: Serialize>(#[serde(with = "super::shared")] &'a Arc<T>);
    #[derive(serde::Deserialize)]
    #[serde(bound(deserialize = "T: Deserialize<'de> + 'static"))]
    struct In<T>(#[serde(with = "super::shared")] Arc<T>);

    pub fn serialize<T: Serialize, S: Serializer>(v: &[Arc<T>], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(v.iter().map(Out))
    }
    pub fn deserialize<'de, T: Deserialize<'de> + 'static, D: Deserializer<'de>>(d: D) -> Result<Vec<Arc<T>>, D::Error> {
        Ok(Vec::<In<T>>::deserialize(d)?.into_iter().map(|a| a.0).collect())
    }
}

// ── writing ─────────────────────────────────────────────────────

pub struct Writer {
    pub out: Vec<u8>,
}

impl Writer {
    #[inline]
    fn varint(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.out.push((v as u8) | 0x80);
            v >>= 7;
        }
        self.out.push(v as u8);
    }
    #[inline]
    fn signed(&mut self, v: i64) {
        self.varint(((v << 1) ^ (v >> 63)) as u64);
    }
    fn len(&mut self, len: Option<usize>) -> R<()> {
        let n = len.ok_or_else(|| Error("a list of unknown length".into()))?;
        self.varint(n as u64);
        Ok(())
    }
}

/// Writes `v` into bytes.
pub fn to_bytes<T: Serialize>(v: &T) -> R<Vec<u8>> {
    tabled(|| {
        let mut w = Writer { out: Vec::with_capacity(1 << 20) };
        v.serialize(&mut w)?;
        Ok(w.out)
    })
}

impl<'a> ser::Serializer for &'a mut Writer {
    type Ok = ();
    type Error = Error;
    type SerializeSeq = Self;
    type SerializeTuple = Self;
    type SerializeTupleStruct = Self;
    type SerializeTupleVariant = Self;
    type SerializeMap = MapWriter<'a>;
    type SerializeStruct = Self;
    type SerializeStructVariant = Self;

    fn serialize_bool(self, v: bool) -> R<()> {
        self.out.push(v as u8);
        Ok(())
    }
    fn serialize_i8(self, v: i8) -> R<()> {
        self.signed(v as i64);
        Ok(())
    }
    fn serialize_i16(self, v: i16) -> R<()> {
        self.signed(v as i64);
        Ok(())
    }
    fn serialize_i32(self, v: i32) -> R<()> {
        self.signed(v as i64);
        Ok(())
    }
    fn serialize_i64(self, v: i64) -> R<()> {
        self.signed(v);
        Ok(())
    }
    fn serialize_u8(self, v: u8) -> R<()> {
        self.out.push(v);
        Ok(())
    }
    fn serialize_u16(self, v: u16) -> R<()> {
        self.varint(v as u64);
        Ok(())
    }
    fn serialize_u32(self, v: u32) -> R<()> {
        self.varint(v as u64);
        Ok(())
    }
    fn serialize_u64(self, v: u64) -> R<()> {
        self.varint(v);
        Ok(())
    }
    fn serialize_u128(self, v: u128) -> R<()> {
        self.out.extend_from_slice(&v.to_le_bytes());
        Ok(())
    }
    fn serialize_i128(self, v: i128) -> R<()> {
        self.out.extend_from_slice(&v.to_le_bytes());
        Ok(())
    }
    fn serialize_f32(self, v: f32) -> R<()> {
        self.out.extend_from_slice(&v.to_bits().to_le_bytes());
        Ok(())
    }
    fn serialize_f64(self, v: f64) -> R<()> {
        self.out.extend_from_slice(&v.to_bits().to_le_bytes());
        Ok(())
    }
    fn serialize_char(self, v: char) -> R<()> {
        self.varint(v as u64);
        Ok(())
    }
    fn serialize_str(self, v: &str) -> R<()> {
        let marked = to_marks(v);
        let v = marked.as_deref().unwrap_or(v);
        self.varint(v.len() as u64);
        self.out.extend_from_slice(v.as_bytes());
        Ok(())
    }
    fn serialize_bytes(self, v: &[u8]) -> R<()> {
        self.varint(v.len() as u64);
        self.out.extend_from_slice(v);
        Ok(())
    }
    fn serialize_none(self) -> R<()> {
        self.out.push(0);
        Ok(())
    }
    fn serialize_some<T: ?Sized + Serialize>(self, v: &T) -> R<()> {
        self.out.push(1);
        v.serialize(self)
    }
    fn serialize_unit(self) -> R<()> {
        Ok(())
    }
    fn serialize_unit_struct(self, _: &'static str) -> R<()> {
        Ok(())
    }
    fn serialize_unit_variant(self, _: &'static str, i: u32, _: &'static str) -> R<()> {
        self.varint(i as u64);
        Ok(())
    }
    fn serialize_newtype_struct<T: ?Sized + Serialize>(self, _: &'static str, v: &T) -> R<()> {
        v.serialize(self)
    }
    fn serialize_newtype_variant<T: ?Sized + Serialize>(self, _: &'static str, i: u32, _: &'static str, v: &T) -> R<()> {
        self.varint(i as u64);
        v.serialize(self)
    }
    fn serialize_seq(self, len: Option<usize>) -> R<Self> {
        self.len(len)?;
        Ok(self)
    }
    fn serialize_tuple(self, _: usize) -> R<Self> {
        Ok(self)
    }
    fn serialize_tuple_struct(self, _: &'static str, _: usize) -> R<Self> {
        Ok(self)
    }
    fn serialize_tuple_variant(self, _: &'static str, i: u32, _: &'static str, _: usize) -> R<Self> {
        self.varint(i as u64);
        Ok(self)
    }
    fn serialize_map(self, len: Option<usize>) -> R<MapWriter<'a>> {
        self.len(len)?;
        Ok(MapWriter { w: self, entries: Vec::new(), key: None })
    }
    /// A map (`HashMap`, `BTreeMap`): its keys first, apart, to put the entries in the order of their
    /// bytes, and then each value written in that order, in place. A value written apart and moved
    /// would number the shared nodes it meets (`Kid`, `shared`) in one order and be read in another:
    /// a node read by its number before the one that makes it (`LazyBranches::nested`, a unit's sites).
    fn collect_map<K: Serialize, V: Serialize, I: IntoIterator<Item = (K, V)>>(self, iter: I) -> R<()> {
        let mut entries = Vec::new();
        for (k, v) in iter {
            let mut w = Writer { out: Vec::new() };
            k.serialize(&mut w)?;
            entries.push((w.out, v));
        }
        self.varint(entries.len() as u64);
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        for (k, v) in entries {
            self.out.extend_from_slice(&k);
            v.serialize(&mut *self)?;
        }
        Ok(())
    }
    fn serialize_struct(self, _: &'static str, _: usize) -> R<Self> {
        Ok(self)
    }
    fn serialize_struct_variant(self, _: &'static str, i: u32, _: &'static str, _: usize) -> R<Self> {
        self.varint(i as u64);
        Ok(self)
    }
    fn is_human_readable(&self) -> bool {
        false
    }
}

macro_rules! compound {
    ($($t:ident :: $m:ident),*) => {$(
        impl ser::$t for &mut Writer {
            type Ok = ();
            type Error = Error;
            fn $m<T: ?Sized + Serialize>(&mut self, v: &T) -> R<()> {
                v.serialize(&mut **self)
            }
            fn end(self) -> R<()> {
                Ok(())
            }
        }
    )*};
}
compound!(SerializeSeq::serialize_element, SerializeTuple::serialize_element, SerializeTupleStruct::serialize_field, SerializeTupleVariant::serialize_field);

impl ser::SerializeStruct for &mut Writer {
    type Ok = ();
    type Error = Error;
    fn serialize_field<T: ?Sized + Serialize>(&mut self, _: &'static str, v: &T) -> R<()> {
        v.serialize(&mut **self)
    }
    fn end(self) -> R<()> {
        Ok(())
    }
}
impl ser::SerializeStructVariant for &mut Writer {
    type Ok = ();
    type Error = Error;
    fn serialize_field<T: ?Sized + Serialize>(&mut self, _: &'static str, v: &T) -> R<()> {
        v.serialize(&mut **self)
    }
    fn end(self) -> R<()> {
        Ok(())
    }
}

/// A map's entries, each written apart and then all in the order of their keys' bytes.
pub struct MapWriter<'a> {
    w: &'a mut Writer,
    entries: Vec<(Vec<u8>, Vec<u8>)>,
    key: Option<Vec<u8>>,
}

impl MapWriter<'_> {
    fn apart<T: ?Sized + Serialize>(&mut self, v: &T) -> R<Vec<u8>> {
        let mut w = Writer { out: Vec::new() };
        v.serialize(&mut w)?;
        Ok(w.out)
    }
}

impl ser::SerializeMap for MapWriter<'_> {
    type Ok = ();
    type Error = Error;
    fn serialize_key<T: ?Sized + Serialize>(&mut self, k: &T) -> R<()> {
        self.key = Some(self.apart(k)?);
        Ok(())
    }
    fn serialize_value<T: ?Sized + Serialize>(&mut self, v: &T) -> R<()> {
        let k = self.key.take().ok_or_else(|| Error("a map's value without its key".into()))?;
        let v = self.apart(v)?;
        self.entries.push((k, v));
        Ok(())
    }
    fn end(mut self) -> R<()> {
        self.entries.sort();
        for (k, v) in self.entries {
            self.w.out.extend_from_slice(&k);
            self.w.out.extend_from_slice(&v);
        }
        Ok(())
    }
}

// ── reading ─────────────────────────────────────────────────────

pub struct Reader<'a> {
    buf: &'a [u8],
    at: usize,
    names: crate::scene::Interner,
}

/// Reads a `T` back from `bytes`; all of them, or it fails.
pub fn from_bytes<T: de::Deserialize<'static>>(bytes: &[u8]) -> R<T> {
    tabled(|| {
        let mut r = Reader { buf: bytes, at: 0, names: Default::default() };
        let v = T::deserialize(&mut r)?;
        if r.at != bytes.len() {
            return Err(Error(format!("{} bytes left after the scene", bytes.len() - r.at)));
        }
        Ok(v)
    })
}

impl<'a> Reader<'a> {
    #[inline]
    fn byte(&mut self) -> R<u8> {
        let b = *self.buf.get(self.at).ok_or_else(|| Error("the bytes end too soon".into()))?;
        self.at += 1;
        Ok(b)
    }
    #[inline]
    fn varint(&mut self) -> R<u64> {
        // Most are one byte (a variant, a short length, a small number).
        if let Some(&b) = self.buf.get(self.at)
            && b < 0x80
        {
            self.at += 1;
            return Ok(b as u64);
        }
        let mut v = 0u64;
        let mut shift = 0;
        loop {
            let b = self.byte()?;
            if shift >= 64 {
                return Err(Error("a number too long".into()));
            }
            v |= ((b & 0x7f) as u64) << shift;
            if b < 0x80 {
                return Ok(v);
            }
            shift += 7;
        }
    }
    #[inline]
    fn signed(&mut self) -> R<i64> {
        let v = self.varint()?;
        Ok(((v >> 1) as i64) ^ -((v & 1) as i64))
    }
    #[inline]
    fn take(&mut self, n: usize) -> R<&'a [u8]> {
        let end = self.at.checked_add(n).filter(|e| *e <= self.buf.len()).ok_or_else(|| Error("the bytes end too soon".into()))?;
        let s = &self.buf[self.at..end];
        self.at = end;
        Ok(s)
    }
    fn len(&mut self) -> R<usize> {
        let n = self.varint()? as usize;
        // Each element takes a byte at least (an empty one may not): a length past what is left
        // is a broken file, not a list to make room for.
        if n > self.buf.len().saturating_sub(self.at).saturating_mul(8).max(1 << 16) {
            return Err(Error("a length longer than the file".into()));
        }
        Ok(n)
    }
    fn str(&mut self) -> R<&'a str> {
        let n = self.len()?;
        std::str::from_utf8(self.take(n)?).map_err(|_| Error("a text that is not UTF-8".into()))
    }
    fn int<T: TryFrom<u64>>(&mut self) -> R<T> {
        T::try_from(self.varint()?).map_err(|_| Error("a number out of its range".into()))
    }
    fn sint<T: TryFrom<i64>>(&mut self) -> R<T> {
        T::try_from(self.signed()?).map_err(|_| Error("a number out of its range".into()))
    }
}

struct Seq<'r, 'a> {
    r: &'r mut Reader<'a>,
    left: usize,
}

impl<'r, 'a> de::SeqAccess<'static> for Seq<'r, 'a> {
    type Error = Error;
    fn next_element_seed<T: DeserializeSeed<'static>>(&mut self, seed: T) -> R<Option<T::Value>> {
        if self.left == 0 {
            return Ok(None);
        }
        self.left -= 1;
        seed.deserialize(&mut *self.r).map(Some)
    }
    fn size_hint(&self) -> Option<usize> {
        Some(self.left)
    }
}

impl<'r, 'a> de::MapAccess<'static> for Seq<'r, 'a> {
    type Error = Error;
    fn next_key_seed<K: DeserializeSeed<'static>>(&mut self, seed: K) -> R<Option<K::Value>> {
        if self.left == 0 {
            return Ok(None);
        }
        self.left -= 1;
        seed.deserialize(&mut *self.r).map(Some)
    }
    fn next_value_seed<V: DeserializeSeed<'static>>(&mut self, seed: V) -> R<V::Value> {
        seed.deserialize(&mut *self.r)
    }
    fn size_hint(&self) -> Option<usize> {
        Some(self.left)
    }
}

impl<'r, 'a> de::EnumAccess<'static> for &'r mut Reader<'a> {
    type Error = Error;
    type Variant = Self;
    fn variant_seed<V: DeserializeSeed<'static>>(self, seed: V) -> R<(V::Value, Self)> {
        let i: u32 = self.int()?;
        let v = seed.deserialize(IntoDeserializer::<Error>::into_deserializer(i))?;
        Ok((v, self))
    }
}

impl<'r, 'a> de::VariantAccess<'static> for &'r mut Reader<'a> {
    type Error = Error;
    fn unit_variant(self) -> R<()> {
        Ok(())
    }
    fn newtype_variant_seed<T: DeserializeSeed<'static>>(self, seed: T) -> R<T::Value> {
        seed.deserialize(self)
    }
    fn tuple_variant<V: Visitor<'static>>(self, len: usize, v: V) -> R<V::Value> {
        v.visit_seq(Seq { r: self, left: len })
    }
    fn struct_variant<V: Visitor<'static>>(self, fields: &'static [&'static str], v: V) -> R<V::Value> {
        v.visit_seq(Seq { r: self, left: fields.len() })
    }
}

impl<'r, 'a> de::Deserializer<'static> for &'r mut Reader<'a> {
    type Error = Error;

    fn deserialize_any<V: Visitor<'static>>(self, _: V) -> R<V::Value> {
        Err(Error("this format says nothing of what comes: a type must ask for what it is".into()))
    }
    fn deserialize_bool<V: Visitor<'static>>(self, v: V) -> R<V::Value> {
        match self.byte()? {
            0 => v.visit_bool(false),
            1 => v.visit_bool(true),
            _ => Err(Error("a yes or no that is neither".into())),
        }
    }
    fn deserialize_i8<V: Visitor<'static>>(self, v: V) -> R<V::Value> {
        v.visit_i8(self.sint()?)
    }
    fn deserialize_i16<V: Visitor<'static>>(self, v: V) -> R<V::Value> {
        v.visit_i16(self.sint()?)
    }
    fn deserialize_i32<V: Visitor<'static>>(self, v: V) -> R<V::Value> {
        v.visit_i32(self.sint()?)
    }
    fn deserialize_i64<V: Visitor<'static>>(self, v: V) -> R<V::Value> {
        v.visit_i64(self.signed()?)
    }
    fn deserialize_u8<V: Visitor<'static>>(self, v: V) -> R<V::Value> {
        v.visit_u8(self.byte()?)
    }
    fn deserialize_u16<V: Visitor<'static>>(self, v: V) -> R<V::Value> {
        v.visit_u16(self.int()?)
    }
    fn deserialize_u32<V: Visitor<'static>>(self, v: V) -> R<V::Value> {
        v.visit_u32(self.int()?)
    }
    fn deserialize_u64<V: Visitor<'static>>(self, v: V) -> R<V::Value> {
        v.visit_u64(self.varint()?)
    }
    fn deserialize_u128<V: Visitor<'static>>(self, v: V) -> R<V::Value> {
        v.visit_u128(u128::from_le_bytes(self.take(16)?.try_into().unwrap()))
    }
    fn deserialize_i128<V: Visitor<'static>>(self, v: V) -> R<V::Value> {
        v.visit_i128(i128::from_le_bytes(self.take(16)?.try_into().unwrap()))
    }
    fn deserialize_f32<V: Visitor<'static>>(self, v: V) -> R<V::Value> {
        let b = self.take(4)?;
        v.visit_f32(f32::from_bits(u32::from_le_bytes([b[0], b[1], b[2], b[3]])))
    }
    fn deserialize_f64<V: Visitor<'static>>(self, v: V) -> R<V::Value> {
        let b = self.take(8)?;
        v.visit_f64(f64::from_bits(u64::from_le_bytes(b.try_into().unwrap())))
    }
    fn deserialize_char<V: Visitor<'static>>(self, v: V) -> R<V::Value> {
        let c: u32 = self.int()?;
        v.visit_char(char::from_u32(c).ok_or_else(|| Error("not a letter".into()))?)
    }
    /// A `&'static str`: interned, as the compiler leaves the scene's names.
    fn deserialize_str<V: Visitor<'static>>(self, v: V) -> R<V::Value> {
        let s = self.str()?;
        let s = match from_marks(s) {
            Some(back) => self.names.get(&back),
            None => self.names.get(s),
        };
        v.visit_borrowed_str(s)
    }
    fn deserialize_string<V: Visitor<'static>>(self, v: V) -> R<V::Value> {
        let s = self.str()?;
        v.visit_string(from_marks(s).unwrap_or_else(|| s.to_owned()))
    }
    fn deserialize_bytes<V: Visitor<'static>>(self, v: V) -> R<V::Value> {
        let n = self.len()?;
        v.visit_byte_buf(self.take(n)?.to_vec())
    }
    fn deserialize_byte_buf<V: Visitor<'static>>(self, v: V) -> R<V::Value> {
        self.deserialize_bytes(v)
    }
    fn deserialize_option<V: Visitor<'static>>(self, v: V) -> R<V::Value> {
        match self.byte()? {
            0 => v.visit_none(),
            1 => v.visit_some(self),
            _ => Err(Error("an option that is neither".into())),
        }
    }
    fn deserialize_unit<V: Visitor<'static>>(self, v: V) -> R<V::Value> {
        v.visit_unit()
    }
    fn deserialize_unit_struct<V: Visitor<'static>>(self, _: &'static str, v: V) -> R<V::Value> {
        v.visit_unit()
    }
    fn deserialize_newtype_struct<V: Visitor<'static>>(self, _: &'static str, v: V) -> R<V::Value> {
        v.visit_newtype_struct(self)
    }
    fn deserialize_seq<V: Visitor<'static>>(self, v: V) -> R<V::Value> {
        let left = self.len()?;
        v.visit_seq(Seq { r: self, left })
    }
    fn deserialize_tuple<V: Visitor<'static>>(self, len: usize, v: V) -> R<V::Value> {
        v.visit_seq(Seq { r: self, left: len })
    }
    fn deserialize_tuple_struct<V: Visitor<'static>>(self, _: &'static str, len: usize, v: V) -> R<V::Value> {
        v.visit_seq(Seq { r: self, left: len })
    }
    fn deserialize_map<V: Visitor<'static>>(self, v: V) -> R<V::Value> {
        let left = self.len()?;
        v.visit_map(Seq { r: self, left })
    }
    fn deserialize_struct<V: Visitor<'static>>(self, _: &'static str, fields: &'static [&'static str], v: V) -> R<V::Value> {
        v.visit_seq(Seq { r: self, left: fields.len() })
    }
    fn deserialize_enum<V: Visitor<'static>>(self, _: &'static str, _: &'static [&'static str], v: V) -> R<V::Value> {
        v.visit_enum(self)
    }
    fn deserialize_identifier<V: Visitor<'static>>(self, v: V) -> R<V::Value> {
        v.visit_u32(self.int()?)
    }
    fn deserialize_ignored_any<V: Visitor<'static>>(self, _: V) -> R<V::Value> {
        Err(Error("nothing is skipped in this format".into()))
    }
    fn is_human_readable(&self) -> bool {
        false
    }
}
