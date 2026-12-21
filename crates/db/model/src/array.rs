//! Rectangular PostgreSQL arrays with comma-delimited scalar elements.
use super::{BindValue, CastValue, CustomField, FieldCode};
use FieldCode::{InvalidValue, TooLong};

const MAX_BYTES: usize = 8192;
const MAX_DIMS: usize = 6;
type Bounds = (i32, i32);

/// One PostgreSQL array element. NULL is represented separately by Option.
/// String accepts arbitrary UTF-8 except NUL, including blanks and empty strings.
pub trait ArrayElement: Sized + PartialEq {
    fn valid_element() -> bool {
        true
    }
    fn element_bytes(&self) -> Result<Vec<u8>, FieldCode>;
    fn read_element(bytes: &[u8], stored: bool) -> Result<Self, FieldCode>;
}

impl ArrayElement for String {
    fn element_bytes(&self) -> Result<Vec<u8>, FieldCode> {
        if self.len() > MAX_BYTES {
            return Err(TooLong);
        }
        Ok(self.as_bytes().to_vec())
    }
    fn read_element(bytes: &[u8], _: bool) -> Result<Self, FieldCode> {
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| FieldCode::InvalidText)
    }
}

// Scalar values keep their own input and storage grammars. Nested arrays
// use dimensions on one PgArray instead of arrays of quoted array literals.
macro_rules! scalar_element {
    () => {
        fn element_bytes(&self) -> Result<Vec<u8>, FieldCode> {
            Ok(self.to_bind_bytes())
        }
        fn read_element(bytes: &[u8], stored: bool) -> Result<Self, FieldCode> {
            if stored {
                Self::decode_bytes(bytes)
            } else {
                Self::cast_bytes(bytes)
            }
        }
    };
}
impl<T: CustomField> ArrayElement for T {
    fn valid_element() -> bool {
        T::valid_declaration()
    }
    scalar_element!();
}
macro_rules! elements {
    ($($scalar:ty),+) => { $(impl ArrayElement for $scalar { scalar_element!(); })+ };
}
elements!(
    i64,
    bool,
    super::Id,
    super::Uuid,
    super::Decimal,
    super::Binary,
    super::Date,
    super::Time,
    super::LocalTimestamp,
    super::Timestamp,
    super::Text
);

/// A bounded PostgreSQL array in row-major order. Each dimension has inclusive
/// lower and upper indexes. An empty array has no dimensions.
#[derive(Clone)]
pub struct PgArray<T> {
    bounds: Vec<Bounds>,
    elements: Vec<Option<T>>,
    binding: Vec<u8>,
}

// Keep the cached wire representation and any sensitive elements out of diagnostics.
impl<T> std::fmt::Debug for PgArray<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PgArray")
            .field("bounds", &self.bounds)
            .finish_non_exhaustive()
    }
}

impl<T: PartialEq> PartialEq for PgArray<T> {
    fn eq(&self, other: &Self) -> bool {
        self.bounds == other.bounds && self.elements == other.elements
    }
}
impl<T: Eq> Eq for PgArray<T> {}

fn width((lo, hi): Bounds) -> Result<usize, FieldCode> {
    // PostgreSQL also needs to represent the exclusive upper bound.
    if hi < lo || hi == i32::MAX {
        return Err(InvalidValue);
    }
    usize::try_from(i64::from(hi) - i64::from(lo) + 1).map_err(|_| InvalidValue)
}

impl<T: ArrayElement> PgArray<T> {
    /// A one-based vector, with None for SQL NULL elements.
    pub fn new(elements: Vec<Option<T>>) -> Result<Self, FieldCode> {
        if elements.is_empty() {
            return Self::with_bounds(&[], elements);
        }
        let len = i32::try_from(elements.len()).map_err(|_| TooLong)?;
        Self::with_bounds(&[(1, len)], elements)
    }

    /// A vector of present values.
    pub fn from_values(values: Vec<T>) -> Result<Self, FieldCode> {
        if values.len() > MAX_BYTES / 2 {
            return Err(TooLong);
        }
        Self::new(values.into_iter().map(Some).collect())
    }

