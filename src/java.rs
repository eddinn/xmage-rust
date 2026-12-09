//! The Java serialization subset used by the XMage lobby protocol.
use std::io::Read;
use std::rc::Rc;

use anyhow::{Context, Result, bail, ensure};

pub const STREAM_HEADER: [u8; 4] = [0xac, 0xed, 0, 5];
const BASE_HANDLE: u32 = 0x7e0000;
const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_ITEMS: usize = 32_768;
// One message may hold every card name XMage knows, as a "choose a card name" choice does
// (some 32,000 names and growing), each its own handle and collection element. The byte limit
// above still bounds the memory a message can take.
const MAX_HANDLES: usize = 1 << 20;
const MAX_ELEMENTS: usize = 1 << 20;
const MAX_DEPTH: usize = 48;
/// The most bytes of field names copied into the objects read between two stream resets: each
/// object keeps its class's field names, so a server's 64 KiB name in a class used by 30,000
/// small objects would otherwise take 2 GiB from a 4 MiB message.
const MAX_NAME_BYTES: usize = 128 * 1024 * 1024;

#[derive(Debug)]
pub enum Value {
    Null,
    Integer(i64),
    Text(String),
    Object {
        class: Rc<Class>,
        fields: Vec<(String, Object)>,
        custom: Vec<Object>,
    },
    Array(Vec<Object>),
    Bytes(Vec<u8>),
    Enum(String),
    Block(Vec<u8>),
    Opaque,
}

pub type Object = Rc<Value>;

impl Value {
    pub fn field(&self, name: &str) -> Result<&Value> {
        Ok(self.object_field(name)?.as_ref())
    }

    pub fn object_field(&self, name: &str) -> Result<&Object> {
        let Self::Object { fields, .. } = self else {
            bail!("{} has no field {name}", self.class_name());
        };
        fields
            .iter()
            .rev()
            .find(|(field, _)| field == name)
            .map(|(_, value)| value)
            .with_context(|| format!("{} has no field {name}", self.class_name()))
    }

    pub fn class_name(&self) -> &str {
        match self {
            Self::Object { class, .. } => &class.name,
            Self::Null => "null",
            _ => "non-object value",
        }
    }

    pub fn text(&self) -> Result<&str> {
        match self {
            Self::Text(text) | Self::Enum(text) => Ok(text),
            _ => bail!("expected a Java string or enum"),
        }
    }

    pub fn integer(&self) -> Result<i64> {
        match self {
            Self::Integer(integer) => Ok(*integer),
            _ => bail!("expected a Java integer field"),
        }
    }

    pub fn items(&self) -> Result<&[Object]> {
        match self {
            Self::Array(items) => Ok(items),
            _ => bail!("expected a Java object array"),
        }
    }

    pub fn list_items(&self) -> Result<impl Iterator<Item = &Value>> {
        let Self::Object { class, custom, .. } = self else {
            bail!("expected a Java ArrayList, got {}", self.class_name());
        };
        // XMage also sends ArrayList subclasses without their own serializer, such as SubTypes.
        let mut base = Some(class.as_ref());
        let list = loop {
            let Some(descriptor) = base else {
                bail!(
                    "expected a Java ArrayList or LinkedList, got {}",
                    class.name
                );
            };
            if matches!(
                descriptor.name.as_str(),
                "java.util.ArrayList" | "java.util.LinkedList"
            ) {
                break descriptor.name.as_str();
            }
            base = descriptor.parent.as_deref();
        };
        // ArrayList.writeObject puts its element count in block data before the elements.
        let items = custom
            .iter()
            .map(Rc::as_ref)
            .filter(|value| !matches!(value, Self::Block(_)));
        if list == "java.util.ArrayList" {
            let size = usize::try_from(self.field("size")?.integer()?)?;
            ensure!(
                items.clone().count() == size,
                "Java ArrayList size does not match its elements"
            );
        }
        Ok(items)
    }

