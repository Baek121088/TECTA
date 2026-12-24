//! Pure-Rust FBX importer (ASCII and Binary 7.x) for TECTA's asset library.
//!
//! ## Supported Features
//! - **Encodings & Versions**:
//!   - FBX ASCII (6.x and 7.x syntax, including `*N { a: ... }` arrays and inline lists)
//!   - FBX Binary 7.x (versions 7100–7999, both 32-bit `<7500` and 64-bit `>=7500`
//!     record headers, uncompressed `encoding=0` and zlib-compressed `encoding=1`
//!     property arrays via a built-in RFC 1950/1951 decompressor)
//! - **Geometry**: `Vertices`, `PolygonVertexIndex` (negative bitwise-NOT polygon
//!   terminators), triangles, quads, and concave/convex n-gon triangulation,
//!   `LayerElementNormal` (`ByPolygonVertex`, `ByVertice`/`ByVertex`, `ByPolygon`,
//!   `AllSame`; `Direct` and `IndexToDirect`), `LayerElementUV` (V-flipped to
//!   top-left UV space), and `LayerElementMaterial` (`AllSame` and `ByPolygon`).
//! - **Hierarchy & Transforms**: `Model` parent-child hierarchy, `Lcl Translation`,
//!   `Lcl Rotation`, `Lcl Scaling`, `PreRotation`, `RotationOrder`, and per-mesh
//!   `GeometricTranslation`/`GeometricRotation`/`GeometricScaling`.
//! - **Units & Axes**: `GlobalSettings` `UnitScaleFactor` (cm -> metres) and
//!   `UpAxis`/`UpAxisSign` mapped into [`Model::unit_scale`] and [`Model::z_up`].
//! - **Materials**: diffuse/albedo color, emissive, roughness/shininess, metallic,
//!   opacity/transparency, and external PNG textures referenced beside the `.fbx`.
//!
//! ## Limitations (Documented)
//! - Skeletal skinning, blend shapes, animations, NURBS/SubD curves, cameras,
//!   lights, and embedded non-PNG textures (e.g. JPEG/TGA without Cargo image
//!   features) are skipped cleanly with non-fatal diagnostics where applicable.

mod inflate;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use bevy::prelude::*;

use super::{ImportedMaterial, Model, Part, Read, dependency, validate};
use crate::walls::geometry::{MeshData, triangulate};

/// Standard 23-byte magic header for Binary FBX files.
const BINARY_MAGIC: &[u8; 23] = b"Kaydara FBX Binary  \x00\x1a\x00";
/// Maximum recursion depth for nested FBX nodes to prevent stack overflows on corrupt input.
const MAX_NODE_DEPTH: usize = 128;
/// Maximum polygon vertex count accepted per face.
const MAX_POLYGON_VERTS: usize = 4096;

/// Entry point registered by `FbxImporter` in `src/library/import.rs`.
pub(super) fn load_fbx(path: &Path) -> Read<Model> {
    let bytes = fs::read(path).map_err(|e| format!("FBX read failed ({}): {e}", path.display()))?;
    if bytes.is_empty() {
        return Err("FBX file is empty.".into());
    }
    let root_nodes = if bytes.starts_with(BINARY_MAGIC) {
        parse_binary_fbx(&bytes)?
    } else {
        // Reject obvious binary files that lack the FBX binary magic header.
        if bytes.iter().take(512).any(|&b| b == 0) {
            return Err("Unrecognized binary file (invalid FBX header).".into());
        }
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| "Invalid UTF-8 in ASCII FBX file.".to_owned())?;
        parse_ascii_fbx(text)?
    };
    build_model(path, &root_nodes)
}

// ============================================================================
// Unified FBX DOM
// ============================================================================

#[derive(Debug, Clone)]
struct FbxNode {
    name: String,
    properties: Vec<FbxProperty>,
    children: Vec<FbxNode>,
}

#[derive(Debug, Clone)]
enum FbxProperty {
    Bool(bool),
    I16(i16),
    I32(i32),
    I64(i64),
    F32(f32),
    F64(f64),
    String(String),
    Raw,
    BoolArray(Vec<bool>),
    I32Array(Vec<i32>),
    I64Array(Vec<i64>),
    F32Array(Vec<f32>),
    F64Array(Vec<f64>),
}

impl FbxProperty {
    fn as_i64(&self) -> Option<i64> {
        match *self {
            Self::I16(v) => Some(i64::from(v)),
            Self::I32(v) => Some(i64::from(v)),
            Self::I64(v) => Some(v),
            Self::Bool(b) => Some(i64::from(b)),
            _ => None,
        }
    }

    fn as_f64(&self) -> Option<f64> {
        match *self {
            Self::F32(v) => Some(f64::from(v)),
            Self::F64(v) => Some(v),
            Self::I16(v) => Some(f64::from(v)),
            Self::I32(v) => Some(f64::from(v)),
            Self::I64(v) => Some(v as f64),
            Self::Bool(b) => Some(if b { 1.0 } else { 0.0 }),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }
}

impl FbxNode {
    fn child(&self, name: &str) -> Option<&FbxNode> {
        self.children.iter().find(|c| c.name == name)
    }

    fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a FbxNode> {
        self.children.iter().filter(move |c| c.name == name)
    }

    /// Reads a flat `f64` array from binary array properties, ASCII 7.x `*N { a: ... }`,
    /// or ASCII 6.x inline number lists.
    fn f64_array(&self) -> Option<Vec<f64>> {
        if let Some(prop) = self.properties.first() {
            match prop {
                FbxProperty::F64Array(v) => return Some(v.clone()),
                FbxProperty::F32Array(v) => return Some(v.iter().map(|&x| f64::from(x)).collect()),
                FbxProperty::I32Array(v) => return Some(v.iter().map(|&x| f64::from(x)).collect()),
                FbxProperty::I64Array(v) => return Some(v.iter().map(|&x| x as f64).collect()),
                _ => {}
            }
        }
        if let Some(a_node) = self.child("a") {
            let vals: Vec<f64> = a_node
                .properties
                .iter()
                .filter_map(FbxProperty::as_f64)
                .collect();
            if !vals.is_empty() {
                return Some(vals);
            }
        }
        if !self.properties.is_empty() {
            let vals: Vec<f64> = self
                .properties
                .iter()
                .filter_map(FbxProperty::as_f64)
                .collect();
            if !vals.is_empty() {
                return Some(vals);
            }
        }
        None
    }

    /// Reads a flat `i32` array from binary array properties, ASCII 7.x `*N { a: ... }`,
    /// or ASCII 6.x inline integer lists.
    fn i32_array(&self) -> Option<Vec<i32>> {
        if let Some(prop) = self.properties.first() {
            match prop {
                FbxProperty::I32Array(v) => return Some(v.clone()),
                FbxProperty::I64Array(v) => return Some(v.iter().map(|&x| x as i32).collect()),
                FbxProperty::BoolArray(v) => {
                    return Some(v.iter().map(|&x| i32::from(x)).collect());
                }
                _ => {}
            }
        }
        if let Some(a_node) = self.child("a") {
            let vals: Vec<i32> = a_node
                .properties
                .iter()
                .filter_map(|p| p.as_i64().map(|v| v as i32))
                .collect();
            if !vals.is_empty() {
                return Some(vals);
            }
        }
        if !self.properties.is_empty() {
            let vals: Vec<i32> = self
                .properties
                .iter()
                .filter_map(|p| p.as_i64().map(|v| v as i32))
                .collect();
            if !vals.is_empty() {
                return Some(vals);
            }
        }
        None
    }

