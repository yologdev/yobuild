//! What a host service is called with and answers: JSON data, a list of
//! arguments, or work still going on. (The shape the rutis bridge's
//! services had; the services are now called in this process only, by a
//! plugin process's host functions.)

use std::future::Future;

use serde_json::Value as Json;

/// A service call's arguments or its answer.
#[derive(Debug)]
pub enum Value {
    /// No answer (`undefined`): null as data.
    Undefined,
    Data(Json),
    List(Vec<Value>),
    /// An answer still being made: [`settle`] waits for it.
    Future(tokio::task::JoinHandle<Reply>),
}

/// Why a call was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// What the caller is told, as it is.
    Value(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Error::Value(why) = self;
        f.write_str(why)
    }
}

impl std::error::Error for Error {}

pub type Reply = Result<Value, Error>;

impl Value {
    /// The arguments of a call.
    pub fn list(self) -> Result<Vec<Value>, Error> {
        match self {
            Self::List(values) => Ok(values),
            Self::Data(Json::Array(values)) => Ok(values.into_iter().map(Self::Data).collect()),
            _ => Err(Error::Value("expected argument array".into())),
        }
    }

    /// The value as JSON data; work still going on is none.
    pub fn json(self) -> Result<Json, Error> {
        match self {
            Self::Undefined => Ok(Json::Null),
            Self::Data(value) => Ok(value),
            Self::List(values) => values
                .into_iter()
                .map(Self::json)
                .collect::<Result<Vec<_>, _>>()
                .map(Json::Array),
            Self::Future(_) => Err(Error::Value(
                "expected data, received an answer not made yet".into(),
            )),
        }
    }

    /// An answer made by `future`, which starts at once (on the Tokio
    /// runtime in scope) and goes on whether or not anyone waits for it.
    pub fn future(future: impl Future<Output = Reply> + Send + 'static) -> Self {
        Self::Future(tokio::spawn(future))
    }
}

/// Waits for an answer still being made; any other passes through.
pub async fn settle(value: Value) -> Reply {
    match value {
        Value::Future(work) => match work.await {
            Ok(reply) => reply,
            Err(e) => Err(Error::Value(format!("the call's work failed: {e}"))),
        },
        value => Ok(value),
    }
}

/// `value` read as a `T`, or why not.
pub fn decode<T: serde::de::DeserializeOwned>(value: Json) -> Result<T, Error> {
    serde_json::from_value(value).map_err(|error| Error::Value(error.to_string()))
}
