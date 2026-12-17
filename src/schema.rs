//! Column types: the ones sushi infers from the rows, and the ones a model declares (PHP's
//! `$schema`).

use laravel::db::schema::{Blueprint, ColumnDefinition};

/// The type of a sushi table's column, named after the schema builder's method that adds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Type {
    /// `integer`.
    Integer,
    /// `big_integer`.
    BigInteger,
    /// `float`.
    Float,
    /// `double`.
    Double,
    /// `decimal`, with 8 digits of which 2 after the point, as PHP's `decimal` default.
    Decimal,
    /// `boolean`.
    Boolean,
    /// `string`.
    String,
    /// `text`.
    Text,
    /// `date`.
    Date,
    /// `date_time`.
    DateTime,
    /// `timestamp`.
    Timestamp,
    /// `time`.
    Time,
    /// `json`.
    Json,
    /// `uuid`. A row's UUID is stored in lowercase, as laravel-rust binds a `Uuid`.
    Uuid,
    /// `ulid`. A row's ULID is stored in lowercase, as laravel-rust binds a `Ulid`.
    Ulid,
}

impl Type {
    /// Adds a column of this type named `name` to `table`.
    pub(crate) fn add<'a>(self, table: &'a mut Blueprint, name: &str) -> &'a mut ColumnDefinition {
        match self {
            Self::Integer => table.integer(name),
            Self::BigInteger => table.big_integer(name),
            Self::Float => table.float(name),
            Self::Double => table.double(name),
            Self::Decimal => table.decimal(name, 8, 2),
            Self::Boolean => table.boolean(name),
            Self::String => table.string(name),
            Self::Text => table.text(name),
            Self::Date => table.date(name),
            Self::DateTime => table.date_time(name),
            Self::Timestamp => table.timestamp(name),
            Self::Time => table.time(name),
            Self::Json => table.json(name),
            Self::Uuid => table.uuid(name),
            Self::Ulid => table.ulid(name),
        }
    }
}

/// The column types a model declares, which win over the types inferred from its rows (PHP's
/// `$schema` property and `getSchema()`).
///
/// ```
/// use laravel_sushi_rs::{Schema, Type};
///
/// let schema = Schema::new().column("price", Type::Float);
/// assert_eq!(schema.get("price"), Some(Type::Float));
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Schema {
    columns: Vec<(String, Type)>,
}

impl Schema {
    /// A schema that declares no column.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Declares `column` as `kind`, replacing an earlier declaration of the column.
    #[must_use]
    pub fn column(mut self, column: impl Into<String>, kind: Type) -> Self {
        let column = column.into();
        match self.columns.iter_mut().find(|(name, _)| *name == column) {
            Some((_, existing)) => *existing = kind,
            None => self.columns.push((column, kind)),
        }
        self
    }

    /// The declared type of `column`.
    #[must_use]
    pub fn get(&self, column: &str) -> Option<Type> {
        self.columns
            .iter()
            .find_map(|(name, kind)| (name == column).then_some(*kind))
    }

    /// The declared columns and their types, in order.
    pub fn columns(&self) -> impl Iterator<Item = (&str, Type)> {
        self.columns
            .iter()
            .map(|(name, kind)| (name.as_str(), *kind))
    }

    /// Whether the schema declares no column.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.columns.is_empty()
    }
}
