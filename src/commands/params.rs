//! Typed parameters: each command lists its own once, and both the JSON
//! schema and the checks come from that list.

use bevy::prelude::{Vec2, Vec3};
use serde_json::{Map, Value, json};

use super::Error;

/// Farthest a coordinate may be from the origin, in metres.
pub const WORLD: f32 = 100_000.0;

#[derive(Clone, Copy)]
pub enum Type {
    Bool,
    Int(i64, i64),
    Num(f32, f32),
    Text,
    Choice(&'static [&'static str]),
    /// A scene object, level or material id.
    Id,
    /// One or more ids.
    Ids,
    /// `[x, z]` in plan, or any pair, within the range.
    Pair(f32, f32),
    /// `[x, y, z]`, each within the range.
    Triple(f32, f32),
    /// At least this many `[x, z]` points.
    Points(usize),
    /// Four lengths, -X, +X, -Z, +Z, each 0 to 100.
    Extensions,
    /// The steps of a batch.
    Steps,
    /// One or more of these names.
    Choices(&'static [&'static str]),
    /// An object with its own parameters.
    Fields(&'static [Param]),
    /// An object of settings the command names itself (checked by it).
    Settings,
    /// Two whole numbers, as an edge's two vertices.
    Edge,
    /// One or more edges.
    Edges,
}

#[derive(Clone, Copy)]
pub struct Param {
    pub name: &'static str,
    pub ty: Type,
    pub required: bool,
    pub doc: &'static str,
}

impl Param {
    pub const fn required(name: &'static str, ty: Type, doc: &'static str) -> Self {
        Self {
            name,
            ty,
            required: true,
            doc,
        }
    }

    pub const fn optional(name: &'static str, ty: Type, doc: &'static str) -> Self {
        Self {
            name,
            ty,
            required: false,
            doc,
        }
    }
}

fn number(min: f32, max: f32) -> Value {
    json!({ "type": "number", "minimum": round(min), "maximum": round(max) })
}

/// An `f32` as the short decimal it was written as.
pub fn round(v: f32) -> f64 {
    (f64::from(v) * 1e5).round() / 1e5
}

fn schema(ty: Type) -> Value {
    let list =
        |items: Value, min: usize| json!({ "type": "array", "items": items, "minItems": min });
    let fixed = |items: Value, n: usize| json!({ "type": "array", "items": items, "minItems": n, "maxItems": n });
    let id = json!({ "type": "integer", "minimum": 0 });
    match ty {
        Type::Bool => json!({ "type": "boolean" }),
        Type::Int(min, max) => json!({ "type": "integer", "minimum": min, "maximum": max }),
        Type::Num(min, max) => number(min, max),
        Type::Text => json!({ "type": "string" }),
        Type::Choice(options) => json!({ "type": "string", "enum": options }),
        Type::Id => id,
        Type::Ids => list(id, 1),
        Type::Pair(min, max) => fixed(number(min, max), 2),
        Type::Triple(min, max) => fixed(number(min, max), 3),
        Type::Points(min) => list(fixed(number(-WORLD, WORLD), 2), min),
        Type::Extensions => fixed(number(0.0, 100.0), 4),
        Type::Choices(options) => list(json!({ "type": "string", "enum": options }), 1),
        Type::Fields(params) => object_schema(params),
        Type::Settings => json!({
            "type": "object",
            "additionalProperties": { "type": ["number", "boolean", "string"] },
        }),
        Type::Edge => fixed(id.clone(), 2),
        Type::Edges => list(fixed(id.clone(), 2), 1),
        Type::Steps => list(
            json!({
                "type": "object",
                "properties": {
                    "command": { "type": "string" },
                    "args": { "type": "object" },
                    "as": { "type": "string" },
                },
                "required": ["command"],
                "additionalProperties": false,
            }),
            1,
        ),
    }
}