    pub fn map_entries(&self) -> Result<impl Iterator<Item = (&Value, &Value)>> {
        let Self::Object { class, custom, .. } = self else {
            bail!("expected a Java map, got {}", self.class_name());
        };
        let mut base = Some(class.as_ref());
        while let Some(descriptor) = base {
            // Both write their size, then keys and values in turn; TreeMap keeps its
            // comparator in a field.
            if matches!(
                descriptor.name.as_str(),
                "java.util.HashMap" | "java.util.TreeMap"
            ) {
                let mut cells = custom
                    .iter()
                    .map(Rc::as_ref)
                    .filter(|value| !matches!(value, Self::Block(_)));
                ensure!(
                    cells.clone().count() % 2 == 0,
                    "Java map has an unpaired entry"
                );
                return Ok(std::iter::from_fn(move || {
                    Some((cells.next()?, cells.next()?))
                }));
            }
            base = descriptor.parent.as_deref();
        }
        bail!("unsupported Java map {}", self.class_name());
    }

    pub fn map_value(&self, key: &str) -> Result<&Value> {
        self.map_entries()?
            .find(|(name, _)| name.text().ok() == Some(key))
            .map(|(_, value)| value)
            .with_context(|| format!("Java map has no key {key}"))
    }

    /// Reads a `java.util.Date`, whose `writeObject` stores epoch milliseconds as block data.
    pub fn date_millis(&self) -> Result<i64> {
        let Self::Object { class, custom, .. } = self else {
            bail!("expected a Java date, got {}", self.class_name());
        };
        ensure!(
            class.name == "java.util.Date",
            "expected a Java date, got {}",
            class.name
        );
        let bytes: Vec<u8> = custom
            .iter()
            .filter_map(|value| match value.as_ref() {
                Self::Block(bytes) => Some(bytes.as_slice()),
                _ => None,
            })
            .flatten()
            .copied()
            .collect();
        let millis: [u8; 8] = bytes
            .as_slice()
            .try_into()
            .context("Java date block data is not one long value")?;
        Ok(i64::from_be_bytes(millis))
    }

    pub fn set_items(&self) -> Result<impl Iterator<Item = &Value>> {
        let Self::Object { class, custom, .. } = self else {
            bail!("expected a Java set");
        };
        // TreeSet.writeObject puts its comparator before the size and the elements, as for the
        // sorted card names of a "choose a card name" choice.
        let skip = match class.name.as_str() {
            "java.util.HashSet" | "java.util.LinkedHashSet" | "java.util.Collections$EmptySet" => 0,
            "java.util.TreeSet" => 1,
            other => bail!("unsupported Java set {other}"),
        };
        Ok(custom
            .iter()
            .map(Rc::as_ref)
            .filter(|value| !matches!(value, Self::Block(_)))
            .skip(skip))
    }
}

impl Value {
    /// The value as Gson writes it, as the stock client's JSON game logs do: objects with the
    /// fields `keep` takes, a class's own before a parent's of the same name, nulls left out
    /// (the keys come out in name order: Java's stream doesn't keep the order Gson writes); lists, sets and
    /// arrays as arrays; maps as objects keyed by their keys' text; UUIDs and enums as text;
    /// boxed numbers and booleans as themselves. `None` for what Gson would leave out.
    pub fn to_gson(&self, keep: &dyn Fn(&str) -> bool) -> Option<serde_json::Value> {
        self.gson(keep, 0)
    }

