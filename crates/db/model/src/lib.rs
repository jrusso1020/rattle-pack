//! Validated values, row decoding and typed query descriptions.

#[cfg_attr(feature = "rust-compat", path = "rust_compat.rs")]
mod verified;

mod array;
pub use array::{ArrayElement, PgArray};
mod association;
mod transport;
pub use transport::{TextEncoding, TransportError, TransportKind, TransportValue};
mod binary;
pub use binary::Binary;
mod changeset;
pub use crate::cast_fields as cast;
pub use changeset::{CastValue, Params};
mod decimal;
pub use decimal::Decimal;
mod declaration;
#[doc(hidden)]
pub use declaration::ReadField;
mod embedded;
pub use crate::declare_embed as embed;
#[doc(hidden)]
pub use embedded::check_embed_keys;
pub use embedded::{
    EmbedChange, EmbedError, EmbedField, EmbedListError, EmbedPatch, EmbedSegment, EmbedValue,
    Embedded, EmbeddedRecord,
};
mod enumeration;
mod jsonb;
mod key;
pub use crate::declare_db_enum as db_enum;
pub use crate::declare_migration_modules as migration_modules;
pub use crate::declare_model as model;
#[doc(hidden)]
pub use enumeration::label_width;
pub use jsonb::Jsonb;
pub use key::{
    CompositeBelongsTo, CompositeHasMany, KeyPair, KeyTriple, KeyedBelongsTo, KeyedHasMany,
    RecordKey,
};
pub mod database;
pub mod migration;
pub mod schema;
pub use migration::Migration;
mod range;
pub use range::{PgRange, RangeElement};
mod select;
mod timestamp;
pub use timestamp::{Date, LocalTimestamp, Time, Timestamp};
mod uuid;
pub use uuid::Uuid;
pub mod validate;
pub mod write;
pub use crate::declare_associations as associations;
pub use write::{
    BulkInsertDescriptor, BulkResult, BulkSession, BulkStatement, CheckedWriteResult, Conflict,
    Creation, CreationResult, Delete, Edit, Insert, ReturningResult, ReturningSession, Update,
    WriteDescriptor, WriteError, WriteKind, WriteOutcome, WriteResult, WriteSession,
    WriteStatement,
};

pub use association::{
    AssociationKey, BelongsTo, ChildChange, CompositeNested, CompositeNestedChangeset, ForeignKey,
    HasMany, HasOne, JoinKeys, KeyedNested, KeyedNestedChangeset, LinkChanges, LinkSession, Loaded,
    LoadedParents, LoadedThrough, Nested, NestedCast, NestedChangeset, NestedDraft, NestedError,
    NestedResult, NestedScope, NestedWrite, NestedWriteError, PreloadError, ReplaceError,
    ReplaceResult, Through,
};
pub use select::{
    count_rows, Aggregate, Aggregates, AtDepth, BatchCursor, BindValue, BuildError, Column,
    Correlation, Cte, CtePage, CursorKey, Dialect, Entity, FieldPage, Fields, FrameBound,
    FrameExclusion, FrameMode, GroupBy, GroupedRows, Having, Inner, Inverse, Join, JoinPath,
    JoinedFields, JoinedPage, JoinedPageFields, Left, LikePattern, Navigation, OptionalColumn,
    OptionalQuery, Order, Over, PathFields, Pluck, Predicate, Preload, PreloadMany, Projected,
    Projection, RangeInterval, Ranking, ReadQuery, Recursive, Select, SetPair, Siblings,
    SingleQuery, Subquery, Table, Window, WindowQuery, WithChild, WithChildren, WithParent,
    WithRelations,
};

use std::marker::PhantomData;

fn hex_digit(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Opt an application value into [model!] declarations.
///
/// Use [CastValue::cast_bytes] for external input and [CastValue::decode_bytes]
/// for stored text. [BindValue] must encode a value that decodes back to an
/// equal value. Equality drives tracked edits. Use a private representation
/// to keep invalid values out of both writes and filters.
pub trait CustomField: CastValue + BindValue + PartialEq {
    /// Check application-owned metadata before constructing typed columns.
    fn valid_declaration() -> bool {
        true
    }
}

/// A positive identity that fits a signed 64-bit database column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Id(i64);

impl Id {
    pub fn new(value: i64) -> Option<Self> {
        if verified::positive_id(value) {
            Some(Self(value))
        } else {
            None
        }
    }

    /// Parse canonical decimal bytes. A sign, leading zero or overflow is invalid.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        verified::parse_id(bytes).map(Self)
    }

    pub fn get(self) -> i64 {
        self.0
    }
}