    /// Check shape and parameter size before the array reaches a query.
    pub fn with_bounds(bounds: &[Bounds], elements: Vec<Option<T>>) -> Result<Self, FieldCode> {
        if !T::valid_element()
            || bounds.len() > MAX_DIMS
            || bounds.is_empty() != elements.is_empty()
        {
            return Err(InvalidValue);
        }
        if elements.len() > MAX_BYTES / 2 {
            return Err(TooLong);
        }
        let mut count: usize = usize::from(!bounds.is_empty());
        for &range in bounds {
            count = count.checked_mul(width(range)?).ok_or(InvalidValue)?;
        }
        if count != elements.len() {
            return Err(InvalidValue);
        }
        let mut binding = Vec::new();
        if bounds.iter().any(|&(lo, _)| lo != 1) {
            for &(lo, hi) in bounds {
                binding.extend_from_slice(format!("[{lo}:{hi}]").as_bytes());
            }
            binding.push(b'=');
        }
        if bounds.is_empty() {
            binding.extend_from_slice(b"{}");
        } else {
            encode(bounds, &elements, &mut binding)?;
        }
        Ok(Self {
            bounds: bounds.to_vec(),
            elements,
            binding,
        })
    }

    pub fn bounds(&self) -> &[Bounds] {
        &self.bounds
    }
    pub fn elements(&self) -> &[Option<T>] {
        &self.elements
    }

    /// None means outside the shape. Some(&None) is an in-range NULL element.
    pub fn get(&self, indexes: &[i32]) -> Option<&Option<T>> {
        if indexes.len() != self.bounds.len() {
            return None;
        }
        let mut pos: usize = 0;
        for (&index, &(lo, hi)) in indexes.iter().zip(&self.bounds) {
            if !(lo..=hi).contains(&index) {
                return None;
            }
            pos = pos * width((lo, hi)).ok()? + (index - lo) as usize;
        }
        self.elements.get(pos)
    }
}

impl<T> BindValue for PgArray<T> {
    fn to_bind_bytes(&self) -> Vec<u8> {
        self.binding.clone()
    }
}

impl<T: ArrayElement> CastValue for PgArray<T> {
    fn cast_bytes(bytes: &[u8]) -> Result<Self, FieldCode> {
        parse(bytes, false)
    }
    fn decode_bytes(bytes: &[u8]) -> Result<Self, FieldCode> {
        parse(bytes, true)
    }
}

fn encode<T: ArrayElement>(
    bounds: &[Bounds],
    values: &[Option<T>],
    out: &mut Vec<u8>,
) -> Result<(), FieldCode> {
    let stride = values.len() / width(bounds[0])?;
    out.push(b'{');
    for (i, slice) in values.chunks(stride).enumerate() {
        if i != 0 {
            out.push(b',');
        }
        if bounds.len() > 1 {
            encode(&bounds[1..], slice, out)?;
        } else if let Some(value) = &slice[0] {
            let bytes = value.element_bytes()?;
            if bytes.len() > MAX_BYTES {
                return Err(TooLong);
            }
            if bytes.contains(&0) {
                return Err(InvalidValue);
            }
            let quote = bytes.is_empty()
                || bytes.eq_ignore_ascii_case(b"NULL")
                || bytes.iter().any(|c| *c <= b' ' || b"{},\"\\".contains(c));
            if quote {
                out.push(b'"');
            }
            for byte in bytes {
                if byte == b'"' || byte == b'\\' {
                    out.push(b'\\');
                }
                out.push(byte);
            }
            if quote {
                out.push(b'"');
            }
        } else {
            out.extend_from_slice(b"NULL");
        }
        if out.len() >= MAX_BYTES {
            return Err(TooLong);
        }
    }
    out.push(b'}');
    Ok(())
}

// Parse the shape from actual elements. A supplied dimension prefix is
// checked afterwards and never controls an allocation or recursion depth.
struct Parser<'a> {
    remaining: &'a [u8],
    stored: bool,
}