    fn gson(&self, keep: &dyn Fn(&str) -> bool, depth: usize) -> Option<serde_json::Value> {
        use serde_json::Value as Json;
        if depth > MAX_DEPTH {
            return None;
        }
        let inner = |value: &Value| value.gson(keep, depth + 1);
        match self {
            Self::Null | Self::Opaque | Self::Block(_) => None,
            Self::Integer(number) => Some(Json::from(*number)),
            Self::Text(text) | Self::Enum(text) => Some(Json::from(text.as_str())),
            Self::Bytes(bytes) => Some(Json::from(
                bytes.iter().map(|byte| *byte as i8).collect::<Vec<_>>(),
            )),
            Self::Array(items) => Some(Json::Array(
                items
                    .iter()
                    .map(|item| inner(item).unwrap_or(Json::Null))
                    .collect(),
            )),
            Self::Object { class, fields, .. } => {
                let name = class.name.as_str();
                let unboxed = |field: &str| self.field(field).ok();
                match name {
                    "java.util.UUID" => {
                        return crate::wire::read_uuid(self)
                            .ok()
                            .map(|id| Json::from(id.to_string()));
                    }
                    "java.lang.Boolean" => {
                        return unboxed("value")?
                            .integer()
                            .ok()
                            .map(|value| Json::from(value != 0));
                    }
                    "java.lang.Integer" | "java.lang.Long" | "java.lang.Short"
                    | "java.lang.Byte" => return unboxed("value")?.integer().ok().map(Json::from),
                    "java.lang.Float" => {
                        let bits = unboxed("value")?.integer().ok()? as u32;
                        return serde_json::Number::from_f64(f64::from(f32::from_bits(bits)))
                            .map(Json::Number);
                    }
                    "java.lang.Double" => {
                        let bits = unboxed("value")?.integer().ok()? as u64;
                        return serde_json::Number::from_f64(f64::from_bits(bits))
                            .map(Json::Number);
                    }
                    "java.util.Date" => return self.date_millis().ok().map(Json::from),
                    "java.util.EnumSet$SerializationProxy" => {
                        return unboxed("elements").and_then(inner);
                    }
                    _ => {}
                }
                if let Ok(items) = self.list_items() {
                    return Some(Json::Array(
                        items
                            .map(|item| inner(item).unwrap_or(Json::Null))
                            .collect(),
                    ));
                }
                if let Ok(items) = self.set_items() {
                    return Some(Json::Array(
                        items
                            .map(|item| inner(item).unwrap_or(Json::Null))
                            .collect(),
                    ));
                }
                if let Ok(entries) = self.map_entries() {
                    let mut map = serde_json::Map::new();
                    for (key, value) in entries {
                        let key = match inner(key) {
                            Some(Json::String(text)) => text,
                            Some(other) => other.to_string(),
                            None => "null".to_owned(),
                        };
                        if let Some(value) = inner(value) {
                            map.insert(key, value);
                        }
                    }
                    return Some(Json::Object(map));
                }
                // The JDK's wrappers hold their collection in a field.
                if name.starts_with("java.util.Collections$") {
                    for field in ["c", "list", "m", "s"] {
                        if let Ok(wrapped) = self.field(field) {
                            return inner(wrapped);
                        }
                    }
                    return Some(Json::Array(Vec::new()));
                }
                // The field types, in the order Java wrote the fields: a parent's first.
                let mut chain = Vec::new();
                let mut base = Some(class.as_ref());
                while let Some(descriptor) = base {
                    chain.push(descriptor);
                    base = descriptor.parent.as_deref();
                }
                // Each field's type and its class's place in the chain, 0 for the class itself;
                // fields without a descriptor, as in tests, count as the class's own objects.
                let kinds = chain
                    .iter()
                    .enumerate()
                    .rev()
                    .flat_map(|(level, descriptor)| {
                        descriptor
                            .fields
                            .iter()
                            .map(move |(kind, _)| (*kind, level))
                    })
                    .chain(std::iter::repeat((b'L', 0)));
                let mut by_class: Vec<Vec<(&str, Json)>> = vec![Vec::new(); chain.len()];
                for ((field, value), (kind, level)) in fields.iter().zip(kinds) {
                    if !keep(field) {
                        continue;
                    }
                    let json = match (kind, value.as_ref()) {
                        (b'Z', Self::Integer(number)) => Some(Json::from(*number != 0)),
                        (b'F', Self::Integer(bits)) => {
                            serde_json::Number::from_f64(f64::from(f32::from_bits(*bits as u32)))
                                .map(Json::Number)
                        }
                        (b'D', Self::Integer(bits)) => {
                            serde_json::Number::from_f64(f64::from_bits(*bits as u64))
                                .map(Json::Number)
                        }
                        (b'C', Self::Integer(unit)) => char::from_u32(*unit as u32)
                            .map(|character| Json::from(character.to_string())),
                        (_, value) => inner(value),
                    };
                    if let Some(json) = json {
                        by_class[level].push((field.as_str(), json));
                    }
                }
                // A class's own field before a parent's of the same name.
                let mut object = serde_json::Map::new();
                for (field, json) in by_class.into_iter().flatten() {
                    object.entry(field.to_owned()).or_insert(json);
                }
                Some(Json::Object(object))
            }
        }
    }
}

