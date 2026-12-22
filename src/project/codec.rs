//! Version 1 uses little-endian numbers, explicit field order, named enum
//! variants and length-prefixed strings and lists. Never serialize Rust layout,
//! ECS entities, or asset handles. New layouts require a version bump.
use super::Fallible;
use bevy::prelude::*;
use std::{collections::HashSet, hash::Hash, path::PathBuf};

pub(crate) trait Data: Sized {
    fn put(&self, out: &mut Vec<u8>);
    fn get(input: &mut &[u8]) -> Fallible<Self>;
}

fn take<'a>(input: &mut &'a [u8], n: usize) -> Fallible<&'a [u8]> {
    let (value, rest) = input.split_at_checked(n).ok_or("Truncated project")?;
    *input = rest;
    Ok(value)
}

macro_rules! record {
    ($ty:ty { $($field:ident),+ $(,)? } $(skip { $($skip:ident),+ })?) => {
        impl $crate::project::codec::Data for $ty {
            fn put(&self,out:&mut Vec<u8>) {
                $($crate::project::codec::Data::put(&self.$field,out);)+
            }
            fn get(input:&mut &[u8])->$crate::project::Fallible<Self> {
                Ok(Self { $($field:$crate::project::codec::Data::get(input)?,)+
                    $($($skip:Default::default(),)+)? })
            }
        }
    }
}

macro_rules! cases {
    (@read $input:ident $field:ident) => { $crate::project::codec::Data::get($input)? };
    ($ty:ty { $($case:ident $(($($field:ident),+))?),+ $(,)? }) => {
        impl $crate::project::codec::Data for $ty {
            fn put(&self,out:&mut Vec<u8>) {
                match self { $(Self::$case $(($($field),+))? => {
                    $crate::project::codec::text(stringify!($case),out);
                    $($($crate::project::codec::Data::put($field,out);)+)?
                })+ }
            }
            fn get(input:&mut &[u8])->$crate::project::Fallible<Self> {
                match <String as $crate::project::codec::Data>::get(input)?.as_str() {
                    $(stringify!($case)=>Ok(Self::$case $(($($crate::project::codec::cases!(@read input $field)),+))?),)+
                    _=>Err(concat!("Invalid ",stringify!($ty)).into())
                }
            }
        }
    }
}
pub(crate) use {cases, record};

macro_rules! integer {
    ($($t:ty),+) => {$(impl Data for $t {
        fn put(&self,out:&mut Vec<u8>){out.extend(self.to_le_bytes());}
        fn get(input:&mut &[u8])->Fallible<Self>{
            let bytes=take(input,size_of::<Self>())?;
            Ok(Self::from_le_bytes(bytes.try_into().expect("fixed integer width")))
        }
    })+}
}
integer!(u32, u64);

