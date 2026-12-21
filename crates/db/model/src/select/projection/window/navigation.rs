//! Partition-relative neighbors and frame-relative positions.
use super::super::super::BindValue;
use super::super::{quoted, CastValue};
use super::{next, BuildError, Column, Model, Output, Over, Row, RowError, Values, Window};

/// A typed value selected from another position in a window.
pub struct Navigation<M: Model, T> {
    function: &'static [u8],
    column: Column<M, T>,
    offset: Option<i32>,
    default: Option<Vec<u8>>,
}

impl<M: Model> Window<M> {
    fn navigate<T>(
        &self,
        function: &'static [u8],
        column: Column<M, T>,
        offset: Option<i32>,
        default: Option<Vec<u8>>,
    ) -> Over<M, Navigation<M, T>> {
        Over {
            window: self.clone(),
            function: Navigation {
                function,
                column,
                offset,
                default,
            },
        }
    }

    /// Value from the previous row in the partition.
    pub fn lag<T>(&self, column: Column<M, T>) -> Over<M, Navigation<M, T>> {
        self.navigate(b"LAG(", column, None, None)
    }

    /// Value from the next row in the partition.
    pub fn lead<T>(&self, column: Column<M, T>) -> Over<M, Navigation<M, T>> {
        self.navigate(b"LEAD(", column, None, None)
    }

    /// Look behind by offset rows. The default only applies outside the partition.
    pub fn lag_by<T: BindValue>(
        &self,
        column: Column<M, T>,
        offset: i32,
        default: Option<&T>,
    ) -> Result<Over<M, Navigation<M, T>>, BuildError> {
        self.neighbor(b"LAG(", column, offset, default)
    }

    /// Look ahead by offset rows. The default only applies outside the partition.
    pub fn lead_by<T: BindValue>(
        &self,
        column: Column<M, T>,
        offset: i32,
        default: Option<&T>,
    ) -> Result<Over<M, Navigation<M, T>>, BuildError> {
        self.neighbor(b"LEAD(", column, offset, default)
    }

    fn neighbor<T: BindValue>(
        &self,
        function: &'static [u8],
        column: Column<M, T>,
        offset: i32,
        default: Option<&T>,
    ) -> Result<Over<M, Navigation<M, T>>, BuildError> {
        if let (Some(validate), Some(value)) = (column.validate, default) {
            validate(value).map_err(|code| BuildError::InvalidValue {
                column: column.name,
                code,
            })?;
        }
        Ok(self.navigate(
            function,
            column,
            Some(offset),
            default.map(BindValue::to_bind_bytes),
        ))
    }

    /// First value in the current frame after exclusions.
    pub fn first_value<T>(&self, column: Column<M, T>) -> Over<M, Navigation<M, T>> {
        self.navigate(b"FIRST_VALUE(", column, None, None)
    }
    /// Last value in the current frame after exclusions.
    pub fn last_value<T>(&self, column: Column<M, T>) -> Over<M, Navigation<M, T>> {
        self.navigate(b"LAST_VALUE(", column, None, None)
    }
    /// One-based position within the current frame after exclusions.
    pub fn nth_value<T>(
        &self,
        column: Column<M, T>,
        position: u16,
    ) -> Result<Over<M, Navigation<M, T>>, BuildError> {
        if position == 0 {
            return Err(BuildError::WindowFrame);
        }
        Ok(self.navigate(b"NTH_VALUE(", column, Some(i32::from(position)), None))
    }
}

impl<M: Model, T: CastValue> Values<M> for Over<M, Navigation<M, T>> {
    type Value = Option<T>;
    fn append(&self, out: &mut Output) -> Result<(), BuildError> {
        let nav = &self.function;
        if !out.columns.contains(&nav.column.name) {
            return Err(BuildError::UnknownColumn);
        }
        out.begin_value()?;
        out.sql.extend_from_slice(nav.function);
        quoted(&mut out.sql, nav.column.name);
        if let Some(offset) = nav.offset {
            out.sql.extend_from_slice(b", ");
            out.bind(offset.to_string().into_bytes())?;
        }
        if let Some(default) = &nav.default {
            out.sql.extend_from_slice(b", ");
            out.bind(default.clone())?;
        }
        out.sql.push(b')');
        self.window.render(out)
    }
    fn read(&self, row: &Row<'_>, index: &mut usize) -> Result<Option<T>, RowError> {
        self.function.column.decode_optional(row, next(index))
    }
}