#[cfg(test)]
impl Value {
    /// An object of `class`, under `parent` when given, with fields and custom data, for tests
    /// that decode XMage objects without a serialized stream.
    pub fn test_object(
        class: &str,
        parent: Option<&str>,
        fields: Vec<(&str, Value)>,
        custom: Vec<Value>,
    ) -> Value {
        let descriptor = |name: &str, parent| {
            Rc::new(Class {
                name: name.to_owned(),
                flags: 0,
                fields: Vec::new(),
                parent,
            })
        };
        let parent = parent.map(|name| descriptor(name, None));
        Value::Object {
            class: descriptor(class, parent),
            fields: fields
                .into_iter()
                .map(|(name, value)| (name.to_owned(), Rc::new(value)))
                .collect(),
            custom: custom.into_iter().map(Rc::new).collect(),
        }
    }
}

#[derive(Debug)]
pub struct Class {
    name: String,
    flags: u8,
    fields: Vec<(u8, String)>,
    parent: Option<Rc<Class>>,
}

enum Handle {
    Pending,
    Value(Object),
    Class(Rc<Class>),
}

pub struct Reader<R> {
    input: R,
    handles: Vec<Handle>,
    block: usize,
    remaining: usize,
    /// Field-name bytes copied into objects since the last reset (see [`MAX_NAME_BYTES`]).
    names: usize,
}

impl<R: Read> Reader<R> {
    /// The source the reader reads from.
    pub fn get_ref(&self) -> &R {
        &self.input
    }

    pub fn new(input: R) -> Result<Self> {
        let mut reader = Self {
            input,
            handles: Vec::new(),
            block: 0,
            remaining: MAX_BYTES,
            names: 0,
        };
        ensure!(
            reader.fixed::<4>()? == STREAM_HEADER,
            "invalid Java stream header"
        );
        Ok(reader)
    }

    pub fn read_transport_byte(&mut self) -> Result<u8> {
        self.remaining = MAX_BYTES;
        while self.block == 0 {
            match self.u8()? {
                0x77 => self.block = usize::from(self.u8()?),
                0x7a => self.block = self.length(MAX_BYTES)?,
                0x79 => self.reset(),
                token => bail!("expected remoting block data, got Java token {token:#04x}"),
            }
        }
        self.block -= 1;
        self.u8()
    }

    pub fn read_object(&mut self) -> Result<Object> {
        ensure!(
            self.block == 0,
            "unexpected bytes remaining in remoting block"
        );
        self.remaining = MAX_BYTES;
        let mut token = self.u8()?;
        while token == 0x79 {
            self.reset();
            token = self.u8()?;
        }
        self.value(token, 0)
    }