/// A named database rule that can be associated with a typed field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConstraintKind {
    Unique,
    ForeignKey,
    Check,
    Exclusion,
}

/// A stable validation reason suitable for reporting without field contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldCode {
    Required,
    TooLong,
    InvalidText,
    Blank,
    InvalidId,
    InvalidValue,
    NotIncluded,
    OutOfRange { min: i64, max: i64 },
    InvalidFormat { rule: &'static str },
    Conflict,
    Constraint(ConstraintKind),
}

impl FieldCode {
    /// Stable translation key. Combine with the model and field in your application.
    pub fn key(self) -> &'static str {
        match self {
            Self::Required => "required",
            Self::TooLong => "too_long",
            Self::InvalidText => "invalid_text",
            Self::Blank => "blank",
            Self::InvalidId => "invalid_id",
            Self::InvalidValue => "invalid_value",
            Self::NotIncluded => "not_included",
            Self::OutOfRange { .. } => "out_of_range",
            Self::InvalidFormat { .. } => "invalid_format",
            Self::Conflict => "conflict",
            Self::Constraint(ConstraintKind::Unique) => "unique",
            Self::Constraint(ConstraintKind::ForeignKey) => "foreign_key",
            Self::Constraint(ConstraintKind::Check) => "check",
            Self::Constraint(ConstraintKind::Exclusion) => "exclusion",
        }
    }
}

/// A validation error against an application-chosen field name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldError {
    pub field: &'static str,
    pub code: FieldCode,
}

/// A validated application write or errors for its writable fields.
pub type Changeset<T> = Result<T, Vec<FieldError>>;

/// Nonblank printable ASCII validated against a caller-supplied byte limit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Text(Vec<u8>);

impl Text {
    pub fn parse(bytes: &[u8], max: u16) -> Result<Self, FieldCode> {
        match verified::checked_text(bytes, max) {
            Ok(value) => Ok(Self(value)),
            Err(1) => Err(FieldCode::Required),
            Err(2) => Err(FieldCode::TooLong),
            Err(3) => Err(FieldCode::InvalidText),
            Err(_) => Err(FieldCode::Blank),
        }
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }
}

/// A malformed database row or field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowError {
    FieldCount { expected: usize, actual: usize },
    MissingColumn { column: usize },
    Null { column: usize },
    Invalid { column: usize, code: FieldCode },
}

/// Read-only access to columns in an exact-width raw text row.
pub struct Row<'a> {
    fields: &'a [Option<Vec<u8>>],
}

impl<'a> Row<'a> {
    pub fn new(fields: &'a [Option<Vec<u8>>], expected: usize) -> Result<Self, RowError> {
        if fields.len() != expected {
            return Err(RowError::FieldCount {
                expected,
                actual: fields.len(),
            });
        }
        Ok(Self { fields })
    }

