//! A field list drives both sides of the positional row contract.

use super::{ArrayElement, Binary, CustomField, PgArray, Row, RowError, Text};

// A type fragment can include nested generics such as Option<PgArray<i64>>.
// Dispatch reads by type so forwarding that fragment keeps the same decoding
// and limit requirements on both sides of Option.
#[doc(hidden)]
pub trait ReadField: Sized {
    fn transport_kind() -> super::TransportKind {
        super::TransportKind::Text
    }
    type Limit;
    const MAX: u16 = 0;
    fn valid_type() -> bool {
        true
    }
    fn read_field(row: &Row<'_>, column: usize, limit: Self::Limit) -> Result<Self, RowError>;
}

macro_rules! scalar_readers {
    ($($ty:ty => $read:ident),+) => { $(
        impl ReadField for $ty {
            type Limit = ();
            fn read_field(row: &Row<'_>, column: usize, _: ()) -> Result<Self, RowError> {
                row.$read(column)
            }
        }
    )+ };
}
scalar_readers!(super::Id => id, super::Decimal => decimal, super::Uuid => uuid,
    super::Date => date, super::Time => time, super::LocalTimestamp => local_timestamp,
    super::Timestamp => timestamp, i64 => i64, bool => boolean);

impl<T: CustomField> ReadField for T {
    fn transport_kind() -> super::TransportKind {
        <T as super::BindValue>::transport_kind()
    }
    fn valid_type() -> bool {
        T::valid_declaration()
    }
    type Limit = ();
    fn read_field(row: &Row<'_>, column: usize, _: ()) -> Result<Self, RowError> {
        row.custom(column)
    }
}

impl<T: ArrayElement> ReadField for PgArray<T> {
    fn valid_type() -> bool {
        T::valid_element()
    }
    type Limit = ();
    fn read_field(row: &Row<'_>, column: usize, _: ()) -> Result<Self, RowError> {
        row.array(column)
    }
}

impl ReadField for Text {
    type Limit = u16;
    const MAX: u16 = u16::MAX;
    fn read_field(row: &Row<'_>, column: usize, limit: u16) -> Result<Self, RowError> {
        row.text(column, limit)
    }
}

impl ReadField for Binary {
    fn transport_kind() -> super::TransportKind {
        super::TransportKind::Binary
    }
    type Limit = u16;
    const MAX: u16 = Binary::MAX_BYTES;
    fn read_field(row: &Row<'_>, column: usize, limit: u16) -> Result<Self, RowError> {
        row.binary(column, limit)
    }
}

/// Declare a record and its ordered projection. Import this as `model!`.
///
/// Declare the table name or a pair of schema and table names.
/// Choose Id, bounded Text or Binary, Decimal, Date, Time, LocalTimestamp,
/// Timestamp, Uuid, i64, bool, [crate::PgArray] or an imported [crate::CustomField]
/// type. A literal after `=>` overrides the column
/// name. Binary limits count raw bytes. Text accepts a domain predicate.
/// Use `#[generated]` when the database supplies the value and `#[insert_only]`
/// for values that cannot change after creation. Both remain in RETURNING.
/// Mark one required Id with `#[lock_version]` to require a version on updates
/// and deletes. Give it a positive default in the database.
/// Mark a required Timestamp with `#[updated_at]` for automatic typed
/// updates. Supply a statement-time default for it in the database schema.
/// Apply `#[validate(rule)]` to a field for each additional rule. A rule
/// accepts a reference to the present value and returns `Result<(), FieldCode>`.
/// Use `Option<Id>` or `Option<Text>(64)` for nullable values. Queries bind
/// the underlying non-null type. SQL NULL remains distinct from invalid data.
/// Field visibility applies to the value and the matching query column.
/// Declare named identities with one to eight Id or Uuid fields in a `keys` block.
/// Append a `virtuals { pub selected: bool = false, }` block after any keys.
/// Virtual fields initialize on each decode and have no database column.
/// Keep write inputs and versioned schema changes separate.
#[macro_export]
macro_rules! declare_model {
    (
        $(#[$attr:meta])*
        $vis:vis struct $record:ident ($first:literal $(, $second:literal)?) {
            $(
                $(#[$option:ident $(($rule:expr))?])*
                $access:vis $field:ident : $kind:ident $(<$inner:ty>)?
                $(($limit:expr $(, $check:path)?))?
                $(=> $source:literal)?
            ),+ $(,)?
        }
        $(keys { $($scope:vis $method:ident ($($component:tt)+);)+ })?
        $(virtuals { $($local:vis $name:ident : $ty:ty = $initial:expr),+ $(,)? })?
    ) => {
        $(#[$attr])*
        $vis struct $record {
            $($access $field: $kind $(<$inner>)?,)+
            $($($local $name: $ty,)+)?
        }

        impl $record {
            $($( $crate::model!(@record_key $scope $method ($($component)+)); )+)?

            /// Database column names in decoder order.
            $vis const COLUMNS: &'static [&'static str] = &[
                $($crate::model!(@name $field $(, $source)?)),+
            ];

            /// Check the schema, table name and projection before querying.
            $vis fn table() -> ::std::result::Result<$crate::Table<Self>, $crate::BuildError> {
                $(
                    $crate::model!(@check_type $field, $kind $(<$inner>)?);
                )+
                $crate::model!(@table Self, $first $(, $second)?)
            }

            /// Begin an insert which returns this model's declared projection.
            $vis fn insert() -> ::std::result::Result<$crate::Insert<Self>, $crate::BuildError> {
                Ok($crate::Insert::new(Self::table()?))
            }

            /// Begin an update with a required equality predicate.
            $vis fn update<T: $crate::BindValue>(
                key: $crate::Column<Self, T>, value: &T,
            ) -> ::std::result::Result<$crate::Update<Self>, $crate::BuildError> {
                $crate::Update::new(Self::table()?, key, value)
            }

            /// Start a delete with a required equality predicate.
            $vis fn delete<T: $crate::BindValue>(
                key: $crate::Column<Self, T>, value: &T,
            ) -> ::std::result::Result<$crate::Delete<Self>, $crate::BuildError> {
                $crate::Delete::new(Self::table()?, key, value)
            }

            /// Track changes relative to this record, scoped by a unique key.
            $vis fn edit<T: $crate::BindValue>(
                &self, key: $crate::Column<Self, T>,
            ) -> ::std::result::Result<$crate::Edit<'_, Self>, $crate::BuildError> {
                $crate::Edit::new(self, Self::table()?, key)
            }

            /// Start a bounded, typed query over this model's fields.
            $vis fn select(
                limit: $crate::PageLimit,
            ) -> ::std::result::Result<$crate::Select<Self>, $crate::BuildError> {
                Ok($crate::Select::new(Self::table()?, limit))
            }

            $(
                $access fn $field() -> ::std::result::Result<
                    $crate::Column<Self, $crate::model!(@binding $kind $(<$inner>)?)>,
                    $crate::BuildError,
                > {
                    $crate::model!(@check_type $field, $kind $(<$inner>)?);
                    let column = $crate::Column::mapped(
                        stringify!($field), $crate::model!(@name $field $(, $source)?),
                    )?;
                    let column = $crate::model!(@rules column, $kind $(<$inner>)?,
                        $(($limit $(, $check)?))? [$($($rule,)?)*]);
                    Ok($crate::model!(@column column, $field, $kind $(<$inner>)?))
                }
            )+
        }

        impl $crate::Entity for $record {
            fn table() -> ::std::result::Result<$crate::Table<Self>, $crate::BuildError> {
                Self::table()
            }
        }

        impl $crate::Model for $record {
            fn has_binary_fields() -> bool { false $( || $crate::model!(@transport $kind $(<$inner>)?) == $crate::TransportKind::Binary )+ }
            fn field_transport_kind(column: &str) -> $crate::TransportKind {
                $( if column == $crate::model!(@name $field $(, $source)?) { return $crate::model!(@transport $kind $(<$inner>)?); } )+
                $crate::TransportKind::Text
            }

            fn generated_id() -> Option<&'static str> {
                $( if $crate::model!(@is_id $kind) && $crate::model!(@name $field $(, $source)?) == "id" && $crate::model!(@policy $kind Writable; $(#[$option $(($rule))?])*) == $crate::FieldWrite::Generated { return Some("id"); } )+
                None
            }

            $( $crate::model!(@lock $field; $(#[$option $(($rule))?])*); )+

            fn field_write(column: &str) -> $crate::FieldWrite {
                $(
                    if column == $crate::model!(@name $field $(, $source)?) {
                        return $crate::model!(@policy $kind Writable; $(#[$option $(($rule))?])*);
                    }
                )+
                $crate::FieldWrite::Writable
            }

            fn from_row(
                fields: &[::std::option::Option<::std::vec::Vec<u8>>],
            ) -> ::std::result::Result<Self, $crate::RowError> {
                let row = $crate::Row::new(fields, Self::COLUMNS.len())?;
                let mut index = 0;
                // Field identifiers must never become bindings that shadow validators.
                let record = Self {
                    $($($name: $initial,)+)?
                    $(
                        $field: {
                            let at = index;
                            index += 1;
                            $crate::model!(@read row, at, $kind $(<$inner>)? $(($limit $(, $check)?))? [$($($rule,)?)*])?
                        },
                    )+
                };
                debug_assert_eq!(index, Self::COLUMNS.len());
                Ok(record)
            }
        }
    };
    (@record_key $vis:vis $method:ident ($a:ident $(: $ta:ident)?)) => {
        $vis fn $method() -> ::std::result::Result<
            $crate::RecordKey<$crate::Column<Self, $crate::associations!(@key $($ta)?,)>>,
            $crate::BuildError
        > {
            $crate::RecordKey::single(Self::$a()?)
        }
    };
    (@record_key $vis:vis $method:ident ($($field:ident $(: $kind:ident)?),+)) => {
        $vis fn $method() -> ::std::result::Result<
            $crate::RecordKey<($( $crate::Column<Self, $crate::associations!(@key $($kind)?,)>, )+)>,
            $crate::BuildError
        > {
            $crate::RecordKey::<($( $crate::Column<Self, $crate::associations!(@key $($kind)?,)>, )+)>::composite(
                ($(Self::$field()?,)+)
            )
        }
    };
    // Emit one reader per declaration. A second lock would define the same method twice.
    (@transport Option<$inner:ty>) => { <$inner as $crate::ReadField>::transport_kind() };
    (@transport $ty:ty) => { <$ty as $crate::ReadField>::transport_kind() };
    (@is_id Id) => { true };
    (@is_id $other:ident) => { false };
    (@lock $field:ident;) => {};
    (@lock $field:ident; #[lock_version] $($rest:tt)*) => {
        fn lock_column() -> ::std::result::Result<
            ::std::option::Option<$crate::Column<Self, $crate::Id>>, $crate::BuildError
        > {
            Ok(::std::option::Option::Some(Self::$field()?))
        }
    };
    (@lock $field:ident; #[$other:meta] $($rest:tt)*) => {
        $crate::model!(@lock $field; $($rest)*);
    };
    (@policy $kind:ident $mode:ident;) => { $crate::FieldWrite::$mode };
    (@policy $kind:ident $mode:ident; #[validate($rule:expr)] $($rest:tt)*) => {
        $crate::model!(@policy $kind $mode; $($rest)*)
    };
    (@policy $kind:ident Writable; #[generated] $($rest:tt)*) => {
        $crate::model!(@policy $kind Generated; $($rest)*)
    };
    (@policy $kind:ident Writable; #[insert_only] $($rest:tt)*) => {
        $crate::model!(@policy $kind InsertOnly; $($rest)*)
    };
    (@policy Id Writable; #[lock_version] $($rest:tt)*) => {
        $crate::model!(@policy Id Generated; $($rest)*)
    };
    (@policy Timestamp Writable; #[updated_at] $($rest:tt)*) => {
        $crate::model!(@policy Timestamp UpdatedAt; $($rest)*)
    };
    (@policy $kind:ident $mode:ident; $($rest:tt)+) => {
        compile_error!("expected #[validate(rule)] or one write rule: #[generated], #[insert_only], #[lock_version] on Id, or #[updated_at] on Timestamp")
    };
    (@name $field:ident) => { stringify!($field) };
    (@name $field:ident, $source:literal) => { $source };
    (@table $record:ty, $table:literal) => {
        $crate::Table::<$record>::new("public", $table, <$record>::COLUMNS)
    };
    (@table $record:ty, $schema:literal, $table:literal) => {
        $crate::Table::<$record>::new($schema, $table, <$record>::COLUMNS)
    };
    (@column $column:ident, $field:ident, Option<$kind:ty>) => {
        $column.nullable().read_with(|record: &Self| record.$field.as_ref())
    };
    (@column $column:ident, $field:ident, $kind:ty) => {
        $column.read_with(|record: &Self| ::std::option::Option::Some(&record.$field))
    };
    (@check_type $field:ident, $kind:ident $(<$inner:ty>)?) => {
        if !<$crate::model!(@binding $kind $(<$inner>)?) as $crate::ReadField>::valid_type() {
            return Err($crate::BuildError::InvalidFieldType { field: stringify!($field) });
        }
    };
    (@binding Option<$kind:ty>) => { $kind };
    (@binding $kind:ty) => { $kind };
    (@read $row:ident, $index:ident, Option<$kind:ty> $($args:tt)*) => {{
        match $row.optional($index)? {
            None => Ok(None),
            Some(_) => $crate::model!(@value $row, $index, [$kind] $($args)*).map(Some),
        }
    }};
    (@rules $column:ident, $kind:ident $(<$inner:ty>)?, []) => { $column };
    (@rules $column:ident, $kind:ident $(<$inner:ty>)?,
        $(($limit:expr $(, $check:path)?))? [$($rule:expr,)*]) => {
        $column.validate_with(|value: &$crate::model!(@binding $kind $(<$inner>)?)| {
            $(
                let max: u16 = $limit;
                if value.as_bytes().len() > max as usize {
                    return Err($crate::FieldCode::TooLong);
                }
                $(if !$check(value) {
                    return Err($crate::FieldCode::InvalidValue);
                })?
            )?
            $(($rule)(value)?;)*
            Ok(())
        })
    };
    (@read $row:ident, $index:ident, $kind:ident $(<$inner:ty>)? $(($max:expr $(, $check:path)?))? [$($rule:expr,)*]) => {
        $crate::model!(@value $row, $index, [$kind $(<$inner>)?] $(($max $(, $check)?))? [$($rule,)*])
    };
    (@value $row:ident, $index:ident, [$ty:ty] $(($max:expr $(, $check:path)?))? [$($rule:expr,)*]) => {{
        $(
            const _: [(); 1] = [(); ($max > 0 && $max <= <$ty as $crate::ReadField>::MAX) as usize];
        )?
        let value = <$ty as $crate::ReadField>::read_field(&$row, $index, ($($max)?))?;
        $($(if !$check(&value) {
            return Err($crate::RowError::Invalid { column: $index, code: $crate::FieldCode::InvalidValue });
        })?)?
        $(($rule)(&value).map_err(|code| $crate::RowError::Invalid { column: $index, code })?;)*
        ::std::result::Result::<_, $crate::RowError>::Ok(value)
    }};
}

/// Declare both directions of a has_many or has_one relationship.
/// Parent keys default to Id. Use `(id: Uuid)` for UUIDs and a trailing `?`
/// on the foreign field for an optional link. Aliases are preserved.
/// A has_many link accepts up to eight columns. Nullable child columns must
/// come last and must be present or absent together, e.g. (org, list?, take?).
#[macro_export]
macro_rules! declare_associations {
    ($(
        $vis:vis $kind:ident $parent:ident :: $name:ident ($($left:tt)+)
            => $child:ident :: $owner:ident ($($right:tt)+);
    )+) => {
        $(
            $crate::associations!(@declare $vis $kind $parent::$name($($left)+)
                => $child::$owner($($right)+));
        )+
    };
    // Zip the two field lists, preserving the child nullability markers.
    // The last child determines whether the inverse lookup is optional.
    (@declare $vis:vis has_many $parent:ident :: $name:ident ($a:ident $(: $ta:ident)?, $($more:tt)+)
            => $child:ident :: $owner:ident ($($right:tt)+)) => {
        $crate::associations!(@parts [$vis $parent::$name => $child::$owner]
            [] ($a $(: $ta)?, $($more)+) ($($right)+));
    };
    (@parts $relation:tt [$($pairs:tt)*] ($pk:ident $(: $ty:ident)?, $($left:tt)+)
            ($fk:ident, $($right:tt)+)) => {
        $crate::associations!(@parts $relation [$($pairs)* ($pk [$($ty)?] $fk [])]
            ($($left)+) ($($right)+));
    };
    (@parts $relation:tt [$($pairs:tt)*] ($pk:ident $(: $ty:ident)?, $($left:tt)+)
            ($fk:ident ?, $($right:tt)+)) => {
        $crate::associations!(@parts $relation [$($pairs)* ($pk [$($ty)?] $fk [?])]
            ($($left)+) ($($right)+));
    };
    (@parts [$vis:vis $parent:ident::$name:ident => $child:ident::$owner:ident]
            [$(($pk:ident [$($ty:ident)?] $fk:ident [$($marker:tt)?]))+]
            ($last:ident $(: $end:ident)?) ($field:ident $($optional:tt)?)) => {
        impl $parent {
            $vis fn $name() -> ::std::result::Result<
                $crate::KeyedHasMany<Self, $child, (
                    $($crate::associations!(@key $($ty)?,),)+
                    $crate::associations!(@key $($end)?, $($optional)?),
                )>,
                $crate::BuildError,
            > {
                // Column readers erase Option. Check the record types as well.
                let _: fn(&$child) -> (
                    $($crate::associations!(@key $($ty)?, $($marker)?),)+
                    $crate::associations!(@key $($end)?, $($optional)?),
                ) = |row| ($(row.$fk,)+ row.$field);
                $crate::KeyedHasMany::<Self, $child, (
                    $($crate::associations!(@key $($ty)?,),)+
                    $crate::associations!(@key $($end)?, $($optional)?),
                )>::from_columns(
                    ($(Self::$pk()?,)+ Self::$last()?),
                    ($($child::$fk()?,)+ $child::$field()?),
                )
            }
        }
        impl $child {
            $vis fn $owner() -> ::std::result::Result<
                $crate::KeyedBelongsTo<Self, $parent, (
                    $($crate::associations!(@key $($ty)?,),)+
                    $crate::associations!(@key $($end)?, $($optional)?),
                )>,
                $crate::BuildError,
            > {
                Ok($parent::$name()?.inverse())
            }
        }
    };
    (@declare $vis:vis $kind:ident $parent:ident :: $name:ident ($pk:ident $(: $key:ident)?)
            => $child:ident :: $owner:ident ($fk:ident $($optional:tt)?)) => {
        impl $parent {
            $vis fn $name() -> ::std::result::Result<
                $crate::associations!(@relation $kind, Self, $child, $($key)?, $($optional)?),
                $crate::BuildError,
            > {
                Ok(<$crate::associations!(@relation $kind, Self, $child, $($key)?, $($optional)?)>::new(
                    |parent: &Self| parent.$pk, |child: &$child| child.$fk, $parent::$pk()?, $child::$fk()?,
                ))
            }
        }
        impl $child {
            $vis fn $owner() -> ::std::result::Result<
                $crate::BelongsTo<Self, $parent, $crate::associations!(@key $($key)?, $($optional)?)>,
                $crate::BuildError,
            > {
                Ok($crate::BelongsTo::new(
                    |child: &Self| child.$fk, |parent: &$parent| parent.$pk, $child::$fk()?, $parent::$pk()?,
                ))
            }
        }
    };
    (@key ,) => { $crate::Id };
    (@key Id,) => { $crate::Id };
    (@key Id, ?) => { ::std::option::Option<$crate::Id> };
    (@key Uuid,) => { $crate::Uuid };
    (@key Uuid, ?) => { ::std::option::Option<$crate::Uuid> };
    (@key , ?) => { ::std::option::Option<$crate::Id> };
    (@relation has_many, $p:ty, $c:ty, $($key:ident)?, $($optional:tt)?) => {
        $crate::HasMany<$p, $c, $crate::associations!(@key $($key)?, $($optional)?)>
    };
    (@relation has_one, $p:ty, $c:ty, $($key:ident)?, $($optional:tt)?) => {
        $crate::HasOne<$p, $c, $crate::associations!(@key $($key)?, $($optional)?)>
    };
}