    fn value(&mut self, token: u8, depth: usize) -> Result<Object> {
        ensure!(depth <= MAX_DEPTH, "Java object nesting limit exceeded");
        let value = match token {
            0x70 => Value::Null,
            0x71 => {
                let index = self.reference()?;
                return match &self.handles[index] {
                    Handle::Value(value) => Ok(value.clone()),
                    Handle::Pending => Ok(Rc::new(Value::Opaque)), // A cyclic reference.
                    Handle::Class(_) => bail!("class descriptor used as an object reference"),
                };
            }
            0x73 => {
                let class = self.class(depth + 1)?.context("missing object class")?;
                let index = self.reserve_handle()?;
                let mut fields = Vec::new();
                let mut custom = Vec::new();
                self.read_fields(&class, &mut fields, &mut custom, depth + 1)?;
                return Ok(self.save(
                    index,
                    Value::Object {
                        class,
                        fields,
                        custom,
                    },
                ));
            }
            0x74 | 0x7c => {
                let index = self.reserve_handle()?;
                let len = if token == 0x74 {
                    usize::from(self.u16()?)
                } else {
                    let len = self.u64()?;
                    ensure!(len <= MAX_BYTES as u64, "oversize Java string");
                    len as usize
                };
                let text = decode_utf(&self.bytes(len)?)?;
                return Ok(self.save(index, Value::Text(text)));
            }
            0x75 => {
                let class = self.class(depth + 1)?.context("missing array class")?;
                let index = self.reserve_handle()?;
                let item = class
                    .name
                    .as_bytes()
                    .get(1)
                    .copied()
                    .context("invalid array class")?;
                let array = match item {
                    b'B' => {
                        let length = self.length(MAX_BYTES)?;
                        Value::Bytes(self.bytes(length)?)
                    }
                    b'L' | b'[' => {
                        let length = self.length(MAX_ITEMS)?;
                        let mut items = Vec::with_capacity(length);
                        for _ in 0..length {
                            let token = self.u8()?;
                            items.push(self.value(token, depth + 1)?);
                        }
                        Value::Array(items)
                    }
                    b'Z' | b'C' | b'S' | b'I' | b'J' | b'F' | b'D' => {
                        let length = self.length(MAX_ITEMS)?;
                        let width = match item {
                            b'Z' => 1,
                            b'C' | b'S' => 2,
                            b'I' | b'F' => 4,
                            _ => 8,
                        };
                        self.bytes(length * width)?;
                        Value::Opaque
                    }
                    _ => bail!("unsupported Java array class {}", class.name),
                };
                return Ok(self.save(index, array));
            }
            0x76 => {
                self.class(depth + 1)?
                    .context("missing class value descriptor")?;
                let index = self.reserve_handle()?;
                return Ok(self.save(index, Value::Opaque));
            }
            0x77 | 0x7a => {
                let length = if token == 0x77 {
                    usize::from(self.u8()?)
                } else {
                    self.length(MAX_BYTES)?
                };
                Value::Block(self.bytes(length)?)
            }
            0x7e => {
                self.class(depth + 1)?.context("missing enum class")?;
                let index = self.reserve_handle()?;
                let token = self.u8()?;
                let name = self.value(token, depth + 1)?.text()?.to_owned();
                return Ok(self.save(index, Value::Enum(name)));
            }
            _ => bail!("unsupported Java serialization token {token:#04x}"),
        };
        Ok(Rc::new(value))
    }

    fn class(&mut self, depth: usize) -> Result<Option<Rc<Class>>> {
        ensure!(depth <= MAX_DEPTH, "Java class nesting limit exceeded");
        let token = self.u8()?;
        match token {
            0x70 => Ok(None),
            0x71 => {
                let index = self.reference()?;
                match &self.handles[index] {
                    Handle::Class(class) => Ok(Some(class.clone())),
                    _ => bail!("invalid Java class reference"),
                }
            }
            0x72 => {
                let name = self.utf()?;
                let _serial_uid = self.u64()?;
                let index = self.reserve_handle()?;
                let flags = self.u8()?;
                let length = usize::from(self.u16()?);
                ensure!(length <= 512, "too many fields in Java class {name}");
                let mut fields = Vec::with_capacity(length);
                for _ in 0..length {
                    let kind = self.u8()?;
                    let name = self.utf()?;
                    if matches!(kind, b'L' | b'[') {
                        let token = self.u8()?;
                        self.value(token, depth + 1)?.text()?;
                    }
                    fields.push((kind, name));
                }
                self.annotations(depth + 1)?;
                let parent = self.class(depth + 1)?;
                let class = Rc::new(Class {
                    name,
                    flags,
                    fields,
                    parent,
                });
                self.handles[index] = Handle::Class(class.clone());
                Ok(Some(class))
            }
            _ => bail!("unsupported Java class descriptor token {token:#04x}"),
        }
    }

