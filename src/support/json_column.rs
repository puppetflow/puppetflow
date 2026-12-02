use std::ops::{Deref, DerefMut};

use laravel::db::{self, AnyRow, Decode, Driver, Expr, IntoExpr, Values};
use laravel::model::{__Json, __update_values, FillValue, Model, Null};
use laravel::time::Timestamp;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::support::assoc::PhpArray;
use crate::support::crypt::SafeEncrypted;
use crate::support::json::php_encode;

/// A `json` or `jsonb` column written as the text `php_encode` produces, so the stored JSON keeps
/// its key order and escapes. A JSON parameter would reach PostgreSQL as `jsonb`, which reorders
/// keys and reformats a `json` column, and the other databases would store serde's own text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct JsonText<T = Value>(pub T);

/// A value stored in a JSON column, as its encoded text, or `None` for SQL NULL.
pub trait JsonDocument {
    fn encoded(&self) -> Option<String>;

    /// The value as a JSON parameter, which compares values to find a model's changes.
    fn parameter(&self) -> db::Value<'static>;
}

/// PHP writes these columns from arrays, so empty objects and objects keyed `0..n` are stored as
/// lists.
impl JsonDocument for Value {
    fn encoded(&self) -> Option<String> {
        (!self.is_null()).then(|| php_encode(&PhpArray(self)))
    }

    fn parameter(&self) -> db::Value<'static> {
        db::Value::json(self)
    }
}

impl<T: JsonDocument> JsonDocument for Option<T> {
    fn encoded(&self) -> Option<String> {
        self.as_ref().and_then(T::encoded)
    }

    fn parameter(&self) -> db::Value<'static> {
        self.as_ref().map_or(db::Value::Json(None), T::parameter)
    }
}

impl<T> JsonDocument for SafeEncrypted<T, true> {
    fn encoded(&self) -> Option<String> {
        Some(self.payload().to_owned())
    }

    fn parameter(&self) -> db::Value<'static> {
        db::Value::json(serde_json::from_str::<Value>(self.payload()).unwrap_or(Value::Null))
    }
}

impl<T> JsonText<T> {
    pub fn into_inner(self) -> T {
        self.0
    }
}

impl<T: JsonDocument> IntoExpr for JsonText<T> {
    fn into_expr(self) -> Expr {
        let Some(text) = self.0.encoded() else {
            return None::<Expr>.into_expr();
        };

        // A text parameter only reaches a PostgreSQL `json` column through an explicit cast, which
        // keeps the text as it is.
        match db::default_connection().map(|connection| connection.driver()) {
            Ok(Driver::Postgres) => db::raw!("cast({text} as json)").into_expr(),
            _ => text.into_expr(),
        }
    }
}

/// Updates `model` like `model.update()`: `change` edits the model's fields, then one `UPDATE`
/// writes the columns it changed and `updated_at`, and nothing when it changed none.
///
/// `model.update()` binds every JSON value as `jsonb`, whatever the field's type, so JSON columns
/// would lose the text `JsonText` writes. Here each JSON value is written as that text. Like a
/// query update, it runs no hooks and dispatches no events, and no model defines any.
pub async fn update<M: Model>(model: &mut M, change: impl FnOnce(&mut M)) -> laravel::Result<()> {
    let mut updated = model.clone();
    change(&mut updated);
    (M::META.keep_ciphertexts)(&mut updated, model);
    let mut columns: Vec<&'static str> = M::META
        .columns
        .iter()
        .filter(|field| (field.value)(model) != (field.value)(&updated))
        .map(|field| field.name)
        .collect();
    if columns.is_empty() {
        *model = updated;
        return Ok(());
    }

    if let Some(stamp) = M::META.updated_at
        && !columns.contains(&stamp.name)
    {
        let precision = match M::META.connection {
            Some(name) => db::connection(name)?,
            None => db::default_connection()?,
        }
        .configuration()
        .time_precision;
        (stamp.set)(&mut updated, truncate(laravel::now().timestamp(), precision));
        columns.push(stamp.name);
    }
    let mut values = Values::default();
    for field in M::META.columns.iter().filter(|field| columns.contains(&field.name)) {
        values = values.set(field.name, column_expr((field.value)(&updated).into_owned())?);
    }
    __update_values(&updated, values).await?;
    *model = updated;

    Ok(())
}

fn column_expr(value: db::Value<'static>) -> laravel::Result<Expr> {
    Ok(match value {
        db::Value::Json(Some(json)) => JsonText(serde_json::to_value(&json)?).into_expr(),
        value => value.into_expr(),
    })
}

/// `value` truncated to `precision` fractional digits, the time a column of that precision stores.
fn truncate(value: Timestamp, precision: u8) -> Timestamp {
    let step = 10_i128.pow(9 - u32::from(precision.min(9)));
    let nanos = value.as_nanosecond();

    Timestamp::from_nanosecond(nanos - nanos.rem_euclid(step)).unwrap_or(value)
}

/// A model's change tracking reads this. Updating a model instance writes it as `jsonb` too, so
/// write these columns with [`update`] or a query instead.
impl<T: JsonDocument> From<&JsonText<T>> for db::Value<'_> {
    fn from(value: &JsonText<T>) -> Self {
        value.0.parameter()
    }
}

impl<T: __Json> __Json for JsonText<T> {}

impl<T: Decode> Decode for JsonText<T> {
    const NULLABLE: bool = T::NULLABLE;

    fn decode(row: &AnyRow, index: usize) -> laravel::Result<Self> {
        T::decode(row, index).map(Self)
    }
}

impl<T: Serialize> Serialize for JsonText<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for JsonText<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        T::deserialize(deserializer).map(Self)
    }
}

impl<T> Deref for JsonText<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T> DerefMut for JsonText<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.0
    }
}

impl<T> From<T> for JsonText<T> {
    fn from(value: T) -> Self {
        Self(value)
    }
}

macro_rules! fill {
    ($column:ty: $($value:ty => $convert:expr),+ $(,)?) => { $(
        impl FillValue<JsonText<$column>> for $value {
            fn fill(self) -> impl Future<Output = laravel::Result<JsonText<$column>>> + Send + 'static {
                #[allow(clippy::redundant_closure_call)]
                std::future::ready(Ok(JsonText(($convert)(self))))
            }
        }
    )+ };
}

fill!(Value:
    Value => |value| value,
    &Value => |value: &Value| value.clone(),
);

fill!(Option<Value>:
    Value => Some,
    &Value => |value: &Value| Some(value.clone()),
    Option<Value> => |value| value,
    Option<&Value> => |value: Option<&Value>| value.cloned(),
    &Option<Value> => |value: &Option<Value>| value.clone(),
    Null<Value> => |_| None,
);

type Envelope = SafeEncrypted<Value, true>;

fill!(Option<Envelope>:
    Envelope => Some,
    Option<Envelope> => |value| value,
    Null<Envelope> => |_| None,
);
