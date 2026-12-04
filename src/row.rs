//! The rows of a sushi model: PHP's `$rows`, an array of associative arrays.

use laravel::db::Values;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::schema::Type;

/// One value of a [`Row`], whose kind decides the column type that sushi infers for it.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// `NULL`. Infers no type: the column takes the type of the next row's value, or `string`.
    Null,
    /// A boolean, stored in a `boolean` column.
    Bool(bool),
    /// An integer, stored in an `integer` column.
    Integer(i64),
    /// A floating-point number, stored in a `float` column.
    Float(f64),
    /// A string, stored in a `string` column.
    String(String),
    /// A point in time, stored in a `date_time` column (PHP's `DateTime` values).
    DateTime(Timestamp),
    /// A JSON array or object, stored in a `json` column.
    Json(serde_json::Value),
}

impl Value {
    /// The column type that sushi infers for this value, or `None` for [`Value::Null`].
    #[must_use]
    pub fn inferred_type(&self) -> Option<Type> {
        Some(match self {
            Self::Null => return None,
            Self::Bool(_) => Type::Boolean,
            Self::Integer(_) => Type::Integer,
            Self::Float(_) => Type::Float,
            Self::String(_) => Type::String,
            Self::DateTime(_) => Type::DateTime,
            Self::Json(_) => Type::Json,
        })
    }

    /// Sets `column` to this value in `values`.
    pub(crate) fn set_in(&self, values: Values, column: &str) -> Values {
        match self {
            Self::Null => values.set(column, None::<String>),
            Self::Bool(value) => values.set(column, *value),
            Self::Integer(value) => values.set(column, *value),
            Self::Float(value) => values.set(column, *value),
            Self::String(value) => values.set(column, value.clone()),
            Self::DateTime(value) => values.set(column, *value),
            Self::Json(value) => values.set(column, value.to_string()),
        }
    }
}

impl From<serde_json::Value> for Value {
    fn from(value: serde_json::Value) -> Self {
        match value {
            serde_json::Value::Null => Self::Null,
            serde_json::Value::Bool(value) => Self::Bool(value),
            serde_json::Value::Number(number) => match number.as_i64() {
                Some(integer) => Self::Integer(integer),
                // A `u64` above `i64::MAX` or a fraction.
                None => Self::Float(number.as_f64().unwrap_or(f64::NAN)),
            },
            serde_json::Value::String(value) => Self::String(value),
            json @ (serde_json::Value::Array(_) | serde_json::Value::Object(_)) => Self::Json(json),
        }
    }
}

macro_rules! from_integer {
    ($($type:ty),*) => {$(
        impl From<$type> for Value {
            fn from(value: $type) -> Self {
                Self::Integer(i64::from(value))
            }
        }
    )*};
}

from_integer!(i8, i16, i32, i64, u8, u16, u32);

impl From<f32> for Value {
    fn from(value: f32) -> Self {
        Self::Float(f64::from(value))
    }
}

impl From<f64> for Value {
    fn from(value: f64) -> Self {
        Self::Float(value)
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

impl From<String> for Value {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<Timestamp> for Value {
    fn from(value: Timestamp) -> Self {
        Self::DateTime(value)
    }
}

impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(value: Option<T>) -> Self {
        value.map_or(Self::Null, Into::into)
    }
}

/// One row of a sushi model: its columns and their values, in order.
///
/// Build one with [`row!`](crate::row!), [`Row::new`] and [`Row::set`], or from JSON or any
/// `Serialize` struct with [`Row::from_json`] and [`Row::from_serialize`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    columns: Vec<(String, Value)>,
}

impl Row {
    /// An empty row.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets `column` to `value`, replacing the value it had.
    #[must_use]
    pub fn set(mut self, column: impl Into<String>, value: impl Into<Value>) -> Self {
        let column = column.into();
        let value = value.into();
        match self.columns.iter_mut().find(|(name, _)| *name == column) {
            Some((_, existing)) => *existing = value,
            None => self.columns.push((column, value)),
        }
        self
    }

    /// The value of `column`, if the row has the column.
    #[must_use]
    pub fn get(&self, column: &str) -> Option<&Value> {
        self.columns
            .iter()
            .find_map(|(name, value)| (name == column).then_some(value))
    }

    /// Whether the row has `column`.
    #[must_use]
    pub fn has(&self, column: &str) -> bool {
        self.get(column).is_some()
    }

    /// The row's columns and values, in order.
    pub fn columns(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.columns
            .iter()
            .map(|(name, value)| (name.as_str(), value))
    }

    /// A row from a JSON object, such as one element of an API's response.
    ///
    /// # Errors
    ///
    /// Fails when `json` isn't an object.
    pub fn from_json(json: serde_json::Value) -> laravel::Result<Self> {
        match json {
            serde_json::Value::Object(object) => Ok(Self {
                columns: object
                    .into_iter()
                    .map(|(column, value)| (column, Value::from(value)))
                    .collect(),
            }),
            other => Err(laravel::Error::msg(format!(
                "a sushi row must be a JSON object, not `{other}`"
            ))),
        }
    }

    /// A row from a value that serializes to a JSON object, such as a `#[derive(Serialize)]`
    /// struct read from a CSV or JSON file.
    ///
    /// # Errors
    ///
    /// Fails when `value` doesn't serialize, or doesn't serialize to an object.
    pub fn from_serialize(value: &impl Serialize) -> laravel::Result<Self> {
        let json = serde_json::to_value(value).map_err(|error| {
            laravel::Error::msg(format!("a sushi row didn't serialize: {error}"))
        })?;
        Self::from_json(json)
    }
}

/// Rows from a JSON array of objects.
///
/// # Errors
///
/// Fails when `json` isn't an array of objects.
pub fn rows_from_json(json: serde_json::Value) -> laravel::Result<Vec<Row>> {
    match json {
        serde_json::Value::Array(items) => items.into_iter().map(Row::from_json).collect(),
        other => Err(laravel::Error::msg(format!(
            "sushi rows must be a JSON array of objects, not `{other}`"
        ))),
    }
}

/// Builds a [`Row`] from `column => value` pairs, like one element of PHP's `$rows`.
///
/// ```
/// use laravel_sushi_rs::{Value, row};
///
/// let row = row! { "abbr" => "NY", "name" => "New York", "population" => 19_571_216 };
/// assert_eq!(row.get("abbr"), Some(&Value::String("NY".into())));
/// ```
#[macro_export]
macro_rules! row {
    ($($column:expr => $value:expr),* $(,)?) => {
        $crate::Row::new()$(.set($column, $value))*
    };
}