    /// SQL NULL is distinct from an empty byte string.
    pub fn optional(&self, column: usize) -> Result<Option<&'a [u8]>, RowError> {
        verified::column(self.fields, column).ok_or(RowError::MissingColumn { column })
    }

    pub fn required(&self, column: usize) -> Result<&'a [u8], RowError> {
        self.optional(column)?.ok_or(RowError::Null { column })
    }

    /// Decode a rectangular PostgreSQL array from its stored representation.
    pub fn array<T: ArrayElement>(&self, column: usize) -> Result<PgArray<T>, RowError> {
        PgArray::decode_bytes(self.required(column)?)
            .map_err(|code| RowError::Invalid { column, code })
    }

    /// Decode a required application field using its database representation.
    pub fn custom<T: CustomField>(&self, column: usize) -> Result<T, RowError> {
        T::decode_bytes(self.required(column)?).map_err(|code| RowError::Invalid { column, code })
    }

    pub fn id(&self, column: usize) -> Result<Id, RowError> {
        Id::parse(self.required(column)?).ok_or(RowError::Invalid {
            column,
            code: FieldCode::InvalidId,
        })
    }

    pub fn text(&self, column: usize, max: u16) -> Result<Text, RowError> {
        Text::parse(self.required(column)?, max).map_err(|code| RowError::Invalid { column, code })
    }

    pub fn decimal(&self, column: usize) -> Result<Decimal, RowError> {
        Decimal::parse(self.required(column)?).ok_or(RowError::Invalid {
            column,
            code: FieldCode::InvalidValue,
        })
    }

    pub fn uuid(&self, column: usize) -> Result<Uuid, RowError> {
        Uuid::parse(self.required(column)?).ok_or(RowError::Invalid {
            column,
            code: FieldCode::InvalidValue,
        })
    }

    /// Read the default PostgreSQL hex representation, limiting decoded bytes.
    pub fn binary(&self, column: usize, max: u16) -> Result<Binary, RowError> {
        let value = Binary::decode_bytes(self.required(column)?)
            .map_err(|code| RowError::Invalid { column, code })?;
        if value.as_bytes().len() > usize::from(max) {
            return Err(RowError::Invalid {
                column,
                code: FieldCode::TooLong,
            });
        }
        Ok(value)
    }

    pub fn date(&self, column: usize) -> Result<Date, RowError> {
        self.civil(column)
    }

    pub fn time(&self, column: usize) -> Result<Time, RowError> {
        self.civil(column)
    }

    pub fn local_timestamp(&self, column: usize) -> Result<LocalTimestamp, RowError> {
        self.civil(column)
    }

    fn civil<T: CastValue>(&self, column: usize) -> Result<T, RowError> {
        T::cast_bytes(self.required(column)?).map_err(|code| RowError::Invalid { column, code })
    }

    pub fn timestamp(&self, column: usize) -> Result<Timestamp, RowError> {
        Timestamp::parse(self.required(column)?).ok_or(RowError::Invalid {
            column,
            code: FieldCode::InvalidValue,
        })
    }

    /// Decode a canonical signed decimal integer.
    pub fn i64(&self, column: usize) -> Result<i64, RowError> {
        verified::parse_integer(self.required(column)?).ok_or(RowError::Invalid {
            column,
            code: FieldCode::InvalidValue,
        })
    }

    /// Decode PostgreSQL or SQLite text representations of a boolean.
    pub fn boolean(&self, column: usize) -> Result<bool, RowError> {
        verified::parse_boolean(self.required(column)?).ok_or(RowError::Invalid {
            column,
            code: FieldCode::InvalidValue,
        })
    }
}

/// Which typed assignments a physical database column accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldWrite {
    /// Inserts and updates may set the value.
    Writable,
    /// Inserts may set the value. Updates and conflict replacements cannot.
    InsertOnly,
    /// The database supplies the value. It remains readable and filterable.
    Generated,
    /// A database default on creation and a statement clock on changed rows.
    UpdatedAt,
}

/// An application type that can check and decode its raw selected fields.
pub trait Model: Sized {
    fn has_binary_fields() -> bool {
        false
    }
    /// Declared result-column representation; hand-written models must override for Binary.
    fn field_transport_kind(_column: &str) -> TransportKind {
        TransportKind::Text
    }
    /// Explicit generated Id identity column, if declared by the model.
    fn generated_id() -> Option<&'static str> {
        None
    }
    /// A declared optimistic lock uses the same column reader as tracked edits.
    fn lock_column() -> Result<Option<Column<Self, Id>>, BuildError> {
        Ok(None)
    }

    /// Model-wide assignment policy, keyed by the mapped SQL name.
    fn field_write(_column: &str) -> FieldWrite {
        FieldWrite::Writable
    }

    fn from_row(row: &[Option<Vec<u8>>]) -> Result<Self, RowError>;
}

/// Raw text fields in column order. SQL NULL is distinct from an empty value.
pub type RawRow = Vec<Option<Vec<u8>>>;

/// Raw rows from a repository adapter, in returned order.
pub type RawRows = Vec<RawRow>;