    fn read_fields(
        &mut self,
        class: &Class,
        fields: &mut Vec<(String, Object)>,
        custom: &mut Vec<Object>,
        depth: usize,
    ) -> Result<()> {
        ensure!(depth <= MAX_DEPTH, "Java class data nesting limit exceeded");
        if let Some(parent) = &class.parent {
            self.read_fields(parent, fields, custom, depth + 1)?;
        }
        ensure!(
            class.flags & 0x04 == 0,
            "unsupported Externalizable class {}",
            class.name
        );
        for (kind, name) in &class.fields {
            let value = match kind {
                b'[' | b'L' => {
                    let token = self.u8()?;
                    self.value(token, depth + 1)?
                }
                b'B' | b'Z' => Rc::new(Value::Integer(i64::from(self.u8()?))),
                b'C' | b'S' => Rc::new(Value::Integer(i64::from(self.u16()?))),
                b'I' | b'F' => {
                    Rc::new(Value::Integer(i64::from(i32::from_be_bytes(self.fixed()?))))
                }
                b'J' | b'D' => Rc::new(Value::Integer(i64::from_be_bytes(self.fixed()?))),
                _ => bail!("invalid Java field type in {}", class.name),
            };
            self.names += name.len();
            ensure!(
                self.names <= MAX_NAME_BYTES,
                "Java field names exceed {MAX_NAME_BYTES} bytes"
            );
            fields.push((name.clone(), value));
        }
        if class.flags & 1 != 0 {
            custom.extend(self.annotations(depth + 1)?);
        }
        Ok(())
    }

    fn annotations(&mut self, depth: usize) -> Result<Vec<Object>> {
        let mut values = Vec::new();
        loop {
            let token = self.u8()?;
            if token == 0x78 {
                return Ok(values);
            }
            ensure!(
                values.len() < MAX_ELEMENTS,
                "too many Java annotation elements"
            );
            values.push(self.value(token, depth + 1)?);
        }
    }

    /// A stream reset: the objects read so far are no longer referred to.
    fn reset(&mut self) {
        self.handles.clear();
        self.names = 0;
    }

    fn reserve_handle(&mut self) -> Result<usize> {
        let index = self.handles.len();
        ensure!(index < MAX_HANDLES, "too many Java serialization handles");
        self.handles.push(Handle::Pending);
        Ok(index)
    }

    fn save(&mut self, index: usize, value: Value) -> Object {
        let value = Rc::new(value);
        self.handles[index] = Handle::Value(value.clone());
        value
    }

    fn reference(&mut self) -> Result<usize> {
        let index = u32::from_be_bytes(self.fixed()?)
            .checked_sub(BASE_HANDLE)
            .context("invalid Java serialization handle")? as usize;
        ensure!(
            index < self.handles.len(),
            "unknown Java serialization handle"
        );
        Ok(index)
    }

    fn length(&mut self, bound: usize) -> Result<usize> {
        let length = u32::from_be_bytes(self.fixed()?) as usize;
        ensure!(length <= bound, "Java serialization length exceeds limit");
        Ok(length)
    }

    fn read(&mut self, buffer: &mut [u8]) -> Result<()> {
        self.remaining = self
            .remaining
            .checked_sub(buffer.len())
            .context("Java serialization byte limit exceeded")?;
        self.input.read_exact(buffer)?;
        Ok(())
    }