impl Data for usize {
    fn put(&self, out: &mut Vec<u8>) {
        (*self as u64).put(out);
    }
    fn get(input: &mut &[u8]) -> Fallible<Self> {
        usize::try_from(u64::get(input)?).map_err(|_| "Invalid size".into())
    }
}
impl Data for f32 {
    fn put(&self, out: &mut Vec<u8>) {
        self.to_bits().put(out);
    }
    fn get(input: &mut &[u8]) -> Fallible<Self> {
        let v = Self::from_bits(u32::get(input)?);
        v.is_finite()
            .then_some(v)
            .ok_or("Non-finite project value".into())
    }
}
impl Data for bool {
    fn put(&self, out: &mut Vec<u8>) {
        out.push(u8::from(*self));
    }
    fn get(input: &mut &[u8]) -> Fallible<Self> {
        match take(input, 1)?[0] {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err("Invalid flag".into()),
        }
    }
}
impl<T: Data> Data for Option<T> {
    fn put(&self, out: &mut Vec<u8>) {
        self.is_some().put(out);
        if let Some(v) = self {
            v.put(out);
        }
    }
    fn get(input: &mut &[u8]) -> Fallible<Self> {
        bool::get(input)?.then(|| T::get(input)).transpose()
    }
}
impl<T: Data> Data for Box<T> {
    fn put(&self, out: &mut Vec<u8>) {
        (**self).put(out);
    }
    fn get(input: &mut &[u8]) -> Fallible<Self> {
        T::get(input).map(Box::new)
    }
}
impl<T: Data> Data for Vec<T> {
    fn put(&self, out: &mut Vec<u8>) {
        self.len().put(out);
        for v in self {
            v.put(out);
        }
    }
    fn get(input: &mut &[u8]) -> Fallible<Self> {
        let n = usize::get(input)?;
        if n > input.len() || n > 64_000_000 {
            return Err("Invalid collection length".into());
        }
        // Don't allocate based on an unverified count in a damaged file.
        let mut items = Vec::new();
        for _ in 0..n {
            items.push(T::get(input)?);
        }
        Ok(items)
    }
}
impl<T: Data + Ord + Hash> Data for HashSet<T> {
    fn put(&self, out: &mut Vec<u8>) {
        let mut keys: Vec<_> = self.iter().collect();
        keys.sort_unstable();
        keys.len().put(out);
        for key in keys {
            key.put(out);
        }
    }
    fn get(input: &mut &[u8]) -> Fallible<Self> {
        Ok(Vec::get(input)?.into_iter().collect())
    }
}
impl<T: Data + Copy, const N: usize> Data for [T; N] {
    fn put(&self, out: &mut Vec<u8>) {
        for v in self {
            v.put(out);
        }
    }
    fn get(input: &mut &[u8]) -> Fallible<Self> {
        const {
            assert!(N > 0);
        }
        let mut a = [T::get(input)?; N];
        for v in &mut a[1..] {
            *v = T::get(input)?;
        }
        Ok(a)
    }
}

pub(crate) fn text(s: &str, out: &mut Vec<u8>) {
    s.len().put(out);
    out.extend_from_slice(s.as_bytes());
}
impl Data for String {
    fn put(&self, out: &mut Vec<u8>) {
        text(self, out);
    }
    fn get(input: &mut &[u8]) -> Fallible<Self> {
        let len = usize::get(input)?;
        String::from_utf8(take(input, len)?.to_vec()).map_err(|_| "Invalid UTF-8".into())
    }
}
impl Data for PathBuf {
    fn put(&self, out: &mut Vec<u8>) {
        text(&self.to_string_lossy(), out);
    }
    fn get(input: &mut &[u8]) -> Fallible<Self> {
        String::get(input).map(Self::from)
    }
}
impl Data for Name {
    fn put(&self, out: &mut Vec<u8>) {
        text(self.as_str(), out);
    }
    fn get(input: &mut &[u8]) -> Fallible<Self> {
        String::get(input).map(Self::new)
    }
}
macro_rules! array_values {
    ($($ty:ty),+) => {$(impl Data for $ty {
        fn put(&self,out:&mut Vec<u8>){self.to_array().put(out);}
        fn get(input:&mut &[u8])->Fallible<Self>{Ok(Self::from_array(Data::get(input)?))}
    })+}
}
array_values!(Vec2, Vec3, UVec2, Quat);
record!(Transform {
    translation,
    rotation,
    scale
});

macro_rules! wrapped {
    ($($ty:ty),+) => {$(impl Data for $ty {
        fn put(&self,out:&mut Vec<u8>){self.0.put(out);}
        fn get(input:&mut &[u8])->Fallible<Self>{Ok(Self(Data::get(input)?))}
    })+}
}
wrapped!(
    crate::scene::ObjectId,
    crate::materials::MaterialId,
    crate::uv::AutoUv,
    crate::walls::EdgeBevels,
    crate::walls::openings::WallOpenings,
    crate::mass::panels::WallPanels,
    crate::surfaces::parts::RoofParts
);

pub(super) struct Pixels(pub Vec<u8>);
impl Data for Pixels {
    fn put(&self, out: &mut Vec<u8>) {
        self.0.len().put(out);
        out.extend_from_slice(&self.0);
    }
    fn get(input: &mut &[u8]) -> Fallible<Self> {
        let len = usize::get(input)?;
        Ok(Self(take(input, len)?.to_vec()))
    }
}