/// Failure while executing and decoding a typed query.
#[derive(Debug, PartialEq, Eq)]
pub enum FetchError<E> {
    /// A sibling failed. The index is zero-based within its association level.
    PreloadBranch {
        depth: usize,
        index: usize,
        error: Box<FetchError<E>>,
    },
    /// A related selection failed. The first association is at depth one.
    Preload {
        depth: usize,
        error: Box<PreloadError<E>>,
    },
    Build(BuildError),
    /// A first or last lookup requires an explicit ordering.
    MissingOrder,
    /// A batch key was absent, repeated, out of range or out of order. The position is zero-based.
    InvalidCursor {
        row: usize,
    },
    /// A scalar SELECT returned no row, even though it must always return one.
    MissingScalar,
    Adapter(E),
    TooManyRows {
        limit: u16,
        actual: usize,
    },
    /// `row` is the zero-based row index.
    Decode {
        row: usize,
        error: RowError,
    },
}

impl<E> From<BuildError> for FetchError<E> {
    fn from(error: BuildError) -> Self {
        Self::Build(error)
    }
}

/// A maximum result count between one and 64 rows inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageLimit(u16);

impl PageLimit {
    pub fn new(value: u16) -> Option<Self> {
        if verified::valid_page(value) {
            Some(Self(value))
        } else {
            None
        }
    }

    pub fn get(self) -> u16 {
        self.0
    }
}

/// A value to bind separately from a trusted statement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Param<'a> {
    Text(&'a [u8]),
    Id(Id),
    Limit(PageLimit),
    Integer(i64),
    Date(Date),
    Time(Time),
    LocalTimestamp(LocalTimestamp),
    Timestamp(Timestamp),
    Uuid(Uuid),
    Decimal(&'a Decimal),
    Binary(&'a Binary),
    Boolean(bool),
}

impl Param<'_> {
    /// Preserve explicit Binary provenance; legacy to_bytes remains unchanged.
    pub fn to_transport_value(self) -> TransportValue {
        match self {
            Self::Binary(value) => value.to_transport_value(),
            other => TransportValue::Text(Some(other.to_bytes())),
        }
    }

    pub fn to_bytes(self) -> Vec<u8> {
        match self {
            Self::Text(bytes) => bytes.to_vec(),
            Self::Id(id) => id.get().to_string().into_bytes(),
            Self::Limit(limit) => limit.get().to_string().into_bytes(),
            Self::Integer(value) => value.to_string().into_bytes(),
            Self::Date(value) => value.to_bind_bytes(),
            Self::Time(value) => value.to_bind_bytes(),
            Self::LocalTimestamp(value) => value.to_bind_bytes(),
            Self::Timestamp(value) => value.to_bind_bytes(),
            Self::Uuid(value) => value.to_bind_bytes(),
            Self::Decimal(value) => value.to_bind_bytes(),
            Self::Binary(value) => value.to_bind_bytes(),
            // Canonical SQL text derives from the bool type, never raw text contents.
            Self::Boolean(value) => {
                if value {
                    b"1".to_vec()
                } else {
                    b"0".to_vec()
                }
            }
        }
    }
}

/// A static SQL statement, ordered bindings and expected row model.
///
/// The application owns the SQL and placeholder positions. The repository
/// enforces the result count during execution.
pub struct Query<'a, M: Model> {
    sql: &'static str,
    params: &'a [Param<'a>],
    limit: PageLimit,
    model: PhantomData<M>,
}

impl<'a, M: Model> Query<'a, M> {
    pub fn one(sql: &'static str, params: &'a [Param<'a>]) -> Self {
        Self::many(sql, params, PageLimit(1))
    }

    pub fn many(sql: &'static str, params: &'a [Param<'a>], limit: PageLimit) -> Self {
        Self {
            sql,
            params,
            limit,
            model: PhantomData,
        }
    }

    pub fn sql(&self) -> &'static str {
        self.sql
    }

    pub fn params(&self) -> &'a [Param<'a>] {
        self.params
    }

    pub fn max_rows(&self) -> u16 {
        self.limit.get()
    }

    pub fn transport_values(&self) -> Vec<TransportValue> {
        self.params.iter().map(|p| p.to_transport_value()).collect()
    }
    pub fn bind_values(&self) -> Vec<Vec<u8>> {
        let mut values = Vec::with_capacity(self.params.len());
        for &param in self.params {
            values.push(param.to_bytes());
        }
        values
    }