    fn bytes(&mut self, length: usize) -> Result<Vec<u8>> {
        ensure!(
            length <= self.remaining,
            "Java serialization byte limit exceeded"
        );
        let mut buffer = vec![0; length];
        self.read(&mut buffer)?;
        Ok(buffer)
    }

    fn fixed<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut buffer = [0; N];
        self.read(&mut buffer)?;
        Ok(buffer)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.fixed::<1>()?[0])
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.fixed()?))
    }
    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_be_bytes(self.fixed()?))
    }
    fn utf(&mut self) -> Result<String> {
        let length = usize::from(self.u16()?);
        decode_utf(&self.bytes(length)?)
    }
}

pub fn decode_utf(bytes: &[u8]) -> Result<String> {
    let mut units = Vec::with_capacity(bytes.len());
    let mut remaining = bytes;
    while let Some((&first, tail)) = remaining.split_first() {
        remaining = tail;
        let unit = match first {
            0x01..=0x7f => u16::from(first),
            0xc0..=0xdf => {
                let second = continuation(&mut remaining)?;
                let unit = (u16::from(first & 0x1f) << 6) | second;
                ensure!(unit == 0 || unit >= 0x80, "invalid modified UTF-8");
                unit
            }
            0xe0..=0xef => {
                let second = continuation(&mut remaining)?;
                let third = continuation(&mut remaining)?;
                let unit = (u16::from(first & 0x0f) << 12) | (second << 6) | third;
                ensure!(unit >= 0x800, "invalid modified UTF-8");
                unit
            }
            _ => bail!("invalid modified UTF-8"),
        };
        units.push(unit);
    }
    // Java strings can contain lone surrogate code units.
    Ok(String::from_utf16_lossy(&units))
}

fn continuation(bytes: &mut &[u8]) -> Result<u16> {
    let (&byte, rest) = bytes.split_first().context("truncated modified UTF-8")?;
    ensure!(byte & 0xc0 == 0x80, "invalid modified UTF-8 continuation");
    *bytes = rest;
    Ok(u16::from(byte & 0x3f))
}

pub fn write_utf(output: &mut Vec<u8>, value: &str) -> Result<()> {
    let start = output.len();
    output.extend([0, 0]);
    encode_modified_utf(output, value);
    let length =
        u16::try_from(output.len() - start - 2).context("modified UTF-8 exceeds 65535 bytes")?;
    output[start..start + 2].copy_from_slice(&length.to_be_bytes());
    Ok(())
}

pub fn write_string(output: &mut Vec<u8>, value: &str) {
    let start = output.len();
    output.extend([0x74, 0, 0]);
    encode_modified_utf(output, value);
    let length = output.len() - start - 3;
    if let Ok(short) = u16::try_from(length) {
        output[start + 1..start + 3].copy_from_slice(&short.to_be_bytes());
    } else {
        output[start] = 0x7c;
        output.splice(start + 1..start + 3, (length as u64).to_be_bytes());
    }
}

