//! A field list drives both sides of the positional row contract.

/// Declare a record and its ordered projection. Import this as `model!`.
///
/// Declare the table name or a pair of schema and table names.
/// Each field is an Id, bounded Text, i64 or bool. A literal after `=>`
/// overrides its column name. Text accepts an optional domain predicate.
/// Use `Option<Id>` or `Option<Text>(64)` for nullable values. Queries bind
/// the underlying non-null type. SQL NULL remains distinct from invalid data.
/// Field visibility applies to the value and the matching query column.
/// Keep write inputs and versioned schema changes separate.
#[macro_export]
macro_rules! declare_model {
    (
        $(#[$attr:meta])*
        $vis:vis struct $record:ident ($first:literal $(, $second:literal)?) {
            $(
                $access:vis $field:ident : $kind:ident $(<$inner:ident>)?
                $(($limit:expr $(, $check:path)?))?
                $(=> $source:literal)?
            ),+ $(,)?
        }
    ) => {
        $(#[$attr])*
        $vis struct $record {
            $($access $field: $kind $(<$inner>)?,)+
        }

        impl $record {
            /// Database column names in decoder order.
            $vis const COLUMNS: &'static [&'static str] = &[
                $($crate::model!(@name $field $(, $source)?)),+
            ];

            /// Check the schema, table name and projection before querying.
            $vis fn table() -> ::std::result::Result<$crate::Table<Self>, $crate::BuildError> {
                $crate::model!(@table Self, $first $(, $second)?)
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
                    $crate::Column::new($crate::model!(@name $field $(, $source)?))
                }
            )+
        }

        impl $crate::Model for $record {
            fn from_row(
                fields: &[::std::option::Option<::std::vec::Vec<u8>>],
            ) -> ::std::result::Result<Self, $crate::RowError> {
                let row = $crate::Row::new(fields, Self::COLUMNS.len())?;
                let mut index = 0;
                // Field identifiers must never become bindings that shadow validators.
                let record = Self {
                    $(
                        $field: {
                            let at = index;
                            index += 1;
                            $crate::model!(@read row, at, $kind $(<$inner>)? $(($limit $(, $check)?))?)?
                        },
                    )+
                };
                debug_assert_eq!(index, Self::COLUMNS.len());
                Ok(record)
            }
        }
    };
    (@name $field:ident) => { stringify!($field) };
    (@name $field:ident, $source:literal) => { $source };
    (@table $record:ty, $table:literal) => {
        $crate::Table::<$record>::new("public", $table, <$record>::COLUMNS)
    };
    (@table $record:ty, $schema:literal, $table:literal) => {
        $crate::Table::<$record>::new($schema, $table, <$record>::COLUMNS)
    };
    (@binding Option<$kind:ident>) => { $kind };
    (@binding $kind:ident) => { $kind };
    (@read $row:ident, $index:ident, Option<$kind:ident> $($args:tt)*) => {{
        match $row.optional($index)? {
            None => Ok(None),
            Some(_) => $crate::model!(@read $row, $index, $kind $($args)*).map(Some),
        }
    }};
    (@read $row:ident, $index:ident, Id) => { $row.id($index) };
    (@read $row:ident, $index:ident, i64) => { $row.i64($index) };
    (@read $row:ident, $index:ident, bool) => { $row.boolean($index) };
    (@read $row:ident, $index:ident, Text($max:expr)) => { $row.text($index, $max) };
    (@read $row:ident, $index:ident, Text($max:expr, $check:path)) => {{
        $row.text($index, $max).and_then(|value| {
            if $check(&value) {
                Ok(value)
            } else {
                Err($crate::RowError::Invalid { column: $index, code: $crate::FieldCode::InvalidValue })
            }
        })
    }};
    (@read $row:ident, $index:ident, $($other:tt)*) => {
        compile_error!("expected Id, Text(max), Text(max, predicate), i64 or bool")
    };
}