impl Parser<'_> {
    fn take(&mut self, byte: u8) -> bool {
        if self.remaining.first() != Some(&byte) {
            return false;
        }
        self.remaining = &self.remaining[1..];
        true
    }

    fn next(&mut self) -> Result<u8, FieldCode> {
        let (&byte, rest) = self.remaining.split_first().ok_or(InvalidValue)?;
        self.remaining = rest;
        Ok(byte)
    }

    fn index(&mut self, separator: u8) -> Result<i32, FieldCode> {
        let n = self
            .remaining
            .iter()
            .position(|&b| b == separator)
            .ok_or(InvalidValue)?;
        let value = i64::cast_bytes(&self.remaining[..n])?;
        self.remaining = &self.remaining[n + 1..];
        i32::try_from(value).map_err(|_| InvalidValue)
    }

    fn value<T: ArrayElement>(&mut self) -> Result<Option<T>, FieldCode> {
        let quoted = self.take(b'"');
        let mut escaped = false;
        let mut bytes = Vec::new();
        loop {
            if !quoted && matches!(self.remaining.first(), Some(b',' | b'}')) {
                break;
            }
            match self.next()? {
                b'"' if quoted => break,
                b'\\' => {
                    escaped = true;
                    bytes.push(self.next()?);
                }
                b'"' | b'{' if !quoted => return Err(InvalidValue),
                ch if !quoted && ch.is_ascii_whitespace() => return Err(InvalidValue),
                ch => bytes.push(ch),
            }
        }
        if !quoted && bytes.is_empty() {
            return Err(InvalidValue);
        }
        if !quoted && !escaped && bytes.eq_ignore_ascii_case(b"NULL") {
            return Ok(None);
        }
        T::read_element(&bytes, self.stored).map(Some)
    }

    fn list<T: ArrayElement>(
        &mut self,
        depth: usize,
        values: &mut Vec<Option<T>>,
    ) -> Result<Vec<usize>, FieldCode> {
        if depth == MAX_DIMS || !self.take(b'{') {
            return Err(InvalidValue);
        }
        if depth == 0 && self.take(b'}') {
            return Ok(vec![]);
        }
        let nested = self.remaining.first() == Some(&b'{');
        let mut shape = vec![0];
        loop {
            if nested {
                let child = self.list(depth + 1, values)?;
                if shape[0] == 0 {
                    shape.extend(child);
                } else if shape[1..] != child {
                    return Err(InvalidValue);
                }
            } else {
                values.push(self.value()?);
            }
            shape[0] += 1;
            if self.take(b'}') {
                break;
            }
            if !self.take(b',') {
                return Err(InvalidValue);
            }
        }
        Ok(shape)
    }
}

fn parse<T: ArrayElement>(bytes: &[u8], stored: bool) -> Result<PgArray<T>, FieldCode> {
    if bytes.len() > MAX_BYTES {
        return Err(TooLong);
    }
    if bytes.contains(&0) {
        return Err(InvalidValue);
    }
    let mut parser = Parser {
        remaining: bytes,
        stored,
    };
    let mut bounds = Vec::new();
    while parser.take(b'[') {
        if bounds.len() == MAX_DIMS {
            return Err(InvalidValue);
        }
        bounds.push((parser.index(b':')?, parser.index(b']')?));
    }
    if !bounds.is_empty() && !parser.take(b'=') {
        return Err(InvalidValue);
    }
    let mut values = Vec::new();
    let shape = parser.list(0, &mut values)?;
    if !parser.remaining.is_empty() {
        return Err(InvalidValue);
    }
    if bounds.is_empty() {
        bounds.extend(shape.into_iter().map(|len| (1, len as i32)));
    } else {
        if shape.len() != bounds.len() {
            return Err(InvalidValue);
        }
        for (&range, len) in bounds.iter().zip(shape) {
            if width(range)? != len {
                return Err(InvalidValue);
            }
        }
    }
    PgArray::with_bounds(&bounds, values)
}