fn encode_modified_utf(output: &mut Vec<u8>, value: &str) {
    for unit in value.encode_utf16() {
        match unit {
            1..=0x7f => output.push(unit as u8),
            0..=0x7ff => output.extend([0xc0 | (unit >> 6) as u8, 0x80 | (unit & 63) as u8]),
            _ => output.extend([
                0xe0 | (unit >> 12) as u8,
                0x80 | ((unit >> 6) & 63) as u8,
                0x80 | (unit & 63) as u8,
            ]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_strings_switch_to_long_length_at_the_modified_utf_boundary() -> Result<()> {
        let short = "\0".repeat(32767) + "a";
        let long = short.clone() + "🦀";
        let mut encoded = Vec::new();
        write_string(&mut encoded, &short);
        assert_eq!(&encoded[..3], &[0x74, 0xff, 0xff]);
        assert_eq!(decode_utf(&encoded[3..])?, short);
        encoded.clear();
        write_string(&mut encoded, &long);
        assert_eq!(encoded[0], 0x7c);
        assert_eq!(u64::from_be_bytes(encoded[1..9].try_into()?), 65541);
        assert_eq!(decode_utf(&encoded[9..])?, long);
        Ok(())
    }

    #[test]
    fn modified_utf_round_trips_null_and_supplementary_characters() {
        let mut encoded = Vec::new();
        let text = "lobby\0 — 🦀";
        write_utf(&mut encoded, text).unwrap();
        assert_eq!(decode_utf(&encoded[2..]).unwrap(), text);
        assert!(encoded[2..].windows(2).any(|bytes| bytes == [0xc0, 0x80]));
    }

    #[test]
    fn sorted_sets_and_maps_read_like_hashed_ones() {
        let text = |text: &str| Value::Text(text.into());
        let set = Value::test_object(
            "java.util.TreeSet",
            None,
            vec![],
            vec![
                Value::Null,
                Value::Block(vec![0, 0, 0, 2]),
                text("Abyss"),
                text("Bog"),
            ],
        );
        let items: Vec<_> = set
            .set_items()
            .unwrap()
            .map(|item| item.text().unwrap())
            .collect();
        assert_eq!(items, ["Abyss", "Bog"], "the comparator isn't an element");
        let map = Value::test_object(
            "java.util.TreeMap",
            None,
            vec![("comparator", Value::Null)],
            vec![Value::Block(vec![0, 0, 0, 1]), text("a"), text("Abyss")],
        );
        assert_eq!(map.map_value("a").unwrap().text().unwrap(), "Abyss");
    }

    #[test]
    fn long_field_names_shared_by_many_objects_are_refused() {
        // A class with one byte field under a 60,000-byte name, then objects of it.
        let name = vec![b'n'; 60_000];
        let mut wire = vec![0xac, 0xed, 0, 5, 0x73, 0x72, 0, 1, b'A'];
        wire.extend([0; 8]);
        wire.extend([0x02, 0, 1, b'B']);
        wire.extend((name.len() as u16).to_be_bytes());
        wire.extend(&name);
        wire.extend([0x78, 0x70, 7]);
        for _ in 0..MAX_NAME_BYTES / name.len() + 1 {
            wire.extend([0x73, 0x71, 0, 0x7e, 0, 0, 7]);
        }
        let mut reader = Reader::new(wire.as_slice()).unwrap();
        let first = reader.read_object().unwrap();
        assert!(first.field("n".repeat(60_000).as_str()).is_ok());
        let refused = (0..MAX_NAME_BYTES / name.len() + 1).find_map(|_| reader.read_object().err());
        assert!(
            refused.is_some_and(|error| error.to_string().contains("field names")),
            "refused before the names copied pass the limit"
        );
        // A reset starts the count again.
        let mut wire = vec![0xac, 0xed, 0, 5, 0x79, 0x74, 0, 1, b'a'];
        wire.extend([0x79, 0x74, 0, 1, b'b']);
        let mut reader = Reader::new(wire.as_slice()).unwrap();
        reader.names = MAX_NAME_BYTES;
        assert_eq!(reader.read_object().unwrap().text().unwrap(), "a");
        assert_eq!(reader.names, 0);
    }

    #[test]
    fn remoting_frames_reset_handles_and_read_reference_values() {
        let wire = [
            0xac, 0xed, 0, 5, 0x77, 1, 22, 0x79, 0x74, 0, 1, b'a', 0x77, 1, 22, 0x71, 0, 0x7e, 0,
            0, 0x77, 1, 22, 0x79, 0x74, 0, 1, b'b', 0x77, 1, 22, 0x71, 0, 0x7e, 0, 0,
        ];
        let mut reader = Reader::new(wire.as_slice()).unwrap();
        for expected in ["a", "a", "b", "b"] {
            assert_eq!(reader.read_transport_byte().unwrap(), 22);
            assert_eq!(reader.read_object().unwrap().text().unwrap(), expected);
        }
    }
}