    /// Decode one result row using the query's model.
    pub fn decode(&self, row: &[Option<Vec<u8>>]) -> Result<M, RowError> {
        M::from_row(row)
    }

    /// Call the adapter once, validate the count, and decode rows in order.
    /// The adapter should enforce the supplied count while reading the result.
    pub fn fetch<E, F>(&self, execute: F) -> Result<Vec<M>, FetchError<E>>
    where
        F: FnOnce(&'static str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        self.fetch_with_dialect(Dialect::Postgres, execute)
    }
    pub fn fetch_with_dialect<E, F>(
        &self,
        dialect: Dialect,
        execute: F,
    ) -> Result<Vec<M>, FetchError<E>>
    where
        F: FnOnce(&'static str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        let values = self.transport_values();
        if dialect != Dialect::Postgres
            && (M::has_binary_fields() || values.iter().any(|v| v.kind() == TransportKind::Binary))
        {
            return Err(FetchError::Build(BuildError::UnsupportedDialect));
        }
        let values = values
            .into_iter()
            .map(|v| {
                v.into_text(TextEncoding::PostgresBinaryHex)
                    .map_err(|_| FetchError::Build(BuildError::InvalidBinding))
                    .and_then(|v| v.ok_or(FetchError::Build(BuildError::InvalidBinding)))
            })
            .collect::<Result<Vec<_>, _>>()?;
        fetch_rows(self.sql(), values, self.max_rows(), execute)
    }
}