    fn first_str(&self) -> Option<&str> {
        self.properties.first().and_then(FbxProperty::as_str)
    }
}

/// Normalizes FBX object names from either binary (`"Cube\x00\x01Model"`) or
/// ASCII (`"Model::Cube"`) format into the clean user-facing object name.
fn clean_fbx_name(raw: &str) -> String {
    if let Some((name, _class)) = raw.split_once("\x00\x01") {
        return name.trim().to_owned();
    }
    if let Some((_class, name)) = raw.split_once("::") {
        return name.trim().to_owned();
    }
    raw.trim().to_owned()
}

// ============================================================================
// Binary FBX 7.x Parser
// ============================================================================

struct BinReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> BinReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn read_bytes(&mut self, len: usize) -> Read<&'a [u8]> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or("Binary FBX offset overflow")?;
        if end > self.data.len() {
            return Err("Truncated Binary FBX stream".into());
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_u8(&mut self) -> Read<u8> {
        Ok(self.read_bytes(1)?[0])
    }

    fn read_i16(&mut self) -> Read<i16> {
        let b = self.read_bytes(2)?;
        Ok(i16::from_le_bytes([b[0], b[1]]))
    }

    fn read_u32(&mut self) -> Read<u32> {
        let b = self.read_bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_i32(&mut self) -> Read<i32> {
        let b = self.read_bytes(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_u64(&mut self) -> Read<u64> {
        let b = self.read_bytes(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_i64(&mut self) -> Read<i64> {
        let b = self.read_bytes(8)?;
        Ok(i64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_f32(&mut self) -> Read<f32> {
        let b = self.read_bytes(4)?;
        Ok(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_f64(&mut self) -> Read<f64> {
        let b = self.read_bytes(8)?;
        Ok(f64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }
}

fn parse_binary_fbx(bytes: &[u8]) -> Read<Vec<FbxNode>> {
    if bytes.len() < 27 {
        return Err("Truncated Binary FBX header.".into());
    }
    let mut reader = BinReader::new(bytes);
    let _magic = reader.read_bytes(23)?;
    let version = reader.read_u32()?;
    if !(7100..=7999).contains(&version) {
        return Err(format!(
            "Unsupported Binary FBX version {version} (supported: 7.1–7.9 / 7100–7999)."
        ));
    }
    let is_64 = version >= 7500;
    let mut nodes = Vec::new();
    while reader.remaining() > 0 {
        let Some(node) = read_binary_node(&mut reader, is_64, 0)? else {
            break;
        };
        nodes.push(node);
    }
    if nodes.is_empty() {
        return Err("Binary FBX contains no root nodes.".into());
    }
    Ok(nodes)
}

fn read_binary_node(
    reader: &mut BinReader<'_>,
    is_64: bool,
    depth: usize,
) -> Read<Option<FbxNode>> {
    if depth > MAX_NODE_DEPTH {
        return Err("FBX node nesting exceeds safety limit.".into());
    }
    let (end_offset, num_props, prop_list_len) = if is_64 {
        (
            reader.read_u64()? as usize,
            reader.read_u64()? as usize,
            reader.read_u64()? as usize,
        )
    } else {
        (
            reader.read_u32()? as usize,
            reader.read_u32()? as usize,
            reader.read_u32()? as usize,
        )
    };
    let name_len = usize::from(reader.read_u8()?);

    // Null sentinel marks end of sibling list.
    if end_offset == 0 && num_props == 0 && prop_list_len == 0 && name_len == 0 {
        return Ok(None);
    }
    if end_offset > reader.data.len() || end_offset < reader.pos {
        return Err(format!(
            "Invalid Binary FBX node end_offset {end_offset} (file len {}).",
            reader.data.len()
        ));
    }
    let name_bytes = reader.read_bytes(name_len)?;
    let name = String::from_utf8_lossy(name_bytes).into_owned();

    let props_start = reader.pos;
    let props_end = props_start
        .checked_add(prop_list_len)
        .ok_or("Binary FBX property list overflow")?;
    if props_end > end_offset {
        return Err(format!(
            "Binary FBX node '{name}' property list exceeds end_offset."
        ));
    }

    let mut properties = Vec::with_capacity(num_props.min(1024));
    for _ in 0..num_props {
        properties.push(read_binary_property(reader)?);
    }
    if reader.pos != props_end {
        reader.pos = props_end;
    }

    let mut children = Vec::new();
    let null_size = if is_64 { 25 } else { 13 };
    if reader.pos < end_offset {
        while reader.pos < end_offset {
            if end_offset - reader.pos < null_size {
                return Err(format!(
                    "Truncated child list inside Binary FBX node '{name}'."
                ));
            }
            match read_binary_node(reader, is_64, depth + 1)? {
                Some(child) => children.push(child),
                None => break,
            }
        }
    }
    if reader.pos != end_offset {
        reader.pos = end_offset;
    }

    Ok(Some(FbxNode {
        name,
        properties,
        children,
    }))
}

fn read_binary_property(reader: &mut BinReader<'_>) -> Read<FbxProperty> {
    let code = reader.read_u8()?;
    match code {
        b'Y' => Ok(FbxProperty::I16(reader.read_i16()?)),
        b'C' => Ok(FbxProperty::Bool((reader.read_u8()? & 1) != 0)),
        b'I' => Ok(FbxProperty::I32(reader.read_i32()?)),
        b'F' => Ok(FbxProperty::F32(reader.read_f32()?)),
        b'D' => Ok(FbxProperty::F64(reader.read_f64()?)),
        b'L' => Ok(FbxProperty::I64(reader.read_i64()?)),
        b'S' => {
            let len = reader.read_u32()? as usize;
            let raw = reader.read_bytes(len)?;
            Ok(FbxProperty::String(
                String::from_utf8_lossy(raw).into_owned(),
            ))
        }
        b'R' => {
            let len = reader.read_u32()? as usize;
            let _raw = reader.read_bytes(len)?;
            Ok(FbxProperty::Raw)
        }
        b'f' => {
            let raw = read_binary_array_bytes(reader, 4)?;
            let out = raw
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&chunk| f32::from_le_bytes(chunk))
                .collect();
            Ok(FbxProperty::F32Array(out))
        }
        b'd' => {
            let raw = read_binary_array_bytes(reader, 8)?;
            let out = raw
                .as_chunks::<8>()
                .0
                .iter()
                .map(|&chunk| f64::from_le_bytes(chunk))
                .collect();
            Ok(FbxProperty::F64Array(out))
        }
        b'i' => {
            let raw = read_binary_array_bytes(reader, 4)?;
            let out = raw
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&chunk| i32::from_le_bytes(chunk))
                .collect();
            Ok(FbxProperty::I32Array(out))
        }
        b'l' => {
            let raw = read_binary_array_bytes(reader, 8)?;
            let out = raw
                .as_chunks::<8>()
                .0
                .iter()
                .map(|&chunk| i64::from_le_bytes(chunk))
                .collect();
            Ok(FbxProperty::I64Array(out))
        }
        b'b' => {
            let raw = read_binary_array_bytes(reader, 1)?;
            Ok(FbxProperty::BoolArray(
                raw.into_iter().map(|b| b != 0).collect(),
            ))
        }
        other => Err(format!(
            "Unsupported Binary FBX property type byte 0x{other:02x}."
        )),
    }
}

fn read_binary_array_bytes(reader: &mut BinReader<'_>, elem_size: usize) -> Read<Vec<u8>> {
    let array_len = reader.read_u32()? as usize;
    let encoding = reader.read_u32()?;
    let compressed_len = reader.read_u32()? as usize;
    let expected = array_len
        .checked_mul(elem_size)
        .ok_or("Binary FBX array byte length overflow")?;
    let payload = reader.read_bytes(compressed_len)?;
    match encoding {
        0 => {
            if payload.len() != expected {
                return Err(format!(
                    "Uncompressed Binary FBX array length mismatch (expected {expected} bytes, got {}).",
                    payload.len()
                ));
            }
            Ok(payload.to_vec())
        }
        1 => {
            let decompressed = inflate::decompress_zlib(payload, expected)?;
            if decompressed.len() != expected {
                return Err(format!(
                    "Compressed Binary FBX array length mismatch (expected {expected} bytes, got {}).",
                    decompressed.len()
                ));
            }
            Ok(decompressed)
        }
        other => Err(format!(
            "Unsupported Binary FBX array encoding {other} (expected 0=raw or 1=zlib)."
        )),
    }
}

// ============================================================================
// ASCII FBX Parser
// ============================================================================

struct AsciiParser<'a> {
    src: &'a [u8],
    pos: usize,
}

impl<'a> AsciiParser<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            src: text.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws_and_comments(&mut self) {
        loop {
            while self.pos < self.src.len() && self.src[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
            if self.pos < self.src.len() && self.src[self.pos] == b';' {
                while self.pos < self.src.len() && self.src[self.pos] != b'\n' {
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    fn parse_nodes(&mut self, depth: usize, expect_closing_brace: bool) -> Read<Vec<FbxNode>> {
        if depth > MAX_NODE_DEPTH {
            return Err("ASCII FBX nesting exceeds safety limit.".into());
        }
        let mut nodes = Vec::new();
        loop {
            self.skip_ws_and_comments();
            let Some(b) = self.peek() else {
                if expect_closing_brace {
                    return Err("Unexpected end of ASCII FBX (missing '}').".into());
                }
                break;
            };
            if b == b'}' {
                if expect_closing_brace {
                    self.pos += 1;
                    break;
                } else {
                    return Err("Unexpected '}' at top level of ASCII FBX.".into());
                }
            }
            nodes.push(self.parse_node(depth)?);
        }
        Ok(nodes)
    }

    fn parse_node(&mut self, depth: usize) -> Read<FbxNode> {
        self.skip_ws_and_comments();
        let name = self.parse_ident()?;
        self.skip_ws_and_comments();
        if self.peek() != Some(b':') {
            return Err(format!("Expected ':' after ASCII FBX node name '{name}'."));
        }
        self.pos += 1;

        let mut properties = Vec::new();
        let mut children = Vec::new();

        loop {
            self.skip_ws_and_comments();
            let Some(b) = self.peek() else {
                break;
            };
            if b == b'{' {
                self.pos += 1;
                children = self.parse_nodes(depth + 1, true)?;
                break;
            }
            if b == b'}' {
                break;
            }
            if b == b',' {
                self.pos += 1;
                continue;
            }
            // Check if the next token is actually the start of a sibling node (`Ident:`).
            if (b.is_ascii_alphabetic() || b == b'_') && self.looks_like_node_start() {
                break;
            }
            properties.push(self.parse_property()?);
            self.skip_ws_and_comments();
            if self.peek() == Some(b',') {
                self.pos += 1;
            } else if self.peek() == Some(b'{') {
                self.pos += 1;
                children = self.parse_nodes(depth + 1, true)?;
                break;
            } else {
                break;
            }
        }

        Ok(FbxNode {
            name,
            properties,
            children,
        })
    }

    fn looks_like_node_start(&self) -> bool {
        let mut i = self.pos;
        while i < self.src.len()
            && (self.src[i].is_ascii_alphanumeric() || self.src[i] == b'_' || self.src[i] == b'-')
        {
            i += 1;
        }
        while i < self.src.len() && matches!(self.src[i], b' ' | b'\t') {
            i += 1;
        }
        self.src.get(i) == Some(&b':')
    }

    fn parse_ident(&mut self) -> Read<String> {
        let start = self.pos;
        while self.pos < self.src.len()
            && (self.src[self.pos].is_ascii_alphanumeric()
                || self.src[self.pos] == b'_'
                || self.src[self.pos] == b'-')
        {
            self.pos += 1;
        }
        if self.pos == start {
            let found = self
                .peek()
                .map_or_else(|| "EOF".to_owned(), |c| format!("'{}'", c as char));
            return Err(format!("Expected ASCII FBX identifier, found {found}."));
        }
        Ok(std::str::from_utf8(&self.src[start..self.pos])
            .unwrap_or("")
            .to_owned())
    }

    fn parse_property(&mut self) -> Read<FbxProperty> {
        self.skip_ws_and_comments();
        let b = self
            .peek()
            .ok_or("Unexpected EOF while parsing ASCII FBX property")?;
        if b == b'"' {
            return Ok(FbxProperty::String(self.parse_string()?));
        }
        // Array length marker like `*12` before `{ a: ... }`.
        if b == b'*' {
            self.pos += 1;
            let count = self.parse_number_token()?;
            let n = count
                .parse::<i64>()
                .map_err(|_| format!("Invalid ASCII FBX array count '*{count}'."))?;
            return Ok(FbxProperty::I64(n));
        }
        if b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.') {
            let tok = self.parse_number_token()?;
            if !tok.contains(['.', 'e', 'E'])
                && let Ok(i) = tok.parse::<i64>()
            {
                return Ok(FbxProperty::I64(i));
            }
            let f = tok
                .parse::<f64>()
                .map_err(|_| format!("Invalid number '{tok}' in ASCII FBX."))?;
            return Ok(FbxProperty::F64(f));
        }
        // Bare symbolic flags (e.g. `T`, `Y`, `W`, `C`, `A`).
        let ident = self.parse_ident()?;
        Ok(FbxProperty::String(ident))
    }

    fn parse_string(&mut self) -> Read<String> {
        self.pos += 1; // opening '"'
        let mut out = String::new();
        while self.pos < self.src.len() {
            let b = self.src[self.pos];
            self.pos += 1;
            if b == b'"' {
                return Ok(out);
            }
            if b == b'\\' && self.pos < self.src.len() {
                let next = self.src[self.pos];
                if matches!(next, b'"' | b'\\') {
                    self.pos += 1;
                    out.push(next as char);
                    continue;
                }
            }
            out.push(b as char);
        }
        Err("Unterminated string literal in ASCII FBX.".into())
    }

    fn parse_number_token(&mut self) -> Read<String> {
        let start = self.pos;
        while self.pos < self.src.len() {
            let b = self.src[self.pos];
            if b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.' | b'e' | b'E') {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err("Expected numeric literal in ASCII FBX.".into());
        }
        Ok(std::str::from_utf8(&self.src[start..self.pos])
            .unwrap_or("")
            .to_owned())
    }
}

fn parse_ascii_fbx(text: &str) -> Read<Vec<FbxNode>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut parser = AsciiParser::new(text);
    let nodes = parser.parse_nodes(0, false)?;
    if nodes.is_empty() {
        return Err("ASCII FBX file contains no nodes.".into());
    }
    Ok(nodes)
}

// ============================================================================
// FBX Scene -> TECTA Model Conversion
// ============================================================================

struct GlobalAxisSettings {
    unit_scale_m: f32,
    up_axis: i32,
    up_sign: i32,
}

impl Default for GlobalAxisSettings {
    fn default() -> Self {
        Self {
            // FBX specification default is 1.0 cm per unit (= 0.01 m).
            unit_scale_m: 0.01,
            up_axis: 1, // Y-up
            up_sign: 1,
        }
    }
}

fn parse_global_settings(roots: &[FbxNode]) -> GlobalAxisSettings {
    let mut settings = GlobalAxisSettings::default();
    let Some(global) = roots.iter().find(|n| n.name == "GlobalSettings") else {
        return settings;
    };
    let Some(props) = global
        .child("Properties70")
        .or_else(|| global.child("Properties60"))
    else {
        return settings;
    };
    for p in props
        .children_named("P")
        .chain(props.children_named("Property"))
    {
        let Some(name) = p.first_str() else {
            continue;
        };
        match name {
            "UnitScaleFactor" => {
                if let Some(cm) = prop_scalar_f64(p)
                    && cm.is_finite()
                    && cm > 0.0
                {
                    settings.unit_scale_m = (cm as f32) * 0.01;
                }
            }
            "UpAxis" => {
                if let Some(axis) = prop_scalar_i64(p) {
                    settings.up_axis = axis as i32;
                }
            }
            "UpAxisSign" => {
                if let Some(sign) = prop_scalar_i64(p) {
                    settings.up_sign = if sign < 0 { -1 } else { 1 };
                }
            }
            _ => {}
        }
    }
    settings
}

/// Reads the trailing scalar value of an FBX `P:` / `Property:` node.
fn prop_scalar_f64(p: &FbxNode) -> Option<f64> {
    p.properties
        .get(4)
        .and_then(FbxProperty::as_f64)
        .or_else(|| p.properties.last().and_then(FbxProperty::as_f64))
}

fn prop_scalar_i64(p: &FbxNode) -> Option<i64> {
    p.properties
        .get(4)
        .and_then(FbxProperty::as_i64)
        .or_else(|| p.properties.last().and_then(FbxProperty::as_i64))
}

/// Reads a 3-component vector from an FBX `P: "name", "type", "", "flags", x, y, z` node.
fn prop_vec3(p: &FbxNode) -> Option<Vec3> {
    let n = p.properties.len();
    if n >= 7
        && let (Some(x), Some(y), Some(z)) = (
            p.properties[4].as_f64(),
            p.properties[5].as_f64(),
            p.properties[6].as_f64(),
        )
    {
        return Some(Vec3::new(x as f32, y as f32, z as f32));
    }
    if n >= 4
        && let (Some(x), Some(y), Some(z)) = (
            p.properties[n - 3].as_f64(),
            p.properties[n - 2].as_f64(),
            p.properties[n - 1].as_f64(),
        )
    {
        return Some(Vec3::new(x as f32, y as f32, z as f32));
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MappingMode {
    ByPolygonVertex,
    ByVertex,
    ByPolygon,
    AllSame,
}

impl MappingMode {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "ByPolygonVertex" => Some(Self::ByPolygonVertex),
            "ByVertice" | "ByVertex" => Some(Self::ByVertex),
            "ByPolygon" => Some(Self::ByPolygon),
            "AllSame" => Some(Self::AllSame),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReferenceMode {
    Direct,
    IndexToDirect,
}

impl ReferenceMode {
    fn parse(s: &str) -> Self {
        match s {
            "IndexToDirect" | "Index" => Self::IndexToDirect,
            _ => Self::Direct,
        }
    }
}

struct NormalLayer {
    mapping: MappingMode,
    reference: ReferenceMode,
    values: Vec<Vec3>,
    indices: Vec<i32>,
}

impl NormalLayer {
    fn sample(&self, poly_idx: usize, poly_vert_idx: usize, vert_idx: usize) -> Option<Vec3> {
        let lookup = match self.mapping {
            MappingMode::ByPolygonVertex => poly_vert_idx,
            MappingMode::ByVertex => vert_idx,
            MappingMode::ByPolygon => poly_idx,
            MappingMode::AllSame => 0,
        };
        let direct_idx = match self.reference {
            ReferenceMode::Direct => lookup,
            ReferenceMode::IndexToDirect => {
                let idx = *self.indices.get(lookup)?;
                usize::try_from(idx).ok()?
            }
        };
        self.values.get(direct_idx).copied()
    }
}

struct UvLayer {
    mapping: MappingMode,
    reference: ReferenceMode,
    values: Vec<Vec2>,
    indices: Vec<i32>,
}

impl UvLayer {
    fn sample(&self, poly_idx: usize, poly_vert_idx: usize, vert_idx: usize) -> Option<Vec2> {
        let lookup = match self.mapping {
            MappingMode::ByPolygonVertex => poly_vert_idx,
            MappingMode::ByVertex => vert_idx,
            MappingMode::ByPolygon => poly_idx,
            MappingMode::AllSame => 0,
        };
        let direct_idx = match self.reference {
            ReferenceMode::Direct => lookup,
            ReferenceMode::IndexToDirect => {
                let idx = *self.indices.get(lookup)?;
                usize::try_from(idx).ok()?
            }
        };
        self.values.get(direct_idx).copied()
    }
}

struct MaterialLayer {
    mapping: MappingMode,
    indices: Vec<i32>,
}

impl MaterialLayer {
    fn slot_for_polygon(&self, poly_idx: usize) -> usize {
        let raw = match self.mapping {
            MappingMode::ByPolygon => self.indices.get(poly_idx).copied().unwrap_or(0),
            MappingMode::AllSame => self.indices.first().copied().unwrap_or(0),
            _ => self.indices.get(poly_idx).copied().unwrap_or(0),
        };
        usize::try_from(raw).unwrap_or(0)
    }
}

struct ParsedGeometry {
    name: String,
    /// Per-material-slot meshes (`slot_index -> MeshData`).
    submeshes: Vec<(usize, MeshData)>,
    skipped_polygons: usize,
}

fn parse_geometry(node: &FbxNode) -> Read<Option<(i64, ParsedGeometry)>> {
    let (id, raw_name, subtype) = parse_object_header(node);
    if !subtype.is_empty() && subtype != "Mesh" {
        return Ok(None);
    }

    let Some(verts_node) = node.child("Vertices") else {
        return Ok(None);
    };
    let Some(indices_node) = node.child("PolygonVertexIndex") else {
        return Ok(None);
    };

    let raw_verts = verts_node
        .f64_array()
        .ok_or("FBX Geometry missing numeric Vertices array")?;
    if !raw_verts.len().is_multiple_of(3) {
        return Err("FBX Geometry Vertices count is not a multiple of 3.".into());
    }
    let positions: Vec<Vec3> = raw_verts
        .as_chunks::<3>()
        .0
        .iter()
        .map(|c| Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32))
        .collect();
    if positions.is_empty() {
        return Ok(None);
    }

    let raw_indices = indices_node
        .i32_array()
        .ok_or("FBX Geometry missing PolygonVertexIndex array")?;
    if raw_indices.is_empty() {
        return Ok(None);
    }

    // Parse optional Normal, UV, and Material layers.
    let normal_layer = node
        .child("LayerElementNormal")
        .and_then(parse_normal_layer);
    let uv_layer = node.child("LayerElementUV").and_then(parse_uv_layer);
    let mat_layer = node
        .child("LayerElementMaterial")
        .and_then(parse_material_layer);

    let mut buckets: HashMap<usize, MeshData> = HashMap::new();
    let mut polygon: Vec<(usize, usize)> = Vec::new(); // (vertex_index, poly_vert_index)
    let mut poly_idx = 0usize;
    let mut skipped_polygons = 0usize;

    for (pv_idx, &raw) in raw_indices.iter().enumerate() {
        let is_end = raw < 0;
        let v_idx = if is_end { !raw } else { raw };
        let v_idx = usize::try_from(v_idx).map_err(|_| "Negative decoded FBX vertex index")?;
        if v_idx >= positions.len() {
            return Err(format!(
                "FBX PolygonVertexIndex {v_idx} out of bounds (vertices: {}).",
                positions.len()
            ));
        }
        polygon.push((v_idx, pv_idx));

        if is_end {
            if polygon.len() < 3 || polygon.len() > MAX_POLYGON_VERTS {
                skipped_polygons += 1;
            } else {
                let slot = mat_layer
                    .as_ref()
                    .map_or(0, |ml| ml.slot_for_polygon(poly_idx));
                let mesh = buckets.entry(slot).or_default();
                emit_polygon(
                    mesh,
                    &positions,
                    &polygon,
                    poly_idx,
                    normal_layer.as_ref(),
                    uv_layer.as_ref(),
                );
            }
            polygon.clear();
            poly_idx += 1;
        }
    }
    // Handle any trailing unterminated polygon gracefully.
    if polygon.len() >= 3 && polygon.len() <= MAX_POLYGON_VERTS {
        let slot = mat_layer
            .as_ref()
            .map_or(0, |ml| ml.slot_for_polygon(poly_idx));
        let mesh = buckets.entry(slot).or_default();
        emit_polygon(
            mesh,
            &positions,
            &polygon,
            poly_idx,
            normal_layer.as_ref(),
            uv_layer.as_ref(),
        );
    } else if !polygon.is_empty() {
        skipped_polygons += 1;
    }

    let mut submeshes: Vec<(usize, MeshData)> = buckets
        .into_iter()
        .filter(|(_, m)| !m.indices.is_empty())
        .collect();
    submeshes.sort_by_key(|(slot, _)| *slot);

    Ok(Some((
        id,
        ParsedGeometry {
            name: clean_fbx_name(&raw_name),
            submeshes,
            skipped_polygons,
        },
    )))
}

fn parse_normal_layer(node: &FbxNode) -> Option<NormalLayer> {
    let mapping = node
        .child("MappingInformationType")
        .and_then(FbxNode::first_str)
        .and_then(MappingMode::parse)?;
    let reference = node
        .child("ReferenceInformationType")
        .and_then(FbxNode::first_str)
        .map(ReferenceMode::parse)
        .unwrap_or(ReferenceMode::Direct);
    let raw = node.child("Normals")?.f64_array()?;
    let values: Vec<Vec3> = raw
        .as_chunks::<3>()
        .0
        .iter()
        .map(|c| Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32).normalize_or_zero())
        .collect();
    let indices = node
        .child("NormalsIndex")
        .and_then(FbxNode::i32_array)
        .unwrap_or_default();
    Some(NormalLayer {
        mapping,
        reference,
        values,
        indices,
    })
}

fn parse_uv_layer(node: &FbxNode) -> Option<UvLayer> {
    let mapping = node
        .child("MappingInformationType")
        .and_then(FbxNode::first_str)
        .and_then(MappingMode::parse)?;
    let reference = node
        .child("ReferenceInformationType")
        .and_then(FbxNode::first_str)
        .map(ReferenceMode::parse)
        .unwrap_or(ReferenceMode::Direct);
    let raw = node.child("UV")?.f64_array()?;
    let values: Vec<Vec2> = raw
        .as_chunks::<2>()
        .0
        .iter()
        // FBX uses bottom-left UV origin; flip V to top-left matching Bevy/glTF/OBJ.
        .map(|c| Vec2::new(c[0] as f32, 1.0 - c[1] as f32))
        .collect();
    let indices = node
        .child("UVIndex")
        .and_then(FbxNode::i32_array)
        .unwrap_or_default();
    Some(UvLayer {
        mapping,
        reference,
        values,
        indices,
    })
}

fn parse_material_layer(node: &FbxNode) -> Option<MaterialLayer> {
    let mapping = node
        .child("MappingInformationType")
        .and_then(FbxNode::first_str)
        .and_then(MappingMode::parse)?;
    let indices = node.child("Materials")?.i32_array().unwrap_or_default();
    Some(MaterialLayer { mapping, indices })
}

fn emit_polygon(
    mesh: &mut MeshData,
    positions: &[Vec3],
    polygon: &[(usize, usize)],
    poly_idx: usize,
    normals: Option<&NormalLayer>,
    uvs: Option<&UvLayer>,
) {
    // Newell's method computes a robust polygon normal for quads and concave n-gons.
    let mut face_normal = Vec3::ZERO;
    for i in 0..polygon.len() {
        let a = positions[polygon[i].0];
        let b = positions[polygon[(i + 1) % polygon.len()].0];
        face_normal.x += (a.y - b.y) * (a.z + b.z);
        face_normal.y += (a.z - b.z) * (a.x + b.x);
        face_normal.z += (a.x - b.x) * (a.y + b.y);
    }
    let Some(face_normal) = face_normal.try_normalize() else {
        return;
    };

    let tris: Vec<[usize; 3]> = if polygon.len() == 3 {
        vec![[0, 1, 2]]
    } else {
        let axis_u = face_normal.any_orthonormal_vector();
        let axis_v = face_normal.cross(axis_u);
        let plane: Vec<Vec2> = polygon
            .iter()
            .map(|&(vi, _)| {
                let p = positions[vi];
                Vec2::new(p.dot(axis_u), p.dot(axis_v))
            })
            .collect();
        let ear = triangulate(&plane);
        if ear.len() == polygon.len() - 2 {
            ear
        } else {
            // Convex fan fallback when ear-clipping rejects nearly-collinear vertices.
            (1..polygon.len() - 1).map(|i| [0, i, i + 1]).collect()
        }
    };

    for tri in tris {
        for local_i in tri {
            let (vi, pvi) = polygon[local_i];
            let p = positions[vi];
            let n = normals
                .and_then(|nl| nl.sample(poly_idx, pvi, vi))
                .and_then(Vec3::try_normalize)
                .unwrap_or(face_normal);
            let uv = uvs
                .and_then(|ul| ul.sample(poly_idx, pvi, vi))
                .unwrap_or(Vec2::ZERO);

            mesh.indices.push(mesh.positions.len() as u32);
            mesh.positions.push(p.to_array());
            mesh.normals.push(n.to_array());
            mesh.uvs.push(uv.to_array());
        }
    }
}

struct ParsedModel {
    name: String,
    transform: Transform,
    geometric_transform: Transform,
}

fn parse_model_node(node: &FbxNode) -> (i64, ParsedModel) {
    let (id, raw_name, _subtype) = parse_object_header(node);
    let mut lcl_t = Vec3::ZERO;
    let mut lcl_r = Vec3::ZERO;
    let mut lcl_s = Vec3::ONE;
    let mut pre_r = Vec3::ZERO;
    let mut rot_order = 0i32;
    let mut geo_t = Vec3::ZERO;
    let mut geo_r = Vec3::ZERO;
    let mut geo_s = Vec3::ONE;

    if let Some(props) = node
        .child("Properties70")
        .or_else(|| node.child("Properties60"))
    {
        for p in props
            .children_named("P")
            .chain(props.children_named("Property"))
        {
            let Some(prop_name) = p.first_str() else {
                continue;
            };
            match prop_name {
                "Lcl Translation" => {
                    if let Some(v) = prop_vec3(p) {
                        lcl_t = v;
                    }
                }
                "Lcl Rotation" => {
                    if let Some(v) = prop_vec3(p) {
                        lcl_r = v;
                    }
                }
                "Lcl Scaling" => {
                    if let Some(v) = prop_vec3(p) {
                        lcl_s = v;
                    }
                }
                "PreRotation" => {
                    if let Some(v) = prop_vec3(p) {
                        pre_r = v;
                    }
                }
                "RotationOrder" => {
                    if let Some(o) = prop_scalar_i64(p) {
                        rot_order = o as i32;
                    }
                }
                "GeometricTranslation" => {
                    if let Some(v) = prop_vec3(p) {
                        geo_t = v;
                    }
                }
                "GeometricRotation" => {
                    if let Some(v) = prop_vec3(p) {
                        geo_r = v;
                    }
                }
                "GeometricScaling" => {
                    if let Some(v) = prop_vec3(p) {
                        geo_s = v;
                    }
                }
                _ => {}
            }
        }
    }

    let rotation = fbx_euler_to_quat(pre_r, 0) * fbx_euler_to_quat(lcl_r, rot_order);
    let transform = Transform {
        translation: lcl_t,
        rotation,
        scale: lcl_s,
    };
    let geometric_transform = Transform {
        translation: geo_t,
        rotation: fbx_euler_to_quat(geo_r, 0),
        scale: geo_s,
    };
    let name = clean_fbx_name(&raw_name);
    (
        id,
        ParsedModel {
            name: if name.is_empty() {
                format!("Node {id}")
            } else {
                name
            },
            transform,
            geometric_transform,
        },
    )
}

/// Converts FBX Euler angles (in degrees) using FBX's `RotationOrder` into a quaternion.
///
/// In FBX, order `0` (`eEulerXYZ`) rotates X first, then Y, then Z (`Rz * Ry * Rx`),
/// matching `EulerRot::ZYX` in glam.
fn fbx_euler_to_quat(deg: Vec3, order: i32) -> Quat {
    let rx = deg.x.to_radians();
    let ry = deg.y.to_radians();
    let rz = deg.z.to_radians();
    match order {
        1 => Quat::from_euler(EulerRot::YZX, ry, rz, rx), // XZY: Ry * Rz * Rx
        2 => Quat::from_euler(EulerRot::XZY, rx, rz, ry), // YZX: Rx * Rz * Ry
        3 => Quat::from_euler(EulerRot::ZXY, rz, rx, ry), // YXZ: Rz * Rx * Ry
        4 => Quat::from_euler(EulerRot::YXZ, ry, rx, rz), // ZXY: Ry * Rx * Rz
        5 => Quat::from_euler(EulerRot::XYZ, rx, ry, rz), // ZYX: Rx * Ry * Rz
        _ => Quat::from_euler(EulerRot::ZYX, rz, ry, rx), // XYZ: Rz * Ry * Rx
    }
}

fn parse_material_node(node: &FbxNode) -> (i64, ImportedMaterial) {
    let (id, _name, _subtype) = parse_object_header(node);
    let mut diffuse = Vec3::splat(0.8);
    let mut diffuse_factor = 1.0_f32;
    let mut emissive = Vec3::ZERO;
    let mut emissive_factor = 1.0_f32;
    let mut roughness = 0.8_f32;
    let mut metallic = 0.0_f32;
    let mut alpha = 1.0_f32;

    if let Some(props) = node
        .child("Properties70")
        .or_else(|| node.child("Properties60"))
    {
        for p in props
            .children_named("P")
            .chain(props.children_named("Property"))
        {
            let Some(prop_name) = p.first_str() else {
                continue;
            };
            match prop_name {
                "DiffuseColor" | "Diffuse" | "BaseColor" => {
                    if let Some(c) = prop_vec3(p) {
                        diffuse = c;
                    }
                }
                "DiffuseFactor" => {
                    if let Some(v) = prop_scalar_f64(p) {
                        diffuse_factor = (v as f32).clamp(0.0, 2.0);
                    }
                }
                "EmissiveColor" | "Emissive" => {
                    if let Some(c) = prop_vec3(p) {
                        emissive = c;
                    }
                }
                "EmissiveFactor" => {
                    if let Some(v) = prop_scalar_f64(p) {
                        emissive_factor = (v as f32).max(0.0);
                    }
                }
                "Roughness" => {
                    if let Some(v) = prop_scalar_f64(p) {
                        roughness = (v as f32).clamp(0.04, 1.0);
                    }
                }
                "Shininess" | "ShininessExponent" => {
                    if let Some(v) = prop_scalar_f64(p) {
                        // Convert Phong shininess exponent to approximate perceptual roughness.
                        let s = (v as f32).max(0.0);
                        roughness = (2.0 / (s + 2.0)).powf(0.25).clamp(0.04, 1.0);
                    }
                }
                "Metalness" | "Metallic" | "ReflectionFactor" => {
                    if let Some(v) = prop_scalar_f64(p) {
                        metallic = (v as f32).clamp(0.0, 1.0);
                    }
                }
                "Opacity" => {
                    if let Some(v) = prop_scalar_f64(p) {
                        alpha = (v as f32).clamp(0.0, 1.0);
                    }
                }
                "TransparencyFactor" => {
                    if let Some(v) = prop_scalar_f64(p) {
                        let t = (v as f32).clamp(0.0, 1.0);
                        // FBX TransparencyFactor is 0 = opaque, 1 = fully transparent.
                        if t > 0.0 && alpha >= 0.999 {
                            alpha = (1.0 - t).clamp(0.0, 1.0);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let c = (diffuse * diffuse_factor).clamp(Vec3::ZERO, Vec3::ONE);
    let e = (emissive * emissive_factor).max(Vec3::ZERO);
    let material = StandardMaterial {
        base_color: Color::srgba(c.x, c.y, c.z, alpha),
        emissive: LinearRgba::rgb(e.x, e.y, e.z),
        metallic,
        perceptual_roughness: roughness,
        alpha_mode: if alpha < 0.999 {
            AlphaMode::Blend
        } else {
            AlphaMode::Opaque
        },
        ..default()
    };
    (
        id,
        ImportedMaterial {
            material,
            ..default()
        },
    )
}

fn parse_texture_node(node: &FbxNode) -> Option<(i64, String)> {
    let (id, _, _) = parse_object_header(node);
    let file = node
        .child("RelativeFilename")
        .and_then(FbxNode::first_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            node.child("FileName")
                .and_then(FbxNode::first_str)
                .filter(|s| !s.is_empty())
        })?;
    Some((id, file.replace('\\', "/")))
}

/// Extracts `(id, raw_name, subtype)` from an FBX object node (`Geometry`, `Model`, `Material`, `Texture`).
fn parse_object_header(node: &FbxNode) -> (i64, String, String) {
    match node.properties.as_slice() {
        [p0, p1, p2, ..] if p0.as_i64().is_some() => (
            p0.as_i64().unwrap(),
            p1.as_str().unwrap_or("").to_owned(),
            p2.as_str().unwrap_or("").to_owned(),
        ),
        [p0, p1, ..] if p0.as_i64().is_some() => (
            p0.as_i64().unwrap(),
            p1.as_str().unwrap_or("").to_owned(),
            String::new(),
        ),
        // FBX 6.x ASCII objects omit numeric IDs: `Model: "Model::Box", "Mesh"`.
        [p0, p1, ..] => {
            let name = p0.as_str().unwrap_or("").to_owned();
            let id = stable_name_id(&name);
            (id, name, p1.as_str().unwrap_or("").to_owned())
        }
        [p0] => {
            let name = p0.as_str().unwrap_or("").to_owned();
            (stable_name_id(&name), name, String::new())
        }
        [] => (0, String::new(), String::new()),
    }
}

fn stable_name_id(name: &str) -> i64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in name.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    (h & 0x7fff_ffff_ffff_ffff) as i64
}

fn clone_mesh(m: &MeshData) -> MeshData {
    MeshData {
        positions: m.positions.clone(),
        normals: m.normals.clone(),
        uvs: m.uvs.clone(),
        colors: m.colors.clone(),
        indices: m.indices.clone(),
    }
}

fn apply_transform_to_mesh(mesh: &mut MeshData, transform: Transform) {
    if transform == Transform::IDENTITY {
        return;
    }
    let mat = transform.to_matrix();
    let normal_mat = mat.inverse().transpose();
    for p in &mut mesh.positions {
        *p = mat.transform_point3(Vec3::from(*p)).to_array();
    }
    for n in &mut mesh.normals {
        *n = normal_mat
            .transform_vector3(Vec3::from(*n))
            .normalize_or_zero()
            .to_array();
    }
}

fn build_model(path: &Path, roots: &[FbxNode]) -> Read<Model> {
    let global = parse_global_settings(roots);
    let mut model = Model {
        unit_scale: Some(global.unit_scale_m),
        z_up: Some(global.up_axis == 2 && global.up_sign >= 0),
        ..default()
    };
    // Index 0 is always the default fallback material.
    model.materials.push(ImportedMaterial::default());

    let mut geometries: HashMap<i64, ParsedGeometry> = HashMap::new();
    let mut geometry_order: Vec<i64> = Vec::new();
    let mut fbx_models: HashMap<i64, ParsedModel> = HashMap::new();
    let mut model_order: Vec<i64> = Vec::new();
    let mut mat_map: HashMap<i64, usize> = HashMap::new();
    let mut textures: HashMap<i64, String> = HashMap::new();
    let mut total_skipped_polys = 0usize;

    if let Some(objects) = roots.iter().find(|n| n.name == "Objects") {
        for child in &objects.children {
            match child.name.as_str() {
                "Geometry" => {
                    if let Some((id, geom)) = parse_geometry(child)? {
                        total_skipped_polys += geom.skipped_polygons;
                        if !geom.submeshes.is_empty() {
                            if !geometries.contains_key(&id) {
                                geometry_order.push(id);
                            }
                            geometries.insert(id, geom);
                        }
                    }
                }
                "Model" => {
                    let (id, parsed) = parse_model_node(child);
                    if !fbx_models.contains_key(&id) {
                        model_order.push(id);
                    }
                    fbx_models.insert(id, parsed);
                }
                "Material" => {
                    let (id, mat) = parse_material_node(child);
                    let idx = model.materials.len();
                    model.materials.push(mat);
                    mat_map.insert(id, idx);
                }
                "Texture" => {
                    if let Some((id, file)) = parse_texture_node(child) {
                        textures.insert(id, file);
                    }
                }
                _ => {}
            }
        }
    }

    // Parse Connections (`OO` and `OP`).
    let mut model_parent: HashMap<i64, i64> = HashMap::new();
    let mut model_geoms: HashMap<i64, Vec<i64>> = HashMap::new();
    let mut model_mats: HashMap<i64, Vec<usize>> = HashMap::new();
    let mut connected_geoms: HashSet<i64> = HashSet::new();

    if let Some(conns) = roots.iter().find(|n| n.name == "Connections") {
        for c in conns
            .children_named("C")
            .chain(conns.children_named("Connect"))
        {
            let Some(kind) = c.properties.first().and_then(FbxProperty::as_str) else {
                continue;
            };
            let child_id = c
                .properties
                .get(1)
                .and_then(FbxProperty::as_i64)
                .or_else(|| {
                    c.properties
                        .get(1)
                        .and_then(FbxProperty::as_str)
                        .map(stable_name_id)
                });
            let parent_id = c
                .properties
                .get(2)
                .and_then(FbxProperty::as_i64)
                .or_else(|| {
                    c.properties
                        .get(2)
                        .and_then(FbxProperty::as_str)
                        .map(stable_name_id)
                });
            let (Some(child_id), Some(parent_id)) = (child_id, parent_id) else {
                continue;
            };
            let prop_name = c.properties.get(3).and_then(FbxProperty::as_str);

            if kind == "OO" {
                if geometries.contains_key(&child_id) && fbx_models.contains_key(&parent_id) {
                    model_geoms.entry(parent_id).or_default().push(child_id);
                    connected_geoms.insert(child_id);
                } else if let Some(&mat_idx) = mat_map.get(&child_id)
                    && fbx_models.contains_key(&parent_id)
                {
                    model_mats.entry(parent_id).or_default().push(mat_idx);
                } else if fbx_models.contains_key(&child_id)
                    && (parent_id == 0 || fbx_models.contains_key(&parent_id))
                {
                    model_parent.insert(child_id, parent_id);
                }
            } else if kind == "OP"
                && let Some(tex_file) = textures.get(&child_id)
                && let Some(&mat_idx) = mat_map.get(&parent_id)
            {
                let slot_name = prop_name.unwrap_or("");
                let is_srgb =
                    !matches!(slot_name, "NormalMap" | "Bump" | "Roughness" | "Metalness");
                if let Some(tex_idx) = try_load_fbx_texture(path, tex_file, is_srgb, &mut model) {
                    match slot_name {
                        "DiffuseColor" | "BaseColor" => {
                            model.materials[mat_idx].base_color = Some(tex_idx);
                        }
                        "NormalMap" | "Bump" => {
                            model.materials[mat_idx].normal = Some(tex_idx);
                        }
                        "EmissiveColor" => {
                            model.materials[mat_idx].emissive = Some(tex_idx);
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    // Exotic axis configurations (X-up or negative sign) get a root basis rotation.
    let exotic_root_rot = match (global.up_axis, global.up_sign) {
        (0, s) => {
            model
                .warnings
                .push("Converted X-up FBX axis orientation to Y-up.".into());
            Some(Quat::from_rotation_z(if s >= 0 {
                std::f32::consts::FRAC_PI_2
            } else {
                -std::f32::consts::FRAC_PI_2
            }))
        }
        (1, s) if s < 0 => Some(Quat::from_rotation_x(std::f32::consts::PI)),
        (2, s) if s < 0 => Some(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)),
        _ => None,
    };

    // Emit Model hierarchy in parent-before-child order with cycle protection.
    let mut node_indices: HashMap<i64, usize> = HashMap::new();
    let mut visiting: HashSet<i64> = HashSet::new();

    #[allow(clippy::too_many_arguments)]
    fn emit_model_recursive(
        id: i64,
        fbx_models: &HashMap<i64, ParsedModel>,
        model_parent: &HashMap<i64, i64>,
        model_geoms: &HashMap<i64, Vec<i64>>,
        model_mats: &HashMap<i64, Vec<usize>>,
        geometries: &HashMap<i64, ParsedGeometry>,
        exotic_root_rot: Option<Quat>,
        node_indices: &mut HashMap<i64, usize>,
        visiting: &mut HashSet<i64>,
        out: &mut Model,
    ) -> Option<usize> {
        if let Some(&idx) = node_indices.get(&id) {
            return Some(idx);
        }
        if !visiting.insert(id) {
            return None; // Break cycle safely.
        }
        let parsed = fbx_models.get(&id)?;
        let parent_idx = model_parent
            .get(&id)
            .copied()
            .filter(|&pid| pid != 0 && pid != id && fbx_models.contains_key(&pid))
            .and_then(|pid| {
                emit_model_recursive(
                    pid,
                    fbx_models,
                    model_parent,
                    model_geoms,
                    model_mats,
                    geometries,
                    exotic_root_rot,
                    node_indices,
                    visiting,
                    out,
                )
            });

        let mut transform = parsed.transform;
        if parent_idx.is_none()
            && let Some(rot) = exotic_root_rot
        {
            transform = Transform::from_rotation(rot) * transform;
        }

        let geom_ids = model_geoms.get(&id).map(Vec::as_slice).unwrap_or(&[]);
        let mats = model_mats.get(&id).map(Vec::as_slice).unwrap_or(&[]);
        let mut built_parts = Vec::new();
        for gid in geom_ids {
            if let Some(geom) = geometries.get(gid) {
                for (slot, submesh) in &geom.submeshes {
                    let mut mesh = clone_mesh(submesh);
                    apply_transform_to_mesh(&mut mesh, parsed.geometric_transform);
                    let material = mats.get(*slot).copied().unwrap_or(0);
                    let part_idx = out.parts.len();
                    out.parts.push(Part {
                        mesh,
                        tangents: None,
                        material,
                    });
                    built_parts.push((geom.name.clone(), part_idx));
                }
            }
        }

        let this_idx = if built_parts.len() == 1 {
            out.node(
                parsed.name.clone(),
                parent_idx,
                transform,
                Some(built_parts[0].1),
            )
        } else {
            let group_idx = out.node(parsed.name.clone(), parent_idx, transform, None);
            for (gname, part_idx) in built_parts {
                let child_name = if gname.is_empty() {
                    format!("{} part {}", parsed.name, part_idx + 1)
                } else {
                    gname
                };
                out.node(
                    child_name,
                    Some(group_idx),
                    Transform::IDENTITY,
                    Some(part_idx),
                );
            }
            group_idx
        };

        visiting.remove(&id);
        node_indices.insert(id, this_idx);
        Some(this_idx)
    }

    for &id in &model_order {
        emit_model_recursive(
            id,
            &fbx_models,
            &model_parent,
            &model_geoms,
            &model_mats,
            &geometries,
            exotic_root_rot,
            &mut node_indices,
            &mut visiting,
            &mut model,
        );
    }

    // Emit any standalone geometries not linked to a Model (e.g. minimal ASCII FBX snippets).
    for &gid in &geometry_order {
        if connected_geoms.contains(&gid) {
            continue;
        }
        if let Some(geom) = geometries.get(&gid) {
            let root_transform = exotic_root_rot
                .map(Transform::from_rotation)
                .unwrap_or_default();
            for (slot, submesh) in &geom.submeshes {
                let part_idx = model.parts.len();
                model.parts.push(Part {
                    mesh: clone_mesh(submesh),
                    tangents: None,
                    material: *slot.min(&0),
                });
                let name = if geom.name.is_empty() {
                    format!("Mesh {}", part_idx + 1)
                } else {
                    geom.name.clone()
                };
                model.node(name, None, root_transform, Some(part_idx));
            }
        }
    }

    if total_skipped_polys > 0 {
        model.warnings.push(format!(
            "Skipped {total_skipped_polys} non-polygon element(s)."
        ));
    }

    for part in &mut model.parts {
        validate(&mut part.mesh)?;
    }

    Ok(model)
}

fn try_load_fbx_texture(
    fbx_path: &Path,
    tex_file: &str,
    is_srgb: bool,
    model: &mut Model,
) -> Option<usize> {
    let ext = Path::new(tex_file)
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let candidate = Path::new(tex_file)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(tex_file);
    let bytes = dependency(fbx_path, tex_file)
        .or_else(|_| dependency(fbx_path, candidate))
        .ok();
    let Some(bytes) = bytes else {
        model
            .warnings
            .push(format!("Texture '{tex_file}' not found beside FBX."));
        return None;
    };
    match model.texture(&bytes, &ext, is_srgb) {
        Ok(idx) => Some(idx),
        Err(err) => {
            model
                .warnings
                .push(format!("Skipped texture '{tex_file}': {err}"));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::load;
    use super::inflate::{adler32, decompress_zlib};
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("tecta-fbx-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Wraps raw bytes in a valid RFC 1950 zlib stream using stored DEFLATE blocks.
    fn zlib_stored(raw: &[u8]) -> Vec<u8> {
        let mut out = vec![0x78, 0x01];
        let mut offset = 0usize;
        loop {
            let chunk_len = (raw.len() - offset).min(65535);
            let is_final = offset + chunk_len == raw.len();
            out.push(u8::from(is_final));
            let len16 = chunk_len as u16;
            out.extend_from_slice(&len16.to_le_bytes());
            out.extend_from_slice(&(!len16).to_le_bytes());
            out.extend_from_slice(&raw[offset..offset + chunk_len]);
            offset += chunk_len;
            if is_final {
                break;
            }
        }
        out.extend_from_slice(&adler32(raw).to_be_bytes());
        out
    }

    /// Minimal Binary FBX 7.x writer for deterministic unit tests (supports 7400 32-bit & 7500 64-bit).
    struct BinFbxNode {
        name: String,
        props: Vec<FbxProperty>,
        children: Vec<BinFbxNode>,
        compress_arrays: bool,
    }

    impl BinFbxNode {
        fn new(name: &str, props: Vec<FbxProperty>, children: Vec<BinFbxNode>) -> Self {
            Self {
                name: name.to_owned(),
                props,
                children,
                compress_arrays: false,
            }
        }

        fn compressed(mut self) -> Self {
            self.compress_arrays = true;
            self
        }

        fn write(&self, out: &mut Vec<u8>, is_64: bool) {
            let header_pos = out.len();
            let header_size = if is_64 { 25 } else { 13 };
            out.resize(out.len() + header_size, 0);
            out.extend_from_slice(self.name.as_bytes());

            let props_start = out.len();
            for prop in &self.props {
                write_bin_prop(out, prop, self.compress_arrays);
            }
            let prop_list_len = out.len() - props_start;

            if !self.children.is_empty() {
                for child in &self.children {
                    child.write(out, is_64);
                }
                // Null sentinel ending child list.
                out.resize(out.len() + header_size, 0);
            }
            let end_offset = out.len();

            if is_64 {
                out[header_pos..header_pos + 8].copy_from_slice(&(end_offset as u64).to_le_bytes());
                out[header_pos + 8..header_pos + 16]
                    .copy_from_slice(&(self.props.len() as u64).to_le_bytes());
                out[header_pos + 16..header_pos + 24]
                    .copy_from_slice(&(prop_list_len as u64).to_le_bytes());
                out[header_pos + 24] = self.name.len() as u8;
            } else {
                out[header_pos..header_pos + 4].copy_from_slice(&(end_offset as u32).to_le_bytes());
                out[header_pos + 4..header_pos + 8]
                    .copy_from_slice(&(self.props.len() as u32).to_le_bytes());
                out[header_pos + 8..header_pos + 12]
                    .copy_from_slice(&(prop_list_len as u32).to_le_bytes());
                out[header_pos + 12] = self.name.len() as u8;
            }
        }
    }

    fn write_bin_prop(out: &mut Vec<u8>, prop: &FbxProperty, compress: bool) {
        match prop {
            FbxProperty::I32(v) => {
                out.push(b'I');
                out.extend_from_slice(&v.to_le_bytes());
            }
            FbxProperty::I64(v) => {
                out.push(b'L');
                out.extend_from_slice(&v.to_le_bytes());
            }
            FbxProperty::F64(v) => {
                out.push(b'D');
                out.extend_from_slice(&v.to_le_bytes());
            }
            FbxProperty::String(s) => {
                out.push(b'S');
                out.extend_from_slice(&(s.len() as u32).to_le_bytes());
                out.extend_from_slice(s.as_bytes());
            }
            FbxProperty::F64Array(vals) => {
                out.push(b'd');
                let raw: Vec<u8> = vals.iter().flat_map(|v| v.to_le_bytes()).collect();
                write_bin_array(out, vals.len(), &raw, compress);
            }
            FbxProperty::I32Array(vals) => {
                out.push(b'i');
                let raw: Vec<u8> = vals.iter().flat_map(|v| v.to_le_bytes()).collect();
                write_bin_array(out, vals.len(), &raw, compress);
            }
            _ => unreachable!("unused property variant in test builder"),
        }
    }

    fn write_bin_array(out: &mut Vec<u8>, len: usize, raw: &[u8], compress: bool) {
        out.extend_from_slice(&(len as u32).to_le_bytes());
        if compress {
            let z = zlib_stored(raw);
            out.extend_from_slice(&1u32.to_le_bytes());
            out.extend_from_slice(&(z.len() as u32).to_le_bytes());
            out.extend_from_slice(&z);
        } else {
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
            out.extend_from_slice(raw);
        }
    }

    fn build_binary_fbx(version: u32, roots: &[BinFbxNode]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(BINARY_MAGIC);
        out.extend_from_slice(&version.to_le_bytes());
        let is_64 = version >= 7500;
        for node in roots {
            node.write(&mut out, is_64);
        }
        let null_len = if is_64 { 25 } else { 13 };
        out.resize(out.len() + null_len, 0);
        out
    }

    #[test]
    fn ascii_fbx_triangles_quads_ngons_normals_uvs_transforms_units_and_materials() {
        let dir = temp_dir("ascii");
        let path = dir.join("scene.fbx");
        // Includes:
        // - GlobalSettings: UnitScaleFactor = 1.0 (cm -> 0.01 m), UpAxis = 2 (Z-up)
        // - Geometry 100: 1 triangle + 1 quad + 1 pentagon (5-gon) with negative bitwise-NOT ends
        //   - LayerElementNormal: ByPolygonVertex / Direct
        //   - LayerElementUV: ByPolygonVertex / IndexToDirect (verifying V flip)
        //   - LayerElementMaterial: ByPolygon splitting into 2 material slots
        // - Geometry 101: 1 triangle with ByVertice / IndexToDirect normals
        // - Parent/Child Model hierarchy with Lcl Translation, Rotation, Scaling
        let ascii = r#"; FBX 7.4.0 project file
FBXHeaderExtension: {
    FBXVersion: 7400
}
GlobalSettings: {
    Properties70: {
        P: "UpAxis", "int", "Integer", "",2
        P: "UpAxisSign", "int", "Integer", "",1
        P: "UnitScaleFactor", "double", "Number", "",1.0
    }
}
Objects: {
    Geometry: 100, "Geometry::HallWall", "Mesh" {
        Vertices: *12 {
            a: 0,0,0, 100,0,0, 50,100,0,
               0,0,10, 100,0,10, 100,100,10, 0,100,10,
               0,0,20, 100,0,20, 120,60,20, 50,110,20, -20,60,20
        }
        PolygonVertexIndex: *12 {
            a: 0,1,-3, 3,4,5,-7, 7,8,9,10,-12
        }
        LayerElementNormal: 0 {
            MappingInformationType: "ByPolygonVertex"
            ReferenceInformationType: "Direct"
            Normals: *36 {
                a: 0,0,1, 0,0,1, 0,0,1,
                   0,0,1, 0,0,1, 0,0,1, 0,0,1,
                   0,0,1, 0,0,1, 0,0,1, 0,0,1, 0,0,1
            }
        }
        LayerElementUV: 0 {
            MappingInformationType: "ByPolygonVertex"
            ReferenceInformationType: "IndexToDirect"
            UV: *4 {
                a: 0.25,0.2, 0.75,0.8
            }
            UVIndex: *12 {
                a: 0,1,0, 0,1,0,1, 0,1,0,1,0
            }
        }
        LayerElementMaterial: 0 {
            MappingInformationType: "ByPolygon"
            ReferenceInformationType: "IndexToDirect"
            Materials: *3 {
                a: 0,1,1
            }
        }
    }
    Geometry: 101, "Geometry::Column", "Mesh" {
        Vertices: *9 {
            a: 0,0,0, 50,0,0, 0,50,0
        }
        PolygonVertexIndex: *3 {
            a: 0,1,-3
        }
        LayerElementNormal: 0 {
            MappingInformationType: "ByVertice"
            ReferenceInformationType: "IndexToDirect"
            Normals: *6 {
                a: 0,1,0, 0,0,1
            }
            NormalsIndex: *3 {
                a: 1,1,1
            }
        }
    }
    Model: 200, "Model::Building", "Null" {
        Properties70: {
            P: "Lcl Translation", "Lcl Translation", "", "A",10,20,30
            P: "Lcl Rotation", "Lcl Rotation", "", "A",0,90,0
            P: "Lcl Scaling", "Lcl Scaling", "", "A",2,2,2
        }
    }
    Model: 201, "Model::WallNode", "Mesh" {
        Properties70: {
            P: "Lcl Translation", "Lcl Translation", "", "A",5,0,0
        }
    }
    Model: 202, "Model::ColumnNode", "Mesh" {
        Properties70: {
            P: "Lcl Translation", "Lcl Translation", "", "A",0,0,50
        }
    }
    Material: 300, "Material::Stone", "" {
        Properties70: {
            P: "DiffuseColor", "Color", "", "A",0.8,0.6,0.4
            P: "Roughness", "Number", "", "A",0.65
        }
    }
    Material: 301, "Material::Glass", "" {
        Properties70: {
            P: "DiffuseColor", "Color", "", "A",0.2,0.5,0.9
            P: "Opacity", "Number", "", "A",0.5
        }
    }
}
Connections: {
    C: "OO",200,0
    C: "OO",201,200
    C: "OO",202,200
    C: "OO",100,201
    C: "OO",101,202
    C: "OO",300,201
    C: "OO",301,201
}
"#;
        fs::write(&path, ascii).unwrap();

        let model = load(&path).unwrap();
        // Unit scale (1 cm = 0.01 m) and Z-up detected cleanly.
        assert_eq!(model.unit_scale, Some(0.01));
        assert_eq!(model.z_up, Some(true));

        // 2 parts from Geometry 100 (slot 0 = 1 tri = 3 idx; slot 1 = quad 2 tris + pentagon 3 tris = 15 idx)
        // + 1 part from Geometry 101 (1 tri = 3 idx).
        assert_eq!(model.parts.len(), 3);
        assert_eq!(model.parts[0].mesh.indices.len(), 3);
        assert_eq!(model.parts[1].mesh.indices.len(), 15);
        assert_eq!(model.parts[2].mesh.indices.len(), 3);

        // UV V-flip: (0.25, 0.2) -> (0.25, 0.8).
        assert!((model.parts[0].mesh.uvs[0][0] - 0.25).abs() < 1e-5);
        assert!((model.parts[0].mesh.uvs[0][1] - 0.8).abs() < 1e-5);

        // Normals preserved for both ByPolygonVertex/Direct and ByVertice/IndexToDirect.
        assert_eq!(model.parts[0].mesh.normals[0], [0.0, 0.0, 1.0]);
        assert_eq!(model.parts[2].mesh.normals[0], [0.0, 0.0, 1.0]);

        // Materials parsed and bound to slots.
        assert_eq!(model.parts[0].material, 1);
        assert_eq!(model.parts[1].material, 2);
        let stone = &model.materials[1].material;
        assert!((stone.perceptual_roughness - 0.65).abs() < 1e-4);
        let glass = &model.materials[2].material;
        assert_eq!(glass.alpha_mode, AlphaMode::Blend);

        // Parent hierarchy and transforms preserved.
        let root_idx = model
            .nodes
            .iter()
            .position(|n| n.name == "Building")
            .unwrap();
        assert_eq!(model.nodes[root_idx].parent, None);
        assert_eq!(
            model.nodes[root_idx].transform.translation,
            Vec3::new(10.0, 20.0, 30.0)
        );
        assert_eq!(model.nodes[root_idx].transform.scale, Vec3::splat(2.0));
        let expected_rot = Quat::from_rotation_y(90.0_f32.to_radians());
        assert!(
            model.nodes[root_idx]
                .transform
                .rotation
                .abs_diff_eq(expected_rot, 1e-4)
        );
        let wall_idx = model
            .nodes
            .iter()
            .position(|n| n.name == "WallNode")
            .unwrap();
        assert_eq!(model.nodes[wall_idx].parent, Some(root_idx));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn binary_fbx_7400_uncompressed_and_7500_zlib_compressed() {
        let dir = temp_dir("binary");

        for (tag, version, compress) in [("v7400", 7400u32, false), ("v7500_zlib", 7500u32, true)] {
            let mut verts_node = BinFbxNode::new(
                "Vertices",
                vec![FbxProperty::F64Array(vec![
                    0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 2.0, 1.0, 0.0, 0.0, 1.0, 0.0,
                ])],
                vec![],
            );
            let mut idx_node = BinFbxNode::new(
                "PolygonVertexIndex",
                vec![FbxProperty::I32Array(vec![0, 1, 2, -4])],
                vec![],
            );
            let mut norm_node = BinFbxNode::new(
                "Normals",
                vec![FbxProperty::F64Array(vec![0.0, 0.0, 1.0])],
                vec![],
            );
            if compress {
                verts_node = verts_node.compressed();
                idx_node = idx_node.compressed();
                norm_node = norm_node.compressed();
            }

            let roots = vec![
                BinFbxNode::new(
                    "GlobalSettings",
                    vec![],
                    vec![BinFbxNode::new(
                        "Properties70",
                        vec![],
                        vec![
                            BinFbxNode::new(
                                "P",
                                vec![
                                    FbxProperty::String("UnitScaleFactor".into()),
                                    FbxProperty::String("double".into()),
                                    FbxProperty::String("Number".into()),
                                    FbxProperty::String(String::new()),
                                    FbxProperty::F64(100.0),
                                ],
                                vec![],
                            ),
                            BinFbxNode::new(
                                "P",
                                vec![
                                    FbxProperty::String("UpAxis".into()),
                                    FbxProperty::String("int".into()),
                                    FbxProperty::String("Integer".into()),
                                    FbxProperty::String(String::new()),
                                    FbxProperty::I32(1),
                                ],
                                vec![],
                            ),
                        ],
                    )],
                ),
                BinFbxNode::new(
                    "Objects",
                    vec![],
                    vec![
                        BinFbxNode::new(
                            "Geometry",
                            vec![
                                FbxProperty::I64(10),
                                FbxProperty::String("Panel\x00\x01Geometry".into()),
                                FbxProperty::String("Mesh".into()),
                            ],
                            vec![
                                verts_node,
                                idx_node,
                                BinFbxNode::new(
                                    "LayerElementNormal",
                                    vec![FbxProperty::I32(0)],
                                    vec![
                                        BinFbxNode::new(
                                            "MappingInformationType",
                                            vec![FbxProperty::String("ByPolygon".into())],
                                            vec![],
                                        ),
                                        BinFbxNode::new(
                                            "ReferenceInformationType",
                                            vec![FbxProperty::String("Direct".into())],
                                            vec![],
                                        ),
                                        norm_node,
                                    ],
                                ),
                            ],
                        ),
                        BinFbxNode::new(
                            "Model",
                            vec![
                                FbxProperty::I64(20),
                                FbxProperty::String("PanelNode\x00\x01Model".into()),
                                FbxProperty::String("Mesh".into()),
                            ],
                            vec![BinFbxNode::new(
                                "Properties70",
                                vec![],
                                vec![BinFbxNode::new(
                                    "P",
                                    vec![
                                        FbxProperty::String("Lcl Translation".into()),
                                        FbxProperty::String("Lcl Translation".into()),
                                        FbxProperty::String(String::new()),
                                        FbxProperty::String("A".into()),
                                        FbxProperty::F64(3.0),
                                        FbxProperty::F64(4.0),
                                        FbxProperty::F64(5.0),
                                    ],
                                    vec![],
                                )],
                            )],
                        ),
                        BinFbxNode::new(
                            "Material",
                            vec![
                                FbxProperty::I64(30),
                                FbxProperty::String("RedBrick\x00\x01Material".into()),
                                FbxProperty::String(String::new()),
                            ],
                            vec![BinFbxNode::new(
                                "Properties70",
                                vec![],
                                vec![BinFbxNode::new(
                                    "P",
                                    vec![
                                        FbxProperty::String("DiffuseColor".into()),
                                        FbxProperty::String("Color".into()),
                                        FbxProperty::String(String::new()),
                                        FbxProperty::String("A".into()),
                                        FbxProperty::F64(0.9),
                                        FbxProperty::F64(0.2),
                                        FbxProperty::F64(0.1),
                                    ],
                                    vec![],
                                )],
                            )],
                        ),
                    ],
                ),
                BinFbxNode::new(
                    "Connections",
                    vec![],
                    vec![
                        BinFbxNode::new(
                            "C",
                            vec![
                                FbxProperty::String("OO".into()),
                                FbxProperty::I64(20),
                                FbxProperty::I64(0),
                            ],
                            vec![],
                        ),
                        BinFbxNode::new(
                            "C",
                            vec![
                                FbxProperty::String("OO".into()),
                                FbxProperty::I64(10),
                                FbxProperty::I64(20),
                            ],
                            vec![],
                        ),
                        BinFbxNode::new(
                            "C",
                            vec![
                                FbxProperty::String("OO".into()),
                                FbxProperty::I64(30),
                                FbxProperty::I64(20),
                            ],
                            vec![],
                        ),
                    ],
                ),
            ];

            let bytes = build_binary_fbx(version, &roots);
            let path = dir.join(format!("{tag}.fbx"));
            fs::write(&path, bytes).unwrap();

            let model = load(&path).unwrap();
            assert_eq!(model.unit_scale, Some(1.0), "{tag}");
            assert_eq!(model.z_up, Some(false), "{tag}");
            assert_eq!(model.parts.len(), 1, "{tag}");
            assert_eq!(model.parts[0].mesh.indices.len(), 6, "{tag} quad = 2 tris");
            assert_eq!(model.parts[0].mesh.normals[0], [0.0, 0.0, 1.0], "{tag}");
            assert_eq!(model.parts[0].material, 1, "{tag}");
            assert_eq!(model.nodes[0].name, "PanelNode", "{tag}");
            assert_eq!(
                model.nodes[0].transform.translation,
                Vec3::new(3.0, 4.0, 5.0),
                "{tag}"
            );
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn zlib_inflate_handles_stored_fixed_huffman_and_rejects_corrupt() {
        // 1. Stored block round-trip.
        let payload = b"TECTA FBX binary payload test 0123456789";
        let stored = zlib_stored(payload);
        assert_eq!(decompress_zlib(&stored, payload.len()).unwrap(), payload);

        // 2. Fixed Huffman compressed stream (btype=1) with LZ77 back-reference for b"ABABABABABABABAB".
        let fixed_zlib: &[u8] = &[120, 156, 115, 116, 114, 68, 129, 0, 34, 216, 4, 25];
        assert_eq!(
            decompress_zlib(fixed_zlib, 64).unwrap(),
            b"ABABABABABABABAB"
        );

        // 3. Dynamic Huffman compressed stream (btype=2) for 256 bytes of repeating "ABCD".
        let dynamic_zlib: &[u8] = &[
            120, 1, 5, 193, 1, 1, 0, 0, 0, 130, 160, 109, 166, 255, 55, 5, 204, 152, 49, 99, 198,
            140, 25, 51, 102, 204, 152, 49, 99, 198, 140, 25, 51, 102, 204, 152, 49, 99, 198, 140,
            25, 51, 102, 204, 152, 49, 99, 198, 140, 25, 51, 102, 204, 152, 49, 99, 198, 140, 25,
            51, 102, 204, 152, 49, 99, 198, 140, 25, 51, 102, 204, 152, 49, 99, 198, 140, 25, 51,
            102, 204, 152, 49, 99, 198, 140, 25, 51, 102, 7, 98, 239, 66, 129,
        ];
        let expected_dyn: Vec<u8> = (0..256).map(|i| 65 + (i % 4) as u8).collect();
        assert_eq!(decompress_zlib(dynamic_zlib, 512).unwrap(), expected_dyn);

        // 4. Corrupt checksum, bad header, and size limit fail cleanly.
        let mut bad_crc = stored.clone();
        *bad_crc.last_mut().unwrap() ^= 0xff;
        assert!(decompress_zlib(&bad_crc, 1024).is_err());
        assert!(decompress_zlib(&[0x00, 0x00, 0x00, 0x00, 0x00, 0x00], 64).is_err());
        assert!(decompress_zlib(&stored, 4).is_err());
    }

    #[test]
    fn malformed_missing_and_unsupported_fbx_return_clean_errors() {
        let dir = temp_dir("errors");

        // Missing file.
        assert!(load(&dir.join("missing.fbx")).is_err());

        // Empty file.
        let empty = dir.join("empty.fbx");
        fs::write(&empty, b"").unwrap();
        assert!(load(&empty).is_err());

        // Unclosed ASCII block.
        let unclosed = dir.join("unclosed.fbx");
        fs::write(&unclosed, "Objects: { Geometry: 1, \"G\", \"Mesh\" {").unwrap();
        assert!(load(&unclosed).is_err());

        // Out-of-bounds PolygonVertexIndex.
        let oob = dir.join("oob.fbx");
        fs::write(
            &oob,
            "Objects: { Geometry: 1, \"Geometry::Bad\", \"Mesh\" { Vertices: *3 { a: 0,0,0 } PolygonVertexIndex: *3 { a: 0,1,-10 } } }",
        )
        .unwrap();
        assert!(load(&oob).is_err());

        // Unsupported Binary FBX version (6000).
        let old_bin = dir.join("old.fbx");
        let mut bytes = BINARY_MAGIC.to_vec();
        bytes.extend_from_slice(&6000u32.to_le_bytes());
        fs::write(&old_bin, &bytes).unwrap();
        let err = load(&old_bin).err().unwrap();
        assert!(err.contains("Unsupported Binary FBX version"), "err={err}");

        // Truncated Binary FBX node.
        let trunc = dir.join("trunc.fbx");
        let mut bytes = BINARY_MAGIC.to_vec();
        bytes.extend_from_slice(&7400u32.to_le_bytes());
        bytes.extend_from_slice(&[0xff, 0xff, 0x00, 0x00, 0x00]);
        fs::write(&trunc, &bytes).unwrap();
        assert!(load(&trunc).is_err());

        // Non-FBX binary garbage.
        let garbage = dir.join("garbage.fbx");
        fs::write(&garbage, [0x89, 0x50, 0x4e, 0x47, 0x00, 0x00, 0x01, 0x02]).unwrap();
        assert!(load(&garbage).is_err());

        // Valid ASCII FBX with no meshes.
        let no_mesh = dir.join("nomesh.fbx");
        fs::write(&no_mesh, "FBXHeaderExtension: { FBXVersion: 7400 }").unwrap();
        let err = load(&no_mesh).err().unwrap();
        assert!(err.contains("No triangle meshes"), "err={err}");

        let _ = fs::remove_dir_all(&dir);
    }
}
