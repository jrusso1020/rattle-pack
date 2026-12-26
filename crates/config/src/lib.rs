//! Explicit, one-shot startup configuration. Only declared keys enter the snapshot.
#[cfg_attr(feature = "rust-compat", path = "rust_compat.rs")]
mod verified;

use std::collections::BTreeMap;
use std::env;
use std::fmt;
use std::path::Path;
use std::str::FromStr;

/// Use trusted, static names. Secret fields cannot be read with `value`.
#[derive(Clone, Copy, Debug)]
pub enum Key {
    Public(&'static str),
    Secret(&'static str),
}

/// Only schema names and line numbers can appear in diagnostics.
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    InvalidSchema,
    ReadFile,
    InvalidLine(usize),
    DuplicateLine(usize),
    UnknownLine(usize),
    UnknownKey,
    Encoding(&'static str),
    WrongAccess(&'static str),
    Missing(&'static str),
    Invalid(&'static str),
    OutOfRange(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "configuration error: {self:?}")
    }
}
impl std::error::Error for Error {}

/// A nonblank value with explicit plaintext access. No memory erasure guarantee.
pub struct Secret(String);

impl Secret {
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

struct Field {
    secret: bool,
    raw: Option<String>,
}

/// A snapshot that does not mutate the process environment.
pub struct Config {
    fields: BTreeMap<&'static str, Field>,
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Config(..)")
    }
}

impl Config {
    /// Parse a dedicated KEY=value file in memory, without reading the environment.
    pub fn parse(keys: &[Key], text: &str) -> Result<Self, Error> {
        let mut fields = BTreeMap::new();
        for key in keys {
            let (name, secret) = match *key {
                Key::Public(name) => (name, false),
                Key::Secret(name) => (name, true),
            };
            if name.is_empty()
                || !name.bytes().enumerate().all(|(i, c)| {
                    c.is_ascii_uppercase() || c == b'_' || (i > 0 && c.is_ascii_digit())
                })
                || fields.insert(name, Field { secret, raw: None }).is_some()
            {
                return Err(Error::InvalidSchema);
            }
        }
        for (index, line) in text.lines().enumerate() {
            if line.trim().is_empty() || line.trim_start().starts_with('#') {
                continue;
            }
            let number = index + 1;
            let (key, value) = line.split_once('=').ok_or(Error::InvalidLine(number))?;
            let field = fields
                .get_mut(key.trim())
                .ok_or(Error::UnknownLine(number))?;
            if field.raw.is_some() {
                return Err(Error::DuplicateLine(number));
            }
            if value.contains(['\0', '\r']) {
                return Err(Error::InvalidLine(number));
            }
            field.raw = Some(value.to_owned());
        }
        Ok(Self { fields })
    }

    /// Read an optional explicit UTF-8 file, then overlay declared process variables.
    pub fn load(keys: &[Key], file: Option<&Path>) -> Result<Self, Error> {
        let text = match file {
            Some(path) => std::fs::read_to_string(path).map_err(|_| Error::ReadFile)?,
            None => String::new(),
        };
        let mut config = Self::parse(keys, &text)?;
        for (&key, field) in &mut config.fields {
            match env::var(key) {
                Ok(value) => field.raw = Some(value),
                Err(env::VarError::NotPresent) => (),
                Err(env::VarError::NotUnicode(_)) => return Err(Error::Encoding(key)),
            }
        }
        Ok(config)
    }

    /// Apply an explicit override, e.g. a positional argument.
    pub fn set(&mut self, key: &str, value: String) -> Result<(), Error> {
        self.fields.get_mut(key).ok_or(Error::UnknownKey)?.raw = Some(value);
        Ok(())
    }

    fn read(&self, key: &'static str, secret: bool) -> Result<Option<&str>, Error> {
        let field = self.fields.get(key).ok_or(Error::UnknownKey)?;
        if !verified::permits(field.secret, secret) {
            return Err(Error::WrongAccess(key));
        }
        match field.raw.as_deref() {
            Some(s) if s.trim().is_empty() => Err(Error::Invalid(key)),
            raw => Ok(raw),
        }
    }

    /// Parse a public setting. None makes it required. Never format a parser error.
    pub fn value<T: FromStr>(&self, key: &'static str, default: Option<T>) -> Result<T, Error> {
        match self.read(key, false)? {
            Some(raw) => raw.parse().map_err(|_| Error::Invalid(key)),
            None => default.ok_or(Error::Missing(key)),
        }
    }

    /// Validate an inclusive range even when a typed default wins.
    pub fn bounded<T: FromStr + Ord>(
        &self,
        key: &'static str,
        default: Option<T>,
        min: T,
        max: T,
    ) -> Result<T, Error> {
        let value = self.value(key, default)?;
        if value < min || value > max {
            return Err(Error::OutOfRange(key));
        }
        Ok(value)
    }

    /// Require a nonblank secret without sending its contents through a parser.
    pub fn secret(&self, key: &'static str) -> Result<Secret, Error> {
        let raw = self.read(key, true)?.ok_or(Error::Missing(key))?;
        Ok(Secret(raw.to_owned()))
    }
}

#[cfg(test)]
mod tests;