fn fetch_rows<'sql, M: Model, E, F>(
    sql: &'sql str,
    bindings: Vec<Vec<u8>>,
    limit: u16,
    execute: F,
) -> Result<Vec<M>, FetchError<E>>
where
    F: FnOnce(&'sql str, &[&[u8]], usize) -> Result<RawRows, E>,
{
    fetch_decoded(sql, bindings, limit, execute, M::from_row)
}

fn fetch_decoded<'sql, T, E, F>(
    sql: &'sql str,
    bindings: Vec<Vec<u8>>,
    limit: u16,
    execute: F,
    decode: impl Fn(&[Option<Vec<u8>>]) -> Result<T, RowError>,
) -> Result<Vec<T>, FetchError<E>>
where
    F: FnOnce(&'sql str, &[&[u8]], usize) -> Result<RawRows, E>,
{
    let mut params = Vec::with_capacity(bindings.len());
    for value in &bindings {
        params.push(value.as_slice());
    }
    let returned = execute(sql, &params, limit as usize).map_err(FetchError::Adapter)?;
    if !verified::within_page(returned.len(), limit) {
        return Err(FetchError::TooManyRows {
            limit,
            actual: returned.len(),
        });
    }
    let mut decoded = Vec::with_capacity(returned.len());
    for (row, fields) in returned.iter().enumerate() {
        decoded.push(decode(fields).map_err(|error| FetchError::Decode { row, error })?);
    }
    Ok(decoded)
}

#[cfg(test)]
mod select_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_fit_the_positive_signed_domain() {
        assert_eq!(Id::new(-1), None);
        assert_eq!(Id::new(0), None);
        assert_eq!(Id::new(i64::MAX).unwrap().get(), i64::MAX);
        assert_eq!(Id::parse(b"9223372036854775807"), Id::new(i64::MAX));
        assert_eq!(Id::parse(b"9223372036854775808"), None);
        assert_eq!(Id::parse(b"99999999999999999999"), None);
        assert_eq!(Id::parse(b""), None);
        assert_eq!(Id::parse(b"0"), None);
        assert_eq!(Id::parse(b"01"), None);
        assert_eq!(Id::parse(b"+1"), None);
        assert_eq!(Id::parse(b"-1"), None);
        assert_eq!(Id::parse(b"1 "), None);
        assert_eq!(Id::parse(b"1\0"), None);
        assert_eq!(Id::parse(b"1"), Id::new(1));
    }

    #[test]
    fn text_reports_stable_codes_and_keeps_spelling() {
        assert_eq!(Text::parse(b"", 2), Err(FieldCode::Required));
        assert_eq!(Text::parse(b"x", 0), Err(FieldCode::TooLong));
        assert_eq!(Text::parse(b"x\n", 1), Err(FieldCode::TooLong));
        assert_eq!(Text::parse(b"x\n", 2), Err(FieldCode::InvalidText));
        assert_eq!(Text::parse(&[127], 8), Err(FieldCode::InvalidText));
        assert_eq!(Text::parse(b"  ", 2), Err(FieldCode::Blank));
        assert_eq!(
            Text::parse(b" Ada's work; $1 ", 16).unwrap().as_bytes(),
            b" Ada's work; $1 "
        );
    }

    #[test]
    fn rows_distinguish_missing_null_empty_and_invalid() {
        let fields = [None, Some(Vec::new()), Some(b"24".to_vec())];
        assert!(matches!(
            Row::new(&fields, 4),
            Err(RowError::FieldCount {
                expected: 4,
                actual: 3
            })
        ));
        let row = Row::new(&fields, 3).unwrap();
        assert_eq!(row.optional(0), Ok(None));
        assert_eq!(row.required(0), Err(RowError::Null { column: 0 }));
        assert_eq!(row.required(1).unwrap(), b"");
        assert_eq!(
            row.id(1),
            Err(RowError::Invalid {
                column: 1,
                code: FieldCode::InvalidId
            })
        );
        assert_eq!(
            row.text(1, 64),
            Err(RowError::Invalid {
                column: 1,
                code: FieldCode::Required
            })
        );
        assert_eq!(row.id(2).unwrap().get(), 24);
        assert_eq!(row.optional(3), Err(RowError::MissingColumn { column: 3 }));
    }

    struct Record(Id);

    impl Model for Record {
        fn from_row(row: &[Option<Vec<u8>>]) -> Result<Self, RowError> {
            Ok(Self(Row::new(row, 1)?.id(0)?))
        }
    }

    #[test]
    fn queries_keep_bindings_ordered_and_decode_the_selected_model() {
        assert!(PageLimit::new(0).is_none());
        assert!(PageLimit::new(65).is_none());
        let limit = PageLimit::new(64).unwrap();
        let params = [
            Param::Text(b"Ada's note; $1"),
            Param::Id(Id::new(2).unwrap()),
            Param::Limit(limit),
        ];
        let sql = "SELECT id FROM tasks WHERE title = $1 AND project_id = $2 LIMIT $3";
        let query = Query::<Record>::many(sql, &params, limit);
        assert_eq!(query.sql(), sql);
        assert_eq!(query.max_rows(), 64);
        assert_eq!(query.params(), &params);
        assert_eq!(
            query.bind_values(),
            vec![b"Ada's note; $1".to_vec(), b"2".to_vec(), b"64".to_vec()]
        );
        assert_eq!(query.decode(&[Some(b"7".to_vec())]).unwrap().0.get(), 7);
        assert_eq!(Query::<Record>::one("SELECT 1", &[]).max_rows(), 1);
    }

    #[test]
    fn fetch_distinguishes_adapter_count_and_row_errors() {
        let params = [Param::Id(Id::new(27).unwrap())];
        let sql = "SELECT id FROM tickets WHERE id = $1";
        let query = Query::<Record>::one(sql, &params);
        let good = query
            .fetch(|statement, bound, max| {
                assert_eq!(statement, sql);
                assert!(bound.len() == 1 && bound[0] == b"27");
                assert_eq!(max, 1);
                Ok::<RawRows, ()>(vec![vec![Some(b"27".to_vec())]])
            })
            .unwrap();
        assert_eq!(good[0].0.get(), 27);
        assert!(query
            .fetch(|_, _, _| Ok::<RawRows, ()>(vec![]))
            .unwrap()
            .is_empty());
        assert!(matches!(
            query.fetch(|_, _, _| Err("offline")),
            Err(FetchError::Adapter("offline"))
        ));
        assert!(matches!(
            query.fetch(|_, _, _| Ok::<RawRows, ()>(vec![vec![None], vec![None]])),
            Err(FetchError::TooManyRows {
                limit: 1,
                actual: 2
            })
        ));
        let list = Query::<Record>::many(sql, &params, PageLimit::new(2).unwrap());
        assert!(matches!(
            list.fetch(|_, _, _| Ok::<RawRows, ()>(vec![vec![Some(b"27".to_vec())], vec![None]])),
            Err(FetchError::Decode {
                row: 1,
                error: RowError::Null { column: 0 }
            })
        ));
    }
}