pub fn object_schema(params: &[Param]) -> Value {
    let mut properties = Map::new();
    for p in params {
        let mut s = schema(p.ty);
        if !p.doc.is_empty() {
            s["description"] = p.doc.into();
        }
        properties.insert(p.name.to_owned(), s);
    }
    let required: Vec<&str> = params
        .iter()
        .filter(|p| p.required)
        .map(|p| p.name)
        .collect();
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

fn wrong(name: &str, message: String, ty: Type) -> Error {
    Error::new("invalid_type", message)
        .param(name)
        .allowed(schema(ty))
}

fn in_range(name: &str, v: f64, min: f64, max: f64) -> Result<(), Error> {
    if v.is_finite() && v >= min && v <= max {
        return Ok(());
    }
    Err(Error::new(
        "out_of_range",
        format!("{name} = {v} is outside {min} to {max}"),
    )
    .param(name)
    .allowed(json!({ "min": min, "max": max })))
}

fn check_value(name: &str, ty: Type, value: &Value) -> Result<(), Error> {
    let expected = |what: &str| wrong(name, format!("{name} must be {what}"), ty);
    let num = |v: &Value, min: f32, max: f32| {
        let v = v.as_f64().ok_or_else(|| expected("a number"))?;
        // Compare as the narrower type the scene stores.
        in_range(name, round(v as f32), round(min), round(max))
    };
    let id = |v: &Value| v.as_u64().ok_or_else(|| expected("a whole number id"));
    let fixed = |v: &Value, n: usize, min: f32, max: f32| {
        let items = v
            .as_array()
            .filter(|a| a.len() == n)
            .ok_or_else(|| expected(&format!("an array of {n} numbers")))?;
        items.iter().try_for_each(|v| num(v, min, max))
    };
    match ty {
        Type::Bool => value
            .as_bool()
            .map(drop)
            .ok_or_else(|| expected("true or false")),
        Type::Int(min, max) => {
            let v = value.as_i64().ok_or_else(|| expected("a whole number"))?;
            in_range(name, v as f64, min as f64, max as f64)
        }
        Type::Num(min, max) => num(value, min, max),
        Type::Text => value.as_str().map(drop).ok_or_else(|| expected("a string")),
        Type::Choice(options) => {
            let text = value.as_str().ok_or_else(|| expected("a string"))?;
            if options.contains(&text) {
                return Ok(());
            }
            Err(Error::new(
                "out_of_range",
                format!(
                    "{name} is not {text:?}; choose one of {}",
                    options.join(", ")
                ),
            )
            .param(name)
            .allowed(json!(options)))
        }
        Type::Id => id(value).map(drop),
        Type::Ids => value
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or_else(|| expected("a non-empty array of ids"))?
            .iter()
            .try_for_each(|v| id(v).map(drop)),
        Type::Pair(min, max) => fixed(value, 2, min, max),
        Type::Triple(min, max) => fixed(value, 3, min, max),
        Type::Extensions => fixed(value, 4, 0.0, 100.0),
        Type::Choices(options) => value
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or_else(|| expected("a non-empty array of names"))?
            .iter()
            .try_for_each(|v| check_value(name, Type::Choice(options), v)),
        Type::Fields(params) => {
            let map = value.as_object().ok_or_else(|| expected("an object"))?;
            check(params, Value::Object(map.clone()))
                .map(drop)
                .map_err(|mut error| {
                    error.param = Some(match &error.param {
                        Some(inner) => format!("{name}.{inner}"),
                        None => name.to_owned(),
                    });
                    error.message = format!("{name}: {}", error.message);
                    error
                })
        }
        Type::Settings => value
            .as_object()
            .map(drop)
            .ok_or_else(|| expected("an object of settings")),
        Type::Edge => value
            .as_array()
            .filter(|a| a.len() == 2)
            .ok_or_else(|| expected("two vertex numbers"))?
            .iter()
            .try_for_each(|v| id(v).map(drop)),
        Type::Edges => value
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or_else(|| expected("an array of edges, two vertex numbers each"))?
            .iter()
            .try_for_each(|v| check_value(name, Type::Edge, v)),
        Type::Points(min) => {
            let points = value
                .as_array()
                .filter(|a| a.len() >= min)
                .ok_or_else(|| expected(&format!("an array of at least {min} [x, z] points")))?;
            points.iter().try_for_each(|p| fixed(p, 2, -WORLD, WORLD))
        }
        Type::Steps => value
            .as_array()
            .filter(|a| !a.is_empty())
            .map(drop)
            .ok_or_else(|| expected("a non-empty array of steps")),
    }
}

/// The arguments of one call, checked against its parameters.
pub struct Args(Map<String, Value>);

pub fn check(params: &[Param], args: Value) -> Result<Args, Error> {
    let map = match args {
        Value::Object(map) => map,
        Value::Null => Map::new(),
        _ => return Err(Error::new("invalid_type", "Arguments must be an object")),
    };
    if let Some(name) = map.keys().find(|k| !params.iter().any(|p| p.name == *k)) {
        let known: Vec<&str> = params.iter().map(|p| p.name).collect();
        return Err(
            Error::new("unknown_param", format!("There is no parameter {name}"))
                .param(name.clone())
                .allowed(json!(known)),
        );
    }
    for p in params {
        match map.get(p.name) {
            Some(value) => check_value(p.name, p.ty, value)?,
            None if p.required => {
                return Err(
                    Error::new("missing_param", format!("{} is required", p.name))
                        .param(p.name)
                        .allowed(schema(p.ty)),
                );
            }
            None => {}
        }
    }
    Ok(Args(map))
}

impl Args {
    pub fn has(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    pub fn bool(&self, name: &str) -> Option<bool> {
        self.0.get(name)?.as_bool()
    }

    /// `name`, false when absent.
    pub fn flag(&self, name: &str) -> bool {
        self.bool(name).unwrap_or(false)
    }

    pub fn int(&self, name: &str) -> Option<i64> {
        self.0.get(name)?.as_i64()
    }

    pub fn num(&self, name: &str) -> Option<f32> {
        self.0.get(name)?.as_f64().map(|v| v as f32)
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        self.0.get(name)?.as_str()
    }

    pub fn id(&self, name: &str) -> Option<u64> {
        self.0.get(name)?.as_u64()
    }

    /// The nested parameters of a [`Type::Fields`] object.
    pub fn sub(&self, name: &str) -> Option<Args> {
        self.0.get(name)?.as_object().cloned().map(Args)
    }

    pub fn object(&self, name: &str) -> Option<&Map<String, Value>> {
        self.0.get(name)?.as_object()
    }

    pub fn edge(&self, name: &str) -> Option<(u32, u32)> {
        let a = self.0.get(name)?.as_array()?;
        let f = |i: usize| u32::try_from(a.get(i)?.as_u64()?).ok();
        Some((f(0)?, f(1)?))
    }

    pub fn edges(&self, name: &str) -> Vec<(u32, u32)> {
        let end = |v: Option<&Value>| u32::try_from(v?.as_u64()?).ok();
        self.array(name)
            .iter()
            .filter_map(|e| Some((end(e.get(0))?, end(e.get(1))?)))
            .collect()
    }

    pub fn texts(&self, name: &str) -> Vec<&str> {
        self.array(name).iter().filter_map(Value::as_str).collect()
    }

    pub fn ids(&self, name: &str) -> Vec<u64> {
        self.array(name).iter().filter_map(Value::as_u64).collect()
    }

    pub fn array(&self, name: &str) -> &[Value] {
        self.0
            .get(name)
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice)
    }

    pub fn pair(&self, name: &str) -> Option<Vec2> {
        self.0.get(name).map(pair)
    }

    pub fn triple(&self, name: &str) -> Option<Vec3> {
        let a = self.0.get(name)?.as_array()?;
        let f = |i: usize| a.get(i).and_then(Value::as_f64).unwrap_or(0.0) as f32;
        Some(Vec3::new(f(0), f(1), f(2)))
    }

    pub fn points(&self, name: &str) -> Option<Vec<Vec2>> {
        self.0
            .get(name)?
            .as_array()
            .map(|a| a.iter().map(pair).collect())
    }
}

fn pair(value: &Value) -> Vec2 {
    let f = |i: usize| value.get(i).and_then(Value::as_f64).unwrap_or(0.0) as f32;
    Vec2::new(f(0), f(1))
}
